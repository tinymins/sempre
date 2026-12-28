use sempre_state::{
    Layout, StorageConfig, StorageConfigStore, StorageMediaKind, inspect_storage_target,
    verify_ready_for_background,
};
use serde::Serialize;

use super::{Inner, cursor::SourceWatermark, segments::Segments};

const MAX_MISSING_RANGES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct TrafficMissingRange {
    pub(crate) from: i64,
    pub(crate) until: i64,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct TrafficPersistenceView {
    pub(crate) media_kind: StorageMediaKind,
    pub(crate) data_dir: String,
    pub(crate) ram_bytes: u64,
    pub(crate) ram_max_bytes: u64,
    pub(crate) disk_bytes: u64,
    pub(crate) disk_max_bytes: Option<u64>,
    pub(crate) unsynced_bytes: u64,
    pub(crate) save_interval_seconds: u64,
    pub(crate) save_on_shutdown: bool,
    pub(crate) last_saved_at: Option<i64>,
    pub(crate) storage_error: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) disk_busy_partial: bool,
    pub(crate) missing_ranges: Vec<TrafficMissingRange>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(value: &bool) -> bool {
    !*value
}

pub(super) struct OpenwrtRuntime {
    pub(super) layout: Layout,
    pub(super) storage_config: StorageConfig,
    pub(super) last_disk_watermark: Option<SourceWatermark>,
    pub(super) disk_bytes: u64,
    pub(super) last_saved_at: Option<i64>,
    pub(super) last_error: Option<String>,
    pub(super) missing_ranges: Vec<TrafficMissingRange>,
}

impl OpenwrtRuntime {
    pub(super) fn new(layout: Layout) -> Self {
        let storage_config = StorageConfigStore::read(&layout)
            .unwrap_or_else(|_| StorageConfig::default_for(&layout));
        let (last_disk_watermark, disk_bytes, last_error) =
            match verify_ready_for_background(&layout, &storage_config) {
                Ok(_) => {
                    let traffic_dir = storage_config.traffic_dir();
                    if traffic_dir.join("cursor").is_file() {
                        match Segments::inspect(&traffic_dir) {
                            Ok(disk) => {
                                (disk.source_watermark().cloned(), disk.storage_bytes(), None)
                            }
                            Err(err) => (None, 0, Some(err.to_string())),
                        }
                    } else {
                        (None, 0, None)
                    }
                }
                Err(err) => (None, 0, Some(err.to_string())),
            };
        Self {
            layout,
            storage_config,
            last_disk_watermark,
            disk_bytes,
            last_saved_at: None,
            last_error,
            missing_ranges: Vec::new(),
        }
    }

    pub(super) fn record_missing_ranges(&mut self, spans: Vec<(i64, i64)>, reason: &str) {
        for (from, until) in spans {
            if let Some(last) = self.missing_ranges.last_mut()
                && last.reason == reason
                && from <= last.until.saturating_add(60_000)
            {
                last.from = last.from.min(from);
                last.until = last.until.max(until);
                continue;
            }
            self.missing_ranges.push(TrafficMissingRange {
                from,
                until,
                reason: reason.to_owned(),
            });
        }
        if self.missing_ranges.len() > MAX_MISSING_RANGES {
            let excess = self.missing_ranges.len() - MAX_MISSING_RANGES;
            self.missing_ranges.drain(..excess);
        }
    }
}

pub(super) fn build_persistence_view(inner: &Inner) -> Option<TrafficPersistenceView> {
    if inner.desktop.is_some() {
        return super::desktop_policy::build_desktop_persistence_view(inner);
    }
    let ow = inner.openwrt.as_ref()?;
    let inspection = inspect_storage_target(&ow.layout, &ow.storage_config);
    let is_tmpfs = inspection.media_kind == StorageMediaKind::Tmpfs;
    let health_err = if is_tmpfs {
        None
    } else {
        verify_ready_for_background(&ow.layout, &ow.storage_config)
            .err()
            .map(|err| err.to_string())
    };
    let unsynced_bytes = if is_tmpfs {
        0
    } else {
        inner
            .segments
            .unsynced_bytes(ow.last_disk_watermark.as_ref())
    };
    Some(TrafficPersistenceView {
        media_kind: inspection.media_kind,
        data_dir: ow.storage_config.data_dir.clone(),
        ram_bytes: inner.segments.storage_bytes(),
        ram_max_bytes: ow.storage_config.traffic_memory_max_bytes,
        disk_bytes: if is_tmpfs { 0 } else { ow.disk_bytes },
        disk_max_bytes: if is_tmpfs {
            None
        } else {
            ow.storage_config.traffic_disk_max_bytes
        },
        unsynced_bytes,
        save_interval_seconds: ow.storage_config.stats_save_interval_seconds,
        save_on_shutdown: ow.storage_config.save_stats_on_shutdown,
        last_saved_at: ow.last_saved_at,
        storage_error: health_err.or_else(|| ow.last_error.clone()),
        disk_busy_partial: false,
        missing_ranges: ow.missing_ranges.clone(),
    })
}
