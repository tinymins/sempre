use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{Layout, write_atomic};

pub const STORAGE_SCHEMA: u32 = 1;
pub const DEFAULT_STATS_SAVE_INTERVAL_SECONDS: u64 = 86_400;
pub const DEFAULT_DESKTOP_STATS_SAVE_INTERVAL_SECONDS: u64 = 60;
pub const MIN_STATS_SAVE_INTERVAL_SECONDS: u64 = 60;
pub const MAX_STATS_SAVE_INTERVAL_SECONDS: u64 = 7 * 86_400;
pub const DEFAULT_TRAFFIC_MEMORY_MAX_BYTES: u64 = 4 << 20;
pub const MIN_TRAFFIC_MEMORY_MAX_BYTES: u64 = 1 << 20;
pub const MAX_TRAFFIC_MEMORY_MAX_BYTES: u64 = 64 << 20;
pub const DEFAULT_TRAFFIC_DISK_MAX_BYTES: u64 = 128 << 20;
pub const DEFAULT_DESKTOP_TRAFFIC_DISK_MAX_BYTES: u64 = 32 << 20;
pub const MIN_TRAFFIC_DISK_MAX_BYTES: u64 = 1 << 20;
pub const MAX_TRAFFIC_DISK_MAX_BYTES: u64 = 10 << 30;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageConfig {
    #[serde(default = "default_schema")]
    pub schema: u32,
    pub data_dir: String,
    #[serde(default = "default_stats_save_interval_seconds")]
    pub stats_save_interval_seconds: u64,
    #[serde(default = "default_true")]
    pub save_stats_on_shutdown: bool,
    #[serde(default = "default_traffic_memory_max_bytes")]
    pub traffic_memory_max_bytes: u64,
    #[serde(default = "default_traffic_disk_max_bytes")]
    pub traffic_disk_max_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_store_id: Option<String>,
}

const fn default_schema() -> u32 {
    STORAGE_SCHEMA
}

const fn default_stats_save_interval_seconds() -> u64 {
    DEFAULT_STATS_SAVE_INTERVAL_SECONDS
}

const fn default_true() -> bool {
    true
}

const fn default_traffic_memory_max_bytes() -> u64 {
    DEFAULT_TRAFFIC_MEMORY_MAX_BYTES
}

#[allow(clippy::unnecessary_wraps)]
const fn default_traffic_disk_max_bytes() -> Option<u64> {
    Some(DEFAULT_TRAFFIC_DISK_MAX_BYTES)
}

#[derive(Debug, Error)]
pub enum StorageConfigError {
    #[error("read storage configuration {path}: {source}")]
    Read { path: PathBuf, source: io::Error },
    #[error("decode storage configuration {path}: {source}")]
    Decode {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("encode storage configuration: {0}")]
    Encode(serde_json::Error),
    #[error("write storage configuration {path}: {source}")]
    Write { path: PathBuf, source: io::Error },
    #[error("unsupported storage configuration schema {0}")]
    UnsupportedSchema(u32),
    #[error("invalid storage configuration: {0}")]
    Invalid(String),
}

impl StorageConfig {
    pub fn default_data_dir(layout: &Layout) -> PathBuf {
        if layout.openwrt {
            volatile_root(layout).join("data")
        } else {
            layout.home.join("data")
        }
    }

    pub fn default_for(layout: &Layout) -> Self {
        let data_dir = Self::default_data_dir(layout);
        Self {
            schema: STORAGE_SCHEMA,
            data_dir: data_dir.display().to_string(),
            stats_save_interval_seconds: if layout.openwrt {
                DEFAULT_STATS_SAVE_INTERVAL_SECONDS
            } else {
                DEFAULT_DESKTOP_STATS_SAVE_INTERVAL_SECONDS
            },
            save_stats_on_shutdown: true,
            traffic_memory_max_bytes: DEFAULT_TRAFFIC_MEMORY_MAX_BYTES,
            traffic_disk_max_bytes: if layout.openwrt {
                Some(DEFAULT_TRAFFIC_DISK_MAX_BYTES)
            } else {
                default_desktop_traffic_disk_max_bytes(layout)
            },
            bound_store_id: None,
        }
    }

