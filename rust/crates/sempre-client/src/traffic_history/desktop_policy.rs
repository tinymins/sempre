use std::{collections::HashMap, fs, path::PathBuf, sync::Arc, time::Instant};

use chrono::Utc;
use sempre_state::{
    Layout, StorageConfig, StorageConfigStore, StorageMediaKind, inspect_storage_target,
    verify_ready_for_background,
};

use super::{
    Inner, RecordKey, SETTINGS_FILE, Totals, TrafficError, TrafficStore, capped,
    collect_pending_rows,
    persistence_view::{TrafficMissingRange, TrafficPersistenceView},
    replace_metadata,
    segments::Segments,
    write_settings,
};
use crate::traffic_rotation::{self, TrafficSettings};

const MAX_MISSING_RANGES: usize = 32;

pub(super) struct DesktopRuntime {
    pub(super) layout: Layout,
    pub(super) storage_config: StorageConfig,
    pub(super) active_dir: PathBuf,
    pub(super) degraded: bool,
    pub(super) last_saved_at: Option<i64>,
    pub(super) last_error: Option<String>,
    pub(super) missing_ranges: Vec<TrafficMissingRange>,
}

impl DesktopRuntime {
    fn record_missing_span(&mut self, from: i64, until: i64, reason: &str) {
        if let Some(last) = self.missing_ranges.last_mut()
            && last.reason == reason
            && from <= last.until.saturating_add(60_000)
        {
            last.from = last.from.min(from);
            last.until = last.until.max(until);
            return;
        }
        self.missing_ranges.push(TrafficMissingRange {
            from,
            until,
            reason: reason.to_owned(),
        });
        if self.missing_ranges.len() > MAX_MISSING_RANGES {
            let excess = self.missing_ranges.len() - MAX_MISSING_RANGES;
            self.missing_ranges.drain(..excess);
        }
    }
}

impl Inner {
    pub(super) fn open_desktop(layout: Layout) -> Result<Self, TrafficError> {
        let storage_config = StorageConfigStore::read(&layout)
            .unwrap_or_else(|_| StorageConfig::default_for(&layout));
        let custom = storage_config.uses_custom_data_dir(&layout);
        let target_dir = storage_config.effective_traffic_dir(&layout);

        let (segments, active_dir, degraded, last_error) = if custom {
            match verify_ready_for_background(&layout, &storage_config) {
                Ok(_) => {
                    fs::create_dir_all(&target_dir)?;
                    (
                        Segments::open(&target_dir)?,
                        target_dir.clone(),
                        false,
                        None,
                    )
                }
                Err(err) => {
                    let fallback = layout.runtime.join("degraded-traffic-history");
                    fs::create_dir_all(&fallback)?;
                    (
                        Segments::open(&fallback)?,
                        fallback,
                        true,
                        Some(err.to_string()),
                    )
                }
            }
        } else {
            super::legacy::prepare(&target_dir, &target_dir.with_extension("json"), None)?;
            (
                Segments::open(&target_dir)?,
                target_dir.clone(),
                false,
                None,
            )
        };

        let settings_root = if degraded {
            &layout.traffic_history
        } else {
            &active_dir
        };
        let (settings, settings_len) = load_or_init_settings(settings_root, !degraded && !custom)?;

        Ok(Self {
            segments,
            ceiling: None,
            settings,
            settings_len,
            pending: HashMap::new(),
            last_persist: Instant::now(),
            openwrt: None,
            desktop: Some(DesktopRuntime {
                layout,
                storage_config,
                active_dir,
                degraded,
                last_saved_at: None,
                last_error,
                missing_ranges: Vec::new(),
            }),
        })
    }
}

fn load_or_init_settings(
    root: &std::path::Path,
    create_if_missing: bool,
) -> Result<(TrafficSettings, u64), TrafficError> {
    match fs::read(root.join(SETTINGS_FILE)) {
        Ok(bytes) => {
            let parsed: TrafficSettings = serde_json::from_slice(&bytes)?;
            traffic_rotation::validate(&parsed)?;
            Ok((parsed, bytes.len() as u64))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let defaults = TrafficSettings::default();
            if create_if_missing && root.is_dir() {
                write_settings(root, &defaults)?;
            }
            let len = serde_json::to_vec(&defaults)?.len() as u64;
            Ok((defaults, len))
        }
        Err(error) => Err(error.into()),
    }
}

pub(super) fn estimate_pending_bytes(pending: &HashMap<RecordKey, Totals>) -> u64 {
    pending.keys().map(|key| key.label.len() as u64 + 48).sum()
}

pub(super) fn effective_desktop_disk_limit(inner: &Inner, dt: &DesktopRuntime) -> Option<u64> {
    if dt.layout.storage_config.is_file() {
        capped(
            TrafficSettings {
                max_bytes: dt.storage_config.traffic_disk_max_bytes,
                ..inner.settings.clone()
            },
            inner.ceiling,
        )
        .max_bytes
    } else {
        inner.settings.max_bytes
    }
}

