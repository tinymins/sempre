use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    Layout, StorageConfig,
    mountinfo::{MountEntry, classify_fstype, covering_mount, read_system_mounts},
    storage_config::volatile_root,
    write_atomic,
};

pub const STORE_ID_FILE: &str = ".sempre-storage-id";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageMediaKind {
    Tmpfs,
    SystemOverlay,
    ExternalDisk,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum StorageHealth {
    Ready,
    Unmounted,
    DirectoryMissing,
    StoreIdMismatch { expected: String, found: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageInspection {
    pub data_dir: PathBuf,
    pub media_kind: StorageMediaKind,
    pub filesystem: Option<String>,
    pub mount_point: Option<PathBuf>,
    pub available_bytes: Option<u64>,
    pub health: StorageHealth,
    pub store_id: Option<String>,
}

#[derive(Debug, Error)]
pub enum MountGuardError {
    #[error("external storage target {0} is not mounted; refusing to write into root/overlay")]
    Unmounted(PathBuf),
    #[error("storage directory {0} does not exist on mounted media")]
    DirectoryMissing(PathBuf),
    #[error(
        "storage device mismatch at {path} (expected {expected}, found {found}); confirm rebind to continue"
    )]
    StoreIdMismatch {
        path: PathBuf,
        expected: String,
        found: String,
    },
    #[error("prepare storage directory {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
}

pub fn inspect_storage_target(layout: &Layout, config: &StorageConfig) -> StorageInspection {
    let mounts = is_real_root_openwrt(layout)
        .then(read_system_mounts)
        .flatten();
    inspect_storage_target_with_mounts(layout, config, mounts.as_deref())
}

pub fn inspect_storage_target_with_mounts(
    layout: &Layout,
    config: &StorageConfig,
    mounts: Option<&[MountEntry]>,
) -> StorageInspection {
    let target = config.data_path();
    let prefix = host_prefix(layout);
    let volatile = volatile_root(layout);
    let covering = mounts.and_then(|items| covering_mount(&target, items));
    let filesystem = covering.map(|entry| entry.fstype.clone());
    let mount_point = covering.map(|entry| entry.mount_point.clone());

    if target.starts_with(volatile)
        || target.starts_with(prefix.join("tmp"))
        || covering.is_some_and(|entry| matches!(entry.fstype.as_str(), "tmpfs" | "ramfs"))
    {
        return StorageInspection {
            available_bytes: available_space_near(&target),
            data_dir: target,
            media_kind: StorageMediaKind::Tmpfs,
            filesystem: filesystem.or_else(|| Some("tmpfs".into())),
            mount_point,
            health: StorageHealth::Ready,
            store_id: None,
        };
    }

    if is_system_flash_path(layout, &prefix, &target) {
        let store_id = read_store_id(&target);
        let health = persistent_dir_health(
            &target,
            config.bound_store_id.as_deref(),
            store_id.as_deref(),
        );
        return StorageInspection {
            available_bytes: available_space_near(&target),
            data_dir: target,
            media_kind: StorageMediaKind::SystemOverlay,
            filesystem,
            mount_point,
            health,
            store_id,
        };
    }

    if !external_target_is_mounted(layout, &prefix, &target, mounts, covering) {
        return StorageInspection {
            data_dir: target,
            media_kind: covering.map_or(StorageMediaKind::ExternalDisk, |entry| {
                classify_fstype(&entry.fstype)
            }),
            filesystem,
            mount_point,
            available_bytes: None,
            health: StorageHealth::Unmounted,
            store_id: None,
        };
    }

    let media_kind = covering.map_or(StorageMediaKind::ExternalDisk, |entry| {
        classify_fstype(&entry.fstype)
    });
    let store_id = read_store_id(&target);
    let health = persistent_dir_health(
        &target,
        config.bound_store_id.as_deref(),
        store_id.as_deref(),
    );
    StorageInspection {
        available_bytes: available_space_near(&target),
        data_dir: target,
        media_kind,
        filesystem,
        mount_point,
        health,
        store_id,
    }
}

/// Validates and initializes directories for an explicit operator save or rebind.
/// Never creates directories on an unmounted external path.
pub fn prepare_and_bind(
    layout: &Layout,
    config: &mut StorageConfig,
    rebind: bool,
) -> Result<StorageInspection, MountGuardError> {
    let mounts = is_real_root_openwrt(layout)
        .then(read_system_mounts)
        .flatten();
    prepare_and_bind_with_mounts(layout, config, rebind, mounts.as_deref())
}

pub fn prepare_and_bind_with_mounts(
    layout: &Layout,
    config: &mut StorageConfig,
    rebind: bool,
    mounts: Option<&[MountEntry]>,
) -> Result<StorageInspection, MountGuardError> {
    let initial = inspect_storage_target_with_mounts(layout, config, mounts);
    if initial.health == StorageHealth::Unmounted {
        return Err(MountGuardError::Unmounted(initial.data_dir));
    }
    if initial.media_kind == StorageMediaKind::Tmpfs {
        config.bound_store_id = None;
        create_storage_subdirs(&initial.data_dir)?;
        return Ok(inspect_storage_target_with_mounts(layout, config, mounts));
    }

    let existing_id = read_store_id(&initial.data_dir);
    if let Some(expected) = config.bound_store_id.as_deref()
        && !rebind
    {
        match existing_id.as_deref() {
            Some(found) if found == expected => {}
            Some(found) => {
                return Err(MountGuardError::StoreIdMismatch {
                    path: initial.data_dir,
                    expected: expected.to_owned(),
                    found: found.to_owned(),
                });
            }
            None => {
                return Err(MountGuardError::StoreIdMismatch {
                    path: initial.data_dir,
                    expected: expected.to_owned(),
                    found: "<missing>".into(),
                });
            }
        }
    }

    create_storage_subdirs(&initial.data_dir)?;
    let store_id = if let Some(existing) = existing_id {
        existing
    } else {
        let generated = generate_store_id(&initial.data_dir);
        let id_path = initial.data_dir.join(STORE_ID_FILE);
        write_atomic(&id_path, format!("{generated}\n").as_bytes(), 0o600).map_err(|source| {
            MountGuardError::Io {
                path: id_path,
                source,
            }
        })?;
        generated
    };
    config.bound_store_id = Some(store_id);
    Ok(inspect_storage_target_with_mounts(layout, config, mounts))
}

/// Checks background readiness without ever calling `create_dir_all` on persistent paths.
pub fn verify_ready_for_background(
    layout: &Layout,
    config: &StorageConfig,
) -> Result<StorageInspection, MountGuardError> {
    let mounts = is_real_root_openwrt(layout)
        .then(read_system_mounts)
        .flatten();
    verify_ready_for_background_with_mounts(layout, config, mounts.as_deref())
}

pub fn verify_ready_for_background_with_mounts(
    layout: &Layout,
    config: &StorageConfig,
    mounts: Option<&[MountEntry]>,
) -> Result<StorageInspection, MountGuardError> {
    let inspection = inspect_storage_target_with_mounts(layout, config, mounts);
    match &inspection.health {
        StorageHealth::Ready => {
            if inspection.media_kind == StorageMediaKind::Tmpfs {
                create_storage_subdirs(&inspection.data_dir)?;
            }
            Ok(inspection)
        }
        StorageHealth::Unmounted => Err(MountGuardError::Unmounted(inspection.data_dir)),
        StorageHealth::DirectoryMissing => {
            Err(MountGuardError::DirectoryMissing(inspection.data_dir))
        }
        StorageHealth::StoreIdMismatch { expected, found } => {
            Err(MountGuardError::StoreIdMismatch {
                path: inspection.data_dir,
                expected: expected.clone(),
                found: found.clone(),
            })
        }
    }
}

fn create_storage_subdirs(data_dir: &Path) -> Result<(), MountGuardError> {
    for dir in [
        data_dir.to_path_buf(),
        data_dir.join("traffic"),
        data_dir.join("sing-box"),
    ] {
        fs::create_dir_all(&dir).map_err(|source| MountGuardError::Io {
            path: dir.clone(),
            source,
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if let Ok(meta) = fs::metadata(&dir)
                && meta.permissions().mode() & 0o777 != 0o700
            {
                let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            }
        }
    }
    Ok(())
}

fn persistent_dir_health(
    target: &Path,
    expected_id: Option<&str>,
    found_id: Option<&str>,
) -> StorageHealth {
    if !target.is_dir() {
        return match expected_id {
            Some(expected) => StorageHealth::StoreIdMismatch {
                expected: expected.to_owned(),
                found: "<missing>".into(),
            },
            None => StorageHealth::DirectoryMissing,
        };
    }
    match (expected_id, found_id) {
        (Some(expected), Some(found)) if expected == found => StorageHealth::Ready,
        (Some(expected), Some(found)) => StorageHealth::StoreIdMismatch {
            expected: expected.to_owned(),
            found: found.to_owned(),
        },
        (Some(expected), None) => StorageHealth::StoreIdMismatch {
            expected: expected.to_owned(),
            found: "<missing>".into(),
        },
        (None, _) => StorageHealth::Ready,
    }
}

fn external_target_is_mounted(
    layout: &Layout,
    prefix: &Path,
    target: &Path,
    mounts: Option<&[MountEntry]>,
    covering: Option<&MountEntry>,
) -> bool {
    if let (Some(entries), Some(entry)) = (mounts, covering) {
        let system_roots = [
            prefix.to_path_buf(),
            prefix.join("overlay"),
            prefix.join("rom"),
            prefix.join("etc"),
            layout.home.clone(),
        ];
        if system_roots.contains(&entry.mount_point) {
            return false;
        }
        let system_devs = system_roots
            .iter()
            .filter_map(|sys| covering_mount(sys, entries).map(|m| m.major_minor.as_str()))
            .collect::<Vec<_>>();
        if system_devs.contains(&entry.major_minor.as_str()) {
            return false;
        }
        if matches!(
            entry.fstype.as_str(),
            "overlay" | "overlayfs" | "squashfs" | "jffs2" | "ubifs"
        ) {
            return false;
        }
        if is_real_root_openwrt(layout) && shares_device_with_system(layout, prefix, target) {
            return false;
        }
        return true;
    }
    if mounts.is_some() {
        return false;
    }
    if is_real_root_openwrt(layout) {
        return !shares_device_with_system(layout, prefix, target);
    }
    // In isolated prefix layouts (`Layout::openwrt_at(tempdir)`), the mountpoint parent
    // (such as `<prefix>/mnt/ssd`) must already exist before `<prefix>/mnt/ssd/sempre` is mounted.
    target.parent().is_some_and(Path::is_dir)
}

#[cfg(unix)]
fn shares_device_with_system(layout: &Layout, prefix: &Path, target: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let Some(target_dev) = deepest_existing_ancestor(target)
        .and_then(|ancestor| fs::metadata(ancestor).ok())
        .map(|meta| meta.dev())
    else {
        return true;
    };
    [
        prefix,
        &layout.home,
        &prefix.join("overlay"),
        &prefix.join("rom"),
    ]
    .into_iter()
    .filter_map(|sys| fs::metadata(sys).ok().map(|meta| meta.dev()))
    .any(|sys_dev| sys_dev == target_dev)
}

#[cfg(not(unix))]
fn shares_device_with_system(_layout: &Layout, _prefix: &Path, _target: &Path) -> bool {
    false
}

fn deepest_existing_ancestor(mut path: &Path) -> Option<&Path> {
    loop {
        if path.exists() {
            return Some(path);
        }
        path = path.parent()?;
    }
}

fn available_space_near(target: &Path) -> Option<u64> {
    let ancestor = deepest_existing_ancestor(target)?;
    fs2::available_space(ancestor).ok()
}

fn is_system_flash_path(layout: &Layout, prefix: &Path, target: &Path) -> bool {
    target.starts_with(&layout.home)
        || target.starts_with(prefix.join("etc"))
        || target.starts_with(prefix.join("overlay"))
        || target.starts_with(prefix.join("rom"))
}

fn is_real_root_openwrt(layout: &Layout) -> bool {
    layout.openwrt && layout.home == Path::new("/etc/sempre")
}

fn host_prefix(layout: &Layout) -> PathBuf {
    if layout.openwrt
        && let Some(etc) = layout.home.parent()
        && etc.file_name().and_then(|n| n.to_str()) == Some("etc")
        && let Some(prefix) = etc.parent()
    {
        return prefix.to_path_buf();
    }
    PathBuf::from("/")
}

fn read_store_id(data_dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(data_dir.join(STORE_ID_FILE)).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn generate_store_id(data_dir: &Path) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let mut hasher = Sha256::new();
    hasher.update(
        Utc::now()
            .timestamp_nanos_opt()
            .unwrap_or_default()
            .to_le_bytes(),
    );
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    hasher.update(data_dir.as_os_str().as_encoded_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("store-{}", &digest[..32])
}
