use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use chrono::Utc;
use sempre_state::{Layout, MountGuardError, write_atomic};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Notify;

use crate::traffic_rotation::{self, RotationError, TrafficSettings};

pub(crate) mod cursor;
mod disk_sync;
mod http;
mod legacy;
mod persistence_view;
pub(crate) mod segments;
mod startup;

pub(crate) use http::router;
pub(crate) use persistence_view::TrafficPersistenceView;
use persistence_view::{OpenwrtRuntime, build_persistence_view};
use segments::Segments;
use startup::StoreState;

const SETTINGS_FILE: &str = "settings.json";
const BUCKET_MILLIS: i64 = 60_000;
const PERSIST_INTERVAL: Duration = Duration::from_mins(1);

#[derive(Debug, Error)]
pub(crate) enum TrafficError {
    #[error("traffic history file: {0}")]
    Io(#[from] std::io::Error),
    #[error("traffic history task: {0}")]
    Task(#[from] tokio::task::JoinError),
    #[error("traffic history JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error(
        "retaining the complete traffic history needs {required} bytes, exceeding the {limit}-byte limit; the original JSON is intact"
    )]
    ImportBudget { required: u64, limit: u64 },
    #[error("traffic history is initializing")]
    Initializing,
    #[error("traffic history initialization failed: {0}")]
    InitializationFailed(String),
    #[error("traffic history lock is poisoned")]
    Lock,
    #[error("unsupported traffic history schema {0}")]
    Schema(u32),
    #[error("invalid traffic history: {0}")]
    Invalid(&'static str),
    #[error(transparent)]
    Migration(#[from] sempre_state::MigrationError),
    #[error(transparent)]
    Rotation(#[from] RotationError),
    #[error(transparent)]
    MountGuard(#[from] MountGuardError),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialOrd, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TrafficDimension {
    Device,
    User,
    Host,
    Outbound,
    Process,
}

#[derive(Debug, Eq, Hash, PartialEq)]
struct RecordKey {
    time: i64,
    dimension: TrafficDimension,
    label: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Totals {
    download: i64,
    upload: i64,
}

impl Totals {
    fn add(&mut self, other: Self) {
        self.download += other.download;
        self.upload += other.upload;
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct Row(
    pub(crate) i64,
    pub(crate) TrafficDimension,
    pub(crate) String,
    pub(crate) i64,
    pub(crate) i64,
);

pub(super) struct Inner {
    segments: Segments,
    ceiling: Option<u64>,
    settings: TrafficSettings,
    settings_len: u64,
    pending: HashMap<RecordKey, Totals>,
    last_persist: Instant,
    openwrt: Option<OpenwrtRuntime>,
}

fn replace_metadata(root: &Path, name: &str, bytes: &[u8]) -> Result<(), TrafficError> {
    use std::io::Write;
    let mut temporary = tempfile::Builder::new()
        .prefix(".sempre-write-")
        .tempfile_in(root)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(root.join(name))
        .map_err(|error| error.error)?;
    Ok(())
}

fn write_settings(root: &Path, settings: &TrafficSettings) -> Result<(), TrafficError> {
    replace_metadata(root, SETTINGS_FILE, &serde_json::to_vec(settings)?)?;
    sempre_state::sync_directory(root)?;
    Ok(())
}

pub(crate) struct TrafficStore {
    state: Mutex<StoreState>,
    disk_lock: tokio::sync::Mutex<()>,
    schedule_notify: Notify,
}

#[derive(Debug, Serialize)]
pub(crate) struct TrafficTotal {
    pub(crate) label: String,
    pub(crate) download: i64,
    pub(crate) upload: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct TrafficHistory {
    pub(crate) settings: TrafficSettings,
    pub(crate) storage_bytes: usize,
    pub(crate) totals: Vec<TrafficTotal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) persistence: Option<TrafficPersistenceView>,
}

#[cfg(test)]
impl TrafficStore {
    pub(crate) fn open(path: impl AsRef<Path>) -> Result<Self, TrafficError> {
        Self::open_with_ceiling(path, None)
    }

    pub(crate) fn open_with_ceiling(
        path: impl AsRef<Path>,
        storage_ceiling: Option<u64>,
    ) -> Result<Self, TrafficError> {
        let inner = Inner::open(path.as_ref(), storage_ceiling)?;
        Ok(Self {
            state: Mutex::new(StoreState::Ready(Box::new(inner))),
            disk_lock: tokio::sync::Mutex::new(()),
            schedule_notify: Notify::new(),
        })
    }

    pub(crate) fn open_openwrt(layout: Layout) -> Result<Arc<Self>, TrafficError> {
        let inner = Inner::open_openwrt(layout)?;
        Ok(Arc::new(Self {
            state: Mutex::new(StoreState::Ready(Box::new(inner))),
            disk_lock: tokio::sync::Mutex::new(()),
            schedule_notify: Notify::new(),
        }))
    }

    pub(crate) async fn lock_disk_for_test(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.disk_lock.lock().await
    }
}

impl Inner {
    fn open(root: &Path, storage_ceiling: Option<u64>) -> Result<Self, TrafficError> {
        legacy::prepare(root, &root.with_extension("json"), storage_ceiling)?;
        let segments = Segments::open(root)?;
        let bytes = match std::fs::read(root.join(SETTINGS_FILE)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let settings = TrafficSettings::default();
                write_settings(root, &settings)?;
                serde_json::to_vec(&settings)?
            }
            Err(error) => return Err(error.into()),
        };
        let settings = serde_json::from_slice(&bytes)?;
        traffic_rotation::validate(&settings)?;
        Ok(Self {
            segments,
            ceiling: storage_ceiling,
            settings: capped(settings, storage_ceiling),
            settings_len: bytes.len() as u64,
            pending: HashMap::new(),
            last_persist: Instant::now(),
            openwrt: None,
        })
    }

    fn open_openwrt(layout: Layout) -> Result<Self, TrafficError> {
        let mut segments = Segments::open(&layout.traffic_history)?;
        segments.ensure_session_id()?;
        let (settings, settings_len) = match std::fs::read(&layout.traffic_settings) {
            Ok(bytes) => {
                let parsed: TrafficSettings = serde_json::from_slice(&bytes)?;
                traffic_rotation::validate(&parsed)?;
                (parsed, bytes.len() as u64)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let defaults = TrafficSettings::default();
                let len = serde_json::to_vec(&defaults)?.len() as u64;
                (defaults, len)
            }
            Err(error) => return Err(error.into()),
        };
        let openwrt = OpenwrtRuntime::new(layout);
        Ok(Self {
            segments,
            ceiling: None,
            settings,
            settings_len,
            pending: HashMap::new(),
            last_persist: Instant::now(),
            openwrt: Some(openwrt),
        })
    }
}

impl TrafficStore {
    pub(crate) fn record(&self, time: i64, deltas: Vec<TrafficDelta>) -> Result<(), TrafficError> {
        if deltas.is_empty() {
            return Ok(());
        }
        let mut state = self.lock()?;
        let pending = match &mut *state {
            StoreState::Initializing(buffer) => buffer,
            StoreState::Ready(inner) => &mut inner.pending,
            StoreState::Failed(_) => return Ok(()),
        };
        let time = time - time.rem_euclid(BUCKET_MILLIS);
        for delta in deltas {
            let key = RecordKey {
                time,
                dimension: delta.dimension,
                label: delta.label,
            };
            let entry = pending.entry(key).or_default();
            entry.add(Totals {
                download: delta.download,
                upload: delta.upload,
            });
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn history(
        &self,
        since: i64,
        dimension: TrafficDimension,
        now: i64,
    ) -> Result<TrafficHistory, TrafficError> {
        let mut state = self.lock()?;
        let inner = state.ready()?;
        let since = traffic_rotation::summary_cutoff(&inner.settings, now)
            .map_or(since, |cutoff| since.max(cutoff));
        summarize(inner, since, None, dimension, now)
    }

    pub(crate) fn update_settings(
        &self,
        settings: TrafficSettings,
        now: i64,
    ) -> Result<(), TrafficError> {
        let mut state = self.lock()?;
        let inner = state.ready()?;
        traffic_rotation::validate(&settings)?;
        let cutoff = traffic_rotation::storage_cutoff(&inner.settings, now).unwrap_or(i64::MIN);
        let settings_len = inner.settings_len;
        inner.segments.persist(&[], cutoff, None, settings_len)?;
        inner.pending.retain(|key, _| key.time >= cutoff);
        let settings = capped(settings, inner.ceiling);
        let mut data = serde_json::to_vec_pretty(&settings)?;
        data.push(b'\n');

        if let Some(ow) = inner.openwrt.as_ref() {
            if inner.settings != settings || !ow.layout.traffic_settings.is_file() {
                write_atomic(&ow.layout.traffic_settings, &data, 0o600)?;
            }
            inner.settings = settings;
            inner.settings_len = data.len() as u64;
            return persist_ram_only(inner, now);
        }

        let compact = serde_json::to_vec(&settings)?;
        replace_metadata(inner.segments.root(), SETTINGS_FILE, &compact)?;
        inner.settings = settings;
        inner.settings_len = compact.len() as u64;
        inner.segments.settings_replaced()?;
        persist(inner, now)
    }

    pub(crate) fn flush(&self) -> Result<(), TrafficError> {
        let mut state = self.lock()?;
        let inner = state.ready()?;
        let now = Utc::now().timestamp_millis();
        if inner.openwrt.is_some() {
            persist_ram_only(inner, now)
        } else {
            persist(inner, now)
        }
    }

    pub(crate) fn maintain(&self, now: i64) -> Result<(), TrafficError> {
        if let StoreState::Ready(inner) = &mut *self.lock()?
            && inner.last_persist.elapsed() >= PERSIST_INTERVAL
        {
            if inner.openwrt.is_some() {
                persist_ram_only(inner, now)?;
            } else {
                persist(inner, now)?;
            }
        }
        Ok(())
    }

    pub(crate) fn maintain_ram_now(&self, now: i64) -> Result<(), TrafficError> {
        if let StoreState::Ready(inner) = &mut *self.lock()? {
            persist_ram_only(inner, now)?;
        }
        Ok(())
    }

    pub(crate) async fn wait_schedule_change(&self) {
        self.schedule_notify.notified().await;
    }

    pub(crate) async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        operation: impl FnOnce(&Self) -> Result<T, TrafficError> + Send + 'static,
    ) -> Result<T, TrafficError> {
        let store = Arc::clone(self);
        tokio::task::spawn_blocking(move || operation(&store)).await?
    }

    fn lock(&self) -> Result<MutexGuard<'_, StoreState>, TrafficError> {
        self.state.lock().map_err(|_| TrafficError::Lock)
    }
}

fn collect_pending_rows(inner: &Inner, cutoff: i64) -> Vec<Row> {
    let mut rows: Vec<_> = inner
        .pending
        .iter()
        .filter(|(key, _)| key.time >= cutoff)
        .map(|(key, value)| {
            Row(
                key.time,
                key.dimension,
                key.label.clone(),
                value.download,
                value.upload,
            )
        })
        .collect();
    rows.sort_unstable_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    rows
}

fn persist(inner: &mut Inner, now: i64) -> Result<(), TrafficError> {
    let cutoff = traffic_rotation::storage_cutoff(&inner.settings, now).unwrap_or(i64::MIN);
    let cutoff = inner.segments.visible_since(cutoff);
    let rows = collect_pending_rows(inner, cutoff);
    inner
        .segments
        .persist(&rows, cutoff, inner.settings.max_bytes, inner.settings_len)?;
    inner.pending.clear();
    inner.last_persist = Instant::now();
    inner.segments.sync_publication()
}

pub(super) fn persist_ram_only(inner: &mut Inner, now: i64) -> Result<(), TrafficError> {
    let cutoff = traffic_rotation::storage_cutoff(&inner.settings, now).unwrap_or(i64::MIN);
    let cutoff = inner.segments.visible_since(cutoff);
    let rows = collect_pending_rows(inner, cutoff);
    if !rows.is_empty() {
        inner
            .segments
            .persist(&rows, cutoff, None, inner.settings_len)?;
        inner.segments.sync_publication()?;
        inner.pending.clear();
    }
    inner.last_persist = Instant::now();
    if let Some(ow) = inner.openwrt.as_mut() {
        let mem_limit = ow.storage_config.traffic_memory_max_bytes;
        let dropped = inner.segments.evict_for_ram_budget(
            mem_limit,
            inner.settings_len,
            ow.last_disk_watermark.as_ref(),
        )?;
        if !dropped.is_empty() {
            ow.record_missing_ranges(dropped, "memory_ceiling_unsynced");
        }
    }
    Ok(())
}

pub(super) fn summarize(
    inner: &Inner,
    since: i64,
    until: Option<i64>,
    dimension: TrafficDimension,
    now: i64,
) -> Result<TrafficHistory, TrafficError> {
    let since = traffic_rotation::storage_cutoff(&inner.settings, now)
        .map_or(since, |cutoff| since.max(cutoff));
    let since = inner.segments.visible_since(since);
    let until = until.unwrap_or(i64::MAX);
    let mut totals = HashMap::<String, Totals>::new();
    inner.segments.visit(since, until, |row| {
        if row.1 == dimension {
            totals.entry(row.2).or_default().add(Totals {
                download: row.3,
                upload: row.4,
            });
        }
    })?;
    for (key, delta) in &inner.pending {
        if (since..=until).contains(&key.time) && key.dimension == dimension {
            totals.entry(key.label.clone()).or_default().add(*delta);
        }
    }
    let mut totals = totals
        .into_iter()
        .map(|(label, totals)| TrafficTotal {
            label,
            download: totals.download,
            upload: totals.upload,
        })
        .collect::<Vec<_>>();
    totals.sort_by(|left, right| {
        (right.download + right.upload)
            .cmp(&(left.download + left.upload))
            .then_with(|| left.label.cmp(&right.label))
    });
    Ok(TrafficHistory {
        settings: inner.settings.clone(),
        storage_bytes: usize::try_from(inner.segments.storage_bytes() + inner.settings_len)
            .unwrap_or(usize::MAX),
        totals,
        persistence: build_persistence_view(inner),
    })
}

pub(crate) fn capped(mut settings: TrafficSettings, ceiling: Option<u64>) -> TrafficSettings {
    settings.max_bytes = match (settings.max_bytes, ceiling) {
        (Some(limit), Some(ceiling)) => Some(limit.min(ceiling)),
        (limit, ceiling) => limit.or(ceiling),
    };
    settings
}

#[derive(Debug)]
pub(crate) struct TrafficDelta {
    pub(crate) dimension: TrafficDimension,
    pub(crate) label: String,
    pub(crate) download: i64,
    pub(crate) upload: i64,
}