    pub fn uses_custom_data_dir(&self, layout: &Layout) -> bool {
        if layout.openwrt {
            return true;
        }
        Self::normalize_data_dir(&self.data_dir)
            != Self::normalize_data_dir(&Self::default_data_dir(layout).display().to_string())
    }

    pub fn effective_traffic_dir(&self, layout: &Layout) -> PathBuf {
        if !layout.openwrt && !self.uses_custom_data_dir(layout) {
            layout.traffic_history.clone()
        } else {
            self.traffic_dir()
        }
    }

    pub fn effective_core_dir(&self, layout: &Layout, core: &str) -> PathBuf {
        if !layout.openwrt && !self.uses_custom_data_dir(layout) {
            layout.core_data.join(core)
        } else {
            self.data_path().join(core)
        }
    }

    pub fn normalize_data_dir(raw: &str) -> String {
        let trimmed = raw.trim();
        let path = Path::new(trimmed);
        if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
            return trimmed.to_owned();
        }
        let mut normalized = PathBuf::new();
        for component in path.components() {
            match component {
                Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
                Component::RootDir => normalized.push(std::path::MAIN_SEPARATOR_STR),
                Component::Normal(part) => normalized.push(part),
                Component::CurDir => {}
                Component::ParentDir => return trimmed.to_owned(),
            }
        }
        normalized.display().to_string()
    }

    pub fn data_path(&self) -> PathBuf {
        PathBuf::from(Self::normalize_data_dir(&self.data_dir))
    }

    pub fn traffic_dir(&self) -> PathBuf {
        self.data_path().join("traffic")
    }

    pub fn sing_box_dir(&self) -> PathBuf {
        self.data_path().join("sing-box")
    }

    pub fn validate(&self) -> Result<(), StorageConfigError> {
        if self.schema != STORAGE_SCHEMA {
            return Err(StorageConfigError::UnsupportedSchema(self.schema));
        }
        let trimmed = self.data_dir.trim();
        if trimmed.is_empty() || trimmed.contains(['\0', '\r', '\n']) {
            return Err(StorageConfigError::Invalid(
                "data_dir must not be empty or contain control characters".into(),
            ));
        }
        let path = Path::new(trimmed);
        if !path.is_absolute() || is_reserved_system_directory(path) {
            return Err(StorageConfigError::Invalid(
                "data_dir must be a dedicated absolute subdirectory, not a system root directory"
                    .into(),
            ));
        }
        if path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            return Err(StorageConfigError::Invalid(
                "data_dir must not contain '..' segments".into(),
            ));
        }
        if self.stats_save_interval_seconds != 0
            && !(MIN_STATS_SAVE_INTERVAL_SECONDS..=MAX_STATS_SAVE_INTERVAL_SECONDS)
                .contains(&self.stats_save_interval_seconds)
        {
            return Err(StorageConfigError::Invalid(format!(
                "stats_save_interval_seconds must be 0 or between {MIN_STATS_SAVE_INTERVAL_SECONDS} and {MAX_STATS_SAVE_INTERVAL_SECONDS}"
            )));
        }
        if !(MIN_TRAFFIC_MEMORY_MAX_BYTES..=MAX_TRAFFIC_MEMORY_MAX_BYTES)
            .contains(&self.traffic_memory_max_bytes)
        {
            return Err(StorageConfigError::Invalid(format!(
                "traffic_memory_max_bytes must be between {MIN_TRAFFIC_MEMORY_MAX_BYTES} and {MAX_TRAFFIC_MEMORY_MAX_BYTES}"
            )));
        }
        if let Some(bytes) = self.traffic_disk_max_bytes
            && !(MIN_TRAFFIC_DISK_MAX_BYTES..=MAX_TRAFFIC_DISK_MAX_BYTES).contains(&bytes)
        {
            return Err(StorageConfigError::Invalid(format!(
                "traffic_disk_max_bytes must be between {MIN_TRAFFIC_DISK_MAX_BYTES} and {MAX_TRAFFIC_DISK_MAX_BYTES}"
            )));
        }
        Ok(())
    }
}

pub struct StorageConfigStore;

