use std::{collections::HashMap, fs, path::PathBuf, sync::Arc, time::Duration};

use chrono::Utc;
use sempre_state::{
    Layout, MountGuardError, StorageConfig, StorageConfigStore, StorageMediaKind,
    inspect_storage_target, open_verified_background_handle, verify_ready_for_background,
};

use super::{
    Inner, Totals, TrafficDimension, TrafficError, TrafficHistory, TrafficStore, TrafficTotal,
    cursor::SourceWatermark, persist_ram_only, persistence_view::build_persistence_view,
    segments::Segments, summarize,
};
use crate::traffic_rotation::{self, TrafficSettings};

const QUERY_DISK_LOCK_TIMEOUT: Duration = Duration::from_millis(1500);

struct RamSyncContext {
    layout: Layout,
    storage_cfg: StorageConfig,
    settings: TrafficSettings,
    settings_len: u64,
    tail_wm: Option<SourceWatermark>,
}

type DiskTotalsSnapshot = (HashMap<String, Totals>, Option<SourceWatermark>, u64);
type DiskTargetInspection = (Option<(PathBuf, fs::File)>, Option<SourceWatermark>, u64);

fn inspect_existing_disk_target(
    layout: &Layout,
    storage_cfg: &StorageConfig,
) -> Result<DiskTargetInspection, TrafficError> {
    let (inspection, handle) = open_verified_background_handle(layout, storage_cfg)?;
    if inspection.media_kind == StorageMediaKind::Tmpfs {
        return Ok((None, None, 0));
    }
    let Some(dir_handle) = handle else {
        return Ok((None, None, 0));
    };
    let traffic_dir = storage_cfg.traffic_dir();
    if !traffic_dir.is_dir() {
        return Err(MountGuardError::DirectoryMissing(traffic_dir).into());
    }
    let disk = Segments::open_existing(&traffic_dir)?;
    Ok((
        Some((traffic_dir, dir_handle)),
        disk.source_watermark().cloned(),
        disk.storage_bytes(),
    ))
}

fn read_disk_totals_blocking(
    layout: &Layout,
    storage_cfg: &StorageConfig,
    base_since: i64,
    until: Option<i64>,
    dimension: TrafficDimension,
) -> Result<Option<DiskTotalsSnapshot>, TrafficError> {
    let Ok((inspection, _held_handle)) = open_verified_background_handle(layout, storage_cfg)
    else {
        return Ok(None);
    };
    if inspection.media_kind == StorageMediaKind::Tmpfs {
        return Ok(None);
    }
    let traffic_dir = storage_cfg.traffic_dir();
    if !traffic_dir.join("cursor").is_file() {
        return Ok(None);
    }
    let disk = Segments::inspect(&traffic_dir)?;
    let eff_since = disk.visible_since(base_since);
    let eff_until = until.unwrap_or(i64::MAX);
    let mut totals = HashMap::<String, Totals>::new();
    disk.visit(eff_since, eff_until, |row| {
        if row.1 == dimension {
            totals.entry(row.2).or_default().add(Totals {
                download: row.3,
                upload: row.4,
            });
        }
    })?;
    Ok(Some((
        totals,
        disk.source_watermark().cloned(),
        disk.storage_bytes(),
    )))
}

fn merge_ram_with_disk(
    inner: &mut Inner,
    snapshot: DiskTotalsSnapshot,
    base_since: i64,
    until: Option<i64>,
    dimension: TrafficDimension,
    now: i64,
) -> Result<TrafficHistory, TrafficError> {
    let (mut totals, disk_wm, disk_bytes) = snapshot;
    if let Some(ow) = inner.openwrt.as_mut() {
        ow.disk_bytes = disk_bytes;
        ow.last_disk_watermark.clone_from(&disk_wm);
    }
    let eff_since = traffic_rotation::storage_cutoff(&inner.settings, now)
        .map_or(base_since, |cutoff| base_since.max(cutoff));
    let eff_until = until.unwrap_or(i64::MAX);
    inner
        .segments
        .visit_after_watermark(disk_wm.as_ref(), eff_since, eff_until, |row| {
            if row.1 == dimension {
                totals.entry(row.2).or_default().add(Totals {
                    download: row.3,
                    upload: row.4,
                });
            }
        })?;
    for (key, delta) in &inner.pending {
        if (eff_since..=eff_until).contains(&key.time) && key.dimension == dimension {
            totals.entry(key.label.clone()).or_default().add(*delta);
        }
    }
    let mut list = totals
        .into_iter()
        .map(|(label, t)| TrafficTotal {
            label,
            download: t.download,
            upload: t.upload,
        })
        .collect::<Vec<_>>();
    list.sort_by(|left, right| {
        (right.download + right.upload)
            .cmp(&(left.download + left.upload))
            .then_with(|| left.label.cmp(&right.label))
    });
    let persistence = build_persistence_view(inner);
    let reported_bytes = persistence
        .as_ref()
        .map_or(inner.segments.storage_bytes() + inner.settings_len, |p| {
            p.disk_bytes + p.unsynced_bytes
        });
    Ok(TrafficHistory {
        settings: inner.settings.clone(),
        storage_bytes: usize::try_from(reported_bytes).unwrap_or(usize::MAX),
        totals: list,
        persistence,
    })
}