pub(super) fn evict_pending_for_ram_budget(inner: &mut Inner) {
    let Some(dt) = inner.desktop.as_mut() else {
        return;
    };
    let max_bytes = dt.storage_config.traffic_memory_max_bytes;
    if estimate_pending_bytes(&inner.pending) <= max_bytes {
        return;
    }
    let mut times: Vec<i64> = inner.pending.keys().map(|k| k.time).collect();
    times.sort_unstable();
    times.dedup();
    let mut dropped_min: Option<i64> = None;
    let mut dropped_max: Option<i64> = None;
    for bucket in times {
        if estimate_pending_bytes(&inner.pending) <= max_bytes {
            break;
        }
        inner.pending.retain(|k, _| k.time != bucket);
        dropped_min = Some(dropped_min.map_or(bucket, |cur| cur.min(bucket)));
        dropped_max = Some(dropped_max.map_or(bucket, |cur| cur.max(bucket)));
    }
    if let (Some(from), Some(until)) = (dropped_min, dropped_max)
        && let Some(dt) = inner.desktop.as_mut()
    {
        dt.record_missing_span(
            from,
            until.saturating_add(60_000),
            "memory_ceiling_unsynced",
        );
    }
}

pub(super) fn build_desktop_persistence_view(inner: &Inner) -> Option<TrafficPersistenceView> {
    let dt = inner.desktop.as_ref()?;
    let inspection = inspect_storage_target(&dt.layout, &dt.storage_config);
    let custom = dt.storage_config.uses_custom_data_dir(&dt.layout);
    let health_err = if custom {
        verify_ready_for_background(&dt.layout, &dt.storage_config)
            .err()
            .map(|err| err.to_string())
    } else {
        None
    };
    let ram_bytes = estimate_pending_bytes(&inner.pending);
    Some(TrafficPersistenceView {
        media_kind: inspection.media_kind,
        data_dir: dt
            .storage_config
            .effective_traffic_dir(&dt.layout)
            .display()
            .to_string(),
        ram_bytes,
        ram_max_bytes: dt.storage_config.traffic_memory_max_bytes,
        disk_bytes: if dt.degraded {
            0
        } else {
            inner.segments.storage_bytes()
        },
        disk_max_bytes: effective_desktop_disk_limit(inner, dt),
        unsynced_bytes: ram_bytes,
        save_interval_seconds: dt.storage_config.stats_save_interval_seconds,
        save_on_shutdown: dt.storage_config.save_stats_on_shutdown,
        last_saved_at: dt.last_saved_at,
        storage_error: health_err.or_else(|| dt.last_error.clone()),
        disk_busy_partial: false,
        missing_ranges: dt.missing_ranges.clone(),
    })
}

pub(crate) struct StagedStorageSwitch {
    desktop_segments: Option<(PathBuf, Segments)>,
}

fn prepare_desktop_storage_switch(
    inner: &mut Inner,
    next: &StorageConfig,
) -> Result<Option<(PathBuf, Segments)>, TrafficError> {
    let Some(dt) = inner.desktop.as_mut() else {
        return Ok(None);
    };
    if next.uses_custom_data_dir(&dt.layout)
        && let Err(err) = verify_ready_for_background(&dt.layout, next)
    {
        dt.last_error = Some(err.to_string());
        return Err(TrafficError::MountGuard(err));
    }
    let next_dir = next.effective_traffic_dir(&dt.layout);
    if dt.degraded || dt.active_dir != next_dir {
        if let Err(err) = fs::create_dir_all(&next_dir) {
            dt.last_error = Some(err.to_string());
            return Err(err.into());
        }
        return match Segments::open(&next_dir) {
            Ok(opened) => Ok(Some((next_dir, opened))),
            Err(err) => {
                dt.last_error = Some(err.to_string());
                Err(err)
            }
        };
    }
    Ok(None)
}

pub(super) fn verify_desktop_mutation_ready(inner: &mut Inner) -> Result<(), TrafficError> {
    let Some(dt) = inner.desktop.as_mut() else {
        return Ok(());
    };
    if let Ok(latest) = StorageConfigStore::read(&dt.layout) {
        dt.storage_config = latest;
    }
    if dt.storage_config.uses_custom_data_dir(&dt.layout)
        && let Err(err) = verify_ready_for_background(&dt.layout, &dt.storage_config)
    {
        dt.last_error = Some(err.to_string());
        return Err(TrafficError::MountGuard(err));
    }
    let target_dir = dt.storage_config.effective_traffic_dir(&dt.layout);
    if dt.degraded || dt.active_dir != target_dir {
        fs::create_dir_all(&target_dir)?;
        inner.segments = Segments::open(&target_dir)?;
        dt.active_dir = target_dir;
        dt.degraded = false;
    }
    dt.last_error = None;
    Ok(())
}