impl StorageConfigStore {
    pub fn read(layout: &Layout) -> Result<StorageConfig, StorageConfigError> {
        let path = &layout.storage_config;
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(StorageConfig::default_for(layout));
            }
            Err(source) => {
                return Err(StorageConfigError::Read {
                    path: path.clone(),
                    source,
                });
            }
        };
        let mut config: StorageConfig =
            serde_json::from_slice(&bytes).map_err(|source| StorageConfigError::Decode {
                path: path.clone(),
                source,
            })?;
        config.data_dir = StorageConfig::normalize_data_dir(&config.data_dir);
        config.validate()?;
        Ok(config)
    }

    pub fn save(layout: &Layout, config: &StorageConfig) -> Result<(), StorageConfigError> {
        let mut normalized = config.clone();
        normalized.data_dir = StorageConfig::normalize_data_dir(&normalized.data_dir);
        normalized.validate()?;
        let path = &layout.storage_config;
        if let Ok(existing_bytes) = fs::read(path)
            && let Ok(mut existing) = serde_json::from_slice::<StorageConfig>(&existing_bytes)
        {
            existing.data_dir = StorageConfig::normalize_data_dir(&existing.data_dir);
            if existing == normalized {
                return Ok(());
            }
        }
        let mut encoded =
            serde_json::to_vec_pretty(&normalized).map_err(StorageConfigError::Encode)?;
        encoded.push(b'\n');
        write_atomic(path, &encoded, 0o600).map_err(|source| StorageConfigError::Write {
            path: path.clone(),
            source,
        })
    }
}

pub(crate) fn volatile_root(layout: &Layout) -> &Path {
    layout.runtime.parent().unwrap_or(&layout.runtime)
}

fn default_desktop_traffic_disk_max_bytes(layout: &Layout) -> Option<u64> {
    for candidate in [
        layout.traffic_history.join("settings.json"),
        layout.traffic_history.with_extension("json"),
    ] {
        let Ok(bytes) = fs::read(&candidate) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let Some(max_field) = parsed
            .get("max_bytes")
            .or_else(|| parsed.pointer("/settings/max_bytes"))
        else {
            continue;
        };
        if max_field.is_null() {
            return None;
        }
        if let Some(limit) = max_field.as_u64() {
            return Some(limit.clamp(MIN_TRAFFIC_DISK_MAX_BYTES, MAX_TRAFFIC_DISK_MAX_BYTES));
        }
    }
    Some(DEFAULT_DESKTOP_TRAFFIC_DISK_MAX_BYTES)
}

pub(crate) fn is_reserved_system_directory(path: &Path) -> bool {
    const UNIX_RESERVED: &[&str] = &[
        "/",
        "/bin",
        "/dev",
        "/etc",
        "/lib",
        "/lib64",
        "/media",
        "/mnt",
        "/overlay",
        "/proc",
        "/rom",
        "/root",
        "/run",
        "/sbin",
        "/sys",
        "/tmp",
        "/usr",
        "/var",
        "/Applications",
        "/Library",
        "/System",
        "/Users",
        "/Volumes",
        "/private",
        "/private/etc",
        "/private/tmp",
        "/private/var",
    ];
    const WINDOWS_TOP_RESERVED: &[&str] = &[
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
        "users",
        "system volume information",
        "$recycle.bin",
        "perflogs",
        "recovery",
    ];
    if path.parent().is_none() {
        return true;
    }
    let components: Vec<_> = path.components().collect();
    if matches!(
        components.as_slice(),
        [Component::Prefix(_), Component::RootDir]
    ) {
        return true;
    }
    if let [
        Component::Prefix(_),
        Component::RootDir,
        Component::Normal(top),
    ] = components.as_slice()
    {
        let lower = top.to_string_lossy().to_ascii_lowercase();
        if WINDOWS_TOP_RESERVED.contains(&lower.as_str()) {
            return true;
        }
    }
    let normalized = path.to_str().map(|s| s.trim_end_matches(['/', '\\']));
    match normalized {
        Some("" | "/") => true,
        Some(candidate) => UNIX_RESERVED.contains(&candidate),
        None => false,
    }
}