impl TrafficStore {
    pub(crate) async fn apply_storage_config(
        self: &Arc<Self>,
        next: StorageConfig,
    ) -> Result<(), TrafficError> {
        let _disk_guard = self.disk_lock.lock().await;
        let outcome = self
            .blocking(move |store| {
                let mut guard = store.lock()?;
                let inner = guard.ready()?;
                if let Some(ow) = inner.openwrt.as_mut() {
                    let media = inspect_storage_target(&ow.layout, &next).media_kind;
                    if media != StorageMediaKind::Tmpfs
                        && let Err(err) = verify_ready_for_background(&ow.layout, &next)
                    {
                        ow.last_error = Some(err.to_string());
                        return Err(TrafficError::MountGuard(err));
                    }
                    let dir_changed = ow.storage_config.data_dir != next.data_dir;
                    ow.storage_config = next;
                    if dir_changed {
                        ow.last_disk_watermark = None;
                        ow.disk_bytes = 0;
                    }
                    ow.last_error = None;
                } else if inner.desktop.is_some() {
                    super::desktop_policy::apply_desktop_storage_config(inner, &next)?;
                }
                Ok(())
            })
            .await;
        if outcome.is_ok() {
            self.schedule_notify.notify_waiters();
        }
        outcome
    }

    pub(crate) fn persistence_info(&self) -> Option<super::TrafficPersistenceView> {
        let mut guard = self.lock().ok()?;
        build_persistence_view(guard.ready().ok()?)
    }

    pub(crate) fn disk_save_interval(&self) -> Option<Duration> {
        let mut guard = self.lock().ok()?;
        let inner = guard.ready().ok()?;
        if let Some(dt) = inner.desktop.as_ref() {
            let secs = dt.storage_config.stats_save_interval_seconds;
            return (secs > 0).then(|| Duration::from_secs(secs));
        }
        let ow = inner.openwrt.as_ref()?;
        if inspect_storage_target(&ow.layout, &ow.storage_config).media_kind
            == StorageMediaKind::Tmpfs
        {
            return None;
        }
        let secs = ow.storage_config.stats_save_interval_seconds;
        (secs > 0).then(|| Duration::from_secs(secs))
    }

    pub(crate) fn save_stats_on_shutdown(&self) -> bool {
        self.lock()
            .ok()
            .and_then(|mut g| {
                let inner = g.ready().ok()?;
                if let Some(dt) = inner.desktop.as_ref() {
                    return Some(dt.storage_config.save_stats_on_shutdown);
                }
                let ow = inner.openwrt.as_ref()?;
                let is_tmpfs = inspect_storage_target(&ow.layout, &ow.storage_config).media_kind
                    == StorageMediaKind::Tmpfs;
                Some(!is_tmpfs && ow.storage_config.save_stats_on_shutdown)
            })
            .unwrap_or(false)
    }

    async fn record_sync_error(self: &Arc<Self>, message: String) {
        let _ = self
            .blocking(move |s| {
                if let Ok(inner) = s.lock()?.ready()
                    && let Some(ow) = inner.openwrt.as_mut()
                {
                    ow.last_error = Some(message);
                }
                Ok(())
            })
            .await;
    }