pub(super) fn update_desktop_settings(
    inner: &mut Inner,
    settings: TrafficSettings,
    now: i64,
) -> Result<(), TrafficError> {
    let compact = serde_json::to_vec(&settings)?;
    let changed =
        inner.settings != settings || !inner.segments.root().join(SETTINGS_FILE).is_file();
    if changed {
        replace_metadata(inner.segments.root(), SETTINGS_FILE, &compact)?;
        inner.segments.settings_replaced()?;
    }
    if let Some(dt) = inner.desktop.as_mut()
        && !dt.layout.storage_config.is_file()
    {
        dt.storage_config.traffic_disk_max_bytes = settings.max_bytes;
    }
    inner.settings = settings;
    inner.settings_len = compact.len() as u64;
    persist_desktop_locked(inner, now).map(|_| ())
}

pub(super) fn persist_desktop_locked(inner: &mut Inner, now: i64) -> Result<bool, TrafficError> {
    if inner.desktop.is_some()
        && let Err(err) = verify_desktop_mutation_ready(inner)
    {
        evict_pending_for_ram_budget(inner);
        return Err(err);
    }

    let cutoff = traffic_rotation::storage_cutoff(&inner.settings, now).unwrap_or(i64::MIN);
    let cutoff = inner.segments.visible_since(cutoff);
    let rows = collect_pending_rows(inner, cutoff);
    let limit = inner
        .desktop
        .as_ref()
        .map_or(inner.settings.max_bytes, |dt| {
            effective_desktop_disk_limit(inner, dt)
        });
    let had_rows = !rows.is_empty();
    let bytes_before = inner.segments.storage_bytes();
    inner
        .segments
        .persist(&rows, cutoff, limit, inner.settings_len)?;
    inner.pending.clear();
    inner.last_persist = Instant::now();
    inner.segments.sync_publication()?;
    let bytes_after = inner.segments.storage_bytes();
    let wrote = had_rows || bytes_after != bytes_before;
    if let Some(dt) = inner.desktop.as_mut() {
        dt.last_error = None;
        if wrote {
            dt.last_saved_at = Some(now);
        }
    }
    Ok(wrote)
}

impl TrafficStore {
    pub(crate) async fn lock_storage_update(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.disk_lock.lock().await
    }

    pub(crate) async fn prepare_storage_switch_locked(
        self: &Arc<Self>,
        next: StorageConfig,
    ) -> Result<StagedStorageSwitch, TrafficError> {
        self.blocking(move |store| {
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
                return Ok(StagedStorageSwitch {
                    desktop_segments: None,
                });
            }
            let desktop_segments = prepare_desktop_storage_switch(inner, &next)?;
            Ok(StagedStorageSwitch { desktop_segments })
        })
        .await
    }

    pub(crate) async fn commit_storage_switch_locked(
        self: &Arc<Self>,
        next: StorageConfig,
        staged: StagedStorageSwitch,
    ) {
        let _ = self
            .blocking(move |store| {
                let mut guard = store.lock()?;
                let inner = guard.ready()?;
                if let Some(ow) = inner.openwrt.as_mut() {
                    let dir_changed = ow.storage_config.data_dir != next.data_dir;
                    ow.storage_config = next;
                    if dir_changed {
                        ow.last_disk_watermark = None;
                        ow.disk_bytes = 0;
                    }
                    ow.last_error = None;
                } else if let Some(dt) = inner.desktop.as_mut() {
                    if let Some((next_dir, opened)) = staged.desktop_segments {
                        inner.segments = opened;
                        dt.active_dir = next_dir;
                        dt.degraded = false;
                    }
                    dt.storage_config = next;
                    dt.last_error = None;
                }
                Ok(())
            })
            .await;
        self.schedule_notify.notify_waiters();
    }

    pub(crate) fn maintain_desktop_ram_now(&self) -> Result<(), TrafficError> {
        if let super::startup::StoreState::Ready(inner) = &mut *self.lock()? {
            evict_pending_for_ram_budget(inner);
        }
        Ok(())
    }

    pub(crate) async fn flush_managed_to_disk(self: &Arc<Self>) -> Result<bool, TrafficError> {
        let is_openwrt = self
            .blocking(|s| Ok(s.lock()?.ready()?.openwrt.is_some()))
            .await?;
        if is_openwrt {
            return self.sync_ram_to_disk().await;
        }
        let _disk_guard = self.disk_lock.lock().await;
        self.blocking(|s| {
            let mut state = s.lock()?;
            let inner = state.ready()?;
            persist_desktop_locked(inner, Utc::now().timestamp_millis())
        })
        .await
    }
}