    async fn prepare_ram_sync(
        self: &Arc<Self>,
        now: i64,
    ) -> Result<Option<RamSyncContext>, TrafficError> {
        self.blocking(move |store| {
            let mut state = store.lock()?;
            let inner = state.ready()?;
            if let Some(ow) = inner.openwrt.as_mut() {
                if let Ok(latest) = StorageConfigStore::read(&ow.layout) {
                    ow.storage_config = latest;
                }
            } else {
                return Ok(None);
            }
            if !inner.pending.is_empty() {
                persist_ram_only(inner, now)?;
            }
            let Some(ow) = inner.openwrt.as_ref() else {
                return Ok(None);
            };
            // In `Tmpfs` RAM mode, keep only the single 4 MiB RAM store without a second tmpfs copy.
            if inspect_storage_target(&ow.layout, &ow.storage_config).media_kind
                == StorageMediaKind::Tmpfs
            {
                return Ok(None);
            }
            Ok(Some(RamSyncContext {
                layout: ow.layout.clone(),
                storage_cfg: ow.storage_config.clone(),
                settings: inner.settings.clone(),
                settings_len: inner.settings_len,
                tail_wm: inner.segments.current_tail_watermark(),
            }))
        })
        .await
    }

    pub(crate) async fn sync_ram_to_disk(self: &Arc<Self>) -> Result<bool, TrafficError> {
        let _disk_guard = self.disk_lock.lock().await;
        let now = Utc::now().timestamp_millis();
        let Some(ctx) = self.prepare_ram_sync(now).await? else {
            return Ok(false);
        };

        let layout = ctx.layout.clone();
        let storage_cfg = ctx.storage_cfg.clone();
        let opened = tokio::task::spawn_blocking(move || {
            inspect_existing_disk_target(&layout, &storage_cfg)
        })
        .await?;
        let (target_opt, disk_wm, current_disk_bytes) = match opened {
            Ok(tuple) => tuple,
            Err(err) => {
                self.record_sync_error(err.to_string()).await;
                return Err(err);
            }
        };
        let Some((_traffic_dir, initial_handle)) = target_opt else {
            return Ok(false);
        };
        drop(initial_handle);

        if ctx.tail_wm.is_none() || disk_wm == ctx.tail_wm {
            self.blocking(move |s| {
                if let Ok(inner) = s.lock()?.ready()
                    && let Some(ow) = inner.openwrt.as_mut()
                {
                    ow.last_disk_watermark = disk_wm;
                    ow.disk_bytes = current_disk_bytes;
                    ow.last_error = None;
                }
                Ok(())
            })
            .await?;
            return Ok(false);
        }

        let wm_for_read = disk_wm.clone();
        let (rows, next_wm) = self
            .blocking(move |s| {
                s.lock()?
                    .ready()?
                    .segments
                    .read_unsynced_since(wm_for_read.as_ref())
            })
            .await?;
        let Some(target_wm) = next_wm else {
            return Ok(false);
        };

        let limit = ctx
            .storage_cfg
            .traffic_disk_max_bytes
            .or(ctx.settings.max_bytes);
        let settings = ctx.settings;
        let settings_len = ctx.settings_len;
        let write_layout = ctx.layout;
        let write_cfg = ctx.storage_cfg;
        let written = tokio::task::spawn_blocking(move || {
            // Re-verify and hold the open directory fd throughout the entire write without mkdir.
            let (_inspection, _held_dir) =
                open_verified_background_handle(&write_layout, &write_cfg)?;
            let traffic_dir = write_cfg.traffic_dir();
            let mut disk = Segments::open_existing(&traffic_dir)?;
            let cutoff = traffic_rotation::storage_cutoff(&settings, now).unwrap_or(i64::MIN);
            disk.persist_with_watermark(&rows, cutoff, limit, settings_len, Some(target_wm))?;
            disk.sync_publication()?;
            Ok::<_, TrafficError>((disk.source_watermark().cloned(), disk.storage_bytes()))
        })
        .await?;

        match written {
            Ok((committed_wm, new_disk_bytes)) => {
                self.blocking(move |s| {
                    if let Ok(inner) = s.lock()?.ready()
                        && let Some(ow) = inner.openwrt.as_mut()
                    {
                        ow.last_disk_watermark = committed_wm;
                        ow.disk_bytes = new_disk_bytes;
                        ow.last_saved_at = Some(now);
                        ow.last_error = None;
                    }
                    Ok(())
                })
                .await?;
                Ok(true)
            }
            Err(err) => {
                self.record_sync_error(err.to_string()).await;
                Err(err)
            }
        }
    }

    pub(crate) async fn history_merged(
        self: &Arc<Self>,
        since: i64,
        until: Option<i64>,
        dimension: TrafficDimension,
        apply_window: bool,
    ) -> Result<TrafficHistory, TrafficError> {
        let now = Utc::now().timestamp_millis();
        let disk_guard = tokio::time::timeout(QUERY_DISK_LOCK_TIMEOUT, self.disk_lock.lock())
            .await
            .ok();
        let lock_timed_out = disk_guard.is_none();

        let disk_snapshot = if disk_guard.is_some() {
            let cfg_opt = self
                .blocking(|s| {
                    let mut state = s.lock()?;
                    let inner = state.ready()?;
                    Ok(inner.openwrt.as_ref().map(|ow| {
                        (
                            ow.layout.clone(),
                            ow.storage_config.clone(),
                            inner.settings.clone(),
                        )
                    }))
                })
                .await?;
            if let Some((layout, storage_cfg, settings)) = cfg_opt {
                let mut base_since = if apply_window {
                    traffic_rotation::summary_cutoff(&settings, now)
                        .map_or(since, |cutoff| since.max(cutoff))
                } else {
                    since
                };
                base_since = traffic_rotation::storage_cutoff(&settings, now)
                    .map_or(base_since, |cutoff| base_since.max(cutoff));
                tokio::task::spawn_blocking(move || {
                    read_disk_totals_blocking(&layout, &storage_cfg, base_since, until, dimension)
                })
                .await??
            } else {
                None
            }
        } else {
            None
        };
        drop(disk_guard);

        self.blocking(move |store| {
            let mut state = store.lock()?;
            let inner = state.ready()?;
            let base_since = if apply_window {
                traffic_rotation::summary_cutoff(&inner.settings, now)
                    .map_or(since, |cutoff| since.max(cutoff))
            } else {
                since
            };
            let mut history = match disk_snapshot {
                Some(snapshot) => {
                    merge_ram_with_disk(inner, snapshot, base_since, until, dimension, now)?
                }
                None => summarize(inner, base_since, until, dimension, now)?,
            };
            if lock_timed_out
                && let Some(view) = history.persistence.as_mut()
                && view.media_kind != StorageMediaKind::Tmpfs
                && view.storage_error.is_none()
            {
                view.disk_busy_partial = true;
            }
            Ok(history)
        })
        .await
    }

    pub(crate) async fn clear_all(self: &Arc<Self>) -> Result<(), TrafficError> {
        let _disk_guard = self.disk_lock.lock().await;
        let openwrt_target = self
            .blocking(|store| {
                let mut state = store.lock()?;
                let inner = state.ready()?;
                Ok(inner
                    .openwrt
                    .as_ref()
                    .map(|ow| (ow.layout.clone(), ow.storage_config.clone())))
            })
            .await?;

        if let Some((layout, storage_cfg)) = openwrt_target {
            tokio::task::spawn_blocking(move || {
                if inspect_storage_target(&layout, &storage_cfg).media_kind
                    == StorageMediaKind::Tmpfs
                {
                    return Ok::<_, TrafficError>(());
                }
                let (_inspection, _held_dir) =
                    open_verified_background_handle(&layout, &storage_cfg)?;
                let traffic_dir = storage_cfg.traffic_dir();
                if traffic_dir.join("cursor").is_file() {
                    Segments::open_existing(&traffic_dir)?.clear()?;
                }
                Ok(())
            })
            .await??;
        }

        self.blocking(|store| {
            let mut state = store.lock()?;
            let inner = state.ready()?;
            super::desktop_policy::verify_desktop_mutation_ready(inner)?;
            let result = inner.segments.clear();
            if inner.segments.empty() {
                inner.pending.clear();
            }
            if let Some(ow) = inner.openwrt.as_mut() {
                ow.missing_ranges.clear();
                ow.last_disk_watermark = None;
                ow.disk_bytes = 0;
            }
            if let Some(dt) = inner.desktop.as_mut() {
                dt.missing_ranges.clear();
            }
            result
        })
        .await
    }
}
