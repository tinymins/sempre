use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

use crate::{
    Layout, Mode, MountGuardError, STORE_ID_FILE, StorageConfig, StorageHealth, StorageInspection,
    StorageMediaKind,
    storage_config::{is_reserved_system_directory, volatile_root},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountEntry {
    pub major_minor: String,
    pub mount_point: PathBuf,
    pub fstype: String,
    pub source: String,
}

pub fn parse_mountinfo(content: &str) -> Vec<MountEntry> {
    let mut entries = Vec::new();
    for line in content.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let mut left_fields = left.split_whitespace();
        let _mount_id = left_fields.next();
        let _parent_id = left_fields.next();
        let Some(major_minor) = left_fields.next() else {
            continue;
        };
        let _root = left_fields.next();
        let Some(raw_mount_point) = left_fields.next() else {
            continue;
        };
        let mut right_fields = right.split_whitespace();
        let Some(fstype) = right_fields.next() else {
            continue;
        };
        let source = right_fields.next().unwrap_or_default();
        entries.push(MountEntry {
            major_minor: major_minor.to_owned(),
            mount_point: PathBuf::from(unescape_mount_path(raw_mount_point)),
            fstype: fstype.to_owned(),
            source: source.to_owned(),
        });
    }
    entries
}

pub fn read_system_mounts() -> Option<Vec<MountEntry>> {
    let content = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let parsed = parse_mountinfo(&content);
    (!parsed.is_empty()).then_some(parsed)
}

pub(crate) fn covering_mount<'a>(
    target: &Path,
    mounts: &'a [MountEntry],
) -> Option<&'a MountEntry> {
    mounts
        .iter()
        .filter(|entry| target.starts_with(&entry.mount_point))
        .max_by_key(|entry| entry.mount_point.components().count())
}

pub(crate) fn classify_fstype(fstype: &str) -> StorageMediaKind {
    match fstype {
        "tmpfs" | "ramfs" => StorageMediaKind::Tmpfs,
        "overlay" | "overlayfs" | "squashfs" | "jffs2" | "ubifs" => StorageMediaKind::SystemOverlay,
        "" => StorageMediaKind::Unknown,
        _ => StorageMediaKind::ExternalDisk,
    }
}

fn unescape_mount_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\'
            && index + 3 < bytes.len()
            && bytes[index + 1..index + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let value = (bytes[index + 1] - b'0') * 64
                + (bytes[index + 2] - b'0') * 8
                + (bytes[index + 3] - b'0');
            out.push(value);
            index += 4;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(unix)]
pub(crate) fn shares_device_with_system(layout: &Layout, prefix: &Path, target: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let Some(target_dev) = deepest_existing_ancestor(target)
        .and_then(|ancestor| fs::metadata(ancestor).ok())
        .map(|meta| meta.dev())
    else {
        return true;
    };
    device_matches_system(layout, prefix, target_dev)
}

#[cfg(unix)]
pub(crate) fn fd_shares_device_with_system(
    layout: &Layout,
    prefix: &Path,
    file: &fs::File,
) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    let Ok(meta) = file.metadata() else {
        return true;
    };
    device_matches_system(layout, prefix, meta.dev())
}

#[cfg(unix)]
fn device_matches_system(layout: &Layout, prefix: &Path, target_dev: u64) -> bool {
    use std::os::unix::fs::MetadataExt as _;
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
pub(crate) fn shares_device_with_system(_layout: &Layout, _prefix: &Path, _target: &Path) -> bool {
    false
}

#[cfg(not(unix))]
pub(crate) fn fd_shares_device_with_system(
    _layout: &Layout,
    _prefix: &Path,
    _file: &fs::File,
) -> bool {
    false
}

pub(crate) fn deepest_existing_ancestor(mut path: &Path) -> Option<&Path> {
    loop {
        if path.exists() {
            return Some(path);
        }
        path = path.parent()?;
    }
}

pub(crate) fn available_space_near(target: &Path) -> Option<u64> {
    let ancestor = deepest_existing_ancestor(target)?;
    fs2::available_space(ancestor).ok()
}

pub(crate) fn is_system_flash_path(layout: &Layout, prefix: &Path, target: &Path) -> bool {
    target.starts_with(&layout.home)
        || target.starts_with(prefix.join("etc"))
        || target.starts_with(prefix.join("overlay"))
        || target.starts_with(prefix.join("rom"))
}

pub(crate) fn is_real_root_openwrt(layout: &Layout) -> bool {
    layout.openwrt && layout.home == Path::new("/etc/sempre")
}

pub(crate) fn should_read_system_mounts(layout: &Layout) -> bool {
    is_real_root_openwrt(layout)
        || (!layout.openwrt
            && cfg!(target_os = "linux")
            && layout.mode == Mode::System
            && layout.home == Path::new("/var/lib/sempre"))
}

pub(crate) fn open_directory_handle(path: &Path) -> Result<Option<fs::File>, MountGuardError> {
    #[cfg(unix)]
    {
        fs::File::open(path).map(Some).map_err(|source| {
            if source.kind() == io::ErrorKind::NotFound {
                MountGuardError::DirectoryMissing(path.to_path_buf())
            } else {
                MountGuardError::Io {
                    path: path.to_path_buf(),
                    source,
                }
            }
        })
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .map(Some)
            .map_err(|source| {
                if source.kind() == io::ErrorKind::NotFound {
                    MountGuardError::DirectoryMissing(path.to_path_buf())
                } else {
                    MountGuardError::Io {
                        path: path.to_path_buf(),
                        source,
                    }
                }
            })
    }
    #[cfg(not(any(unix, windows)))]
    {
        if path.is_dir() {
            Ok(None)
        } else {
            Err(MountGuardError::DirectoryMissing(path.to_path_buf()))
        }
    }
}

pub(crate) fn desktop_external_mount_root(layout: &Layout, target: &Path) -> Option<PathBuf> {
    let components: Vec<_> = target.components().collect();
    if let [Component::Prefix(target_prefix), Component::RootDir, ..] = components.as_slice() {
        let home_prefix = layout.home.components().find_map(|c| match c {
            Component::Prefix(p) => Some(p.as_os_str().to_string_lossy().to_ascii_lowercase()),
            _ => None,
        });
        let candidate_prefix = target_prefix
            .as_os_str()
            .to_string_lossy()
            .to_ascii_lowercase();
        if home_prefix.as_deref() != Some(candidate_prefix.as_str()) {
            let mut root = PathBuf::from(target_prefix.as_os_str());
            root.push(std::path::MAIN_SEPARATOR_STR);
            return Some(root);
        }
    }
    for base in ["/Volumes", "/mnt"] {
        let base_path = Path::new(base);
        if let Ok(rest) = target.strip_prefix(base_path)
            && let Some(Component::Normal(volume)) = rest.components().next()
        {
            return Some(base_path.join(volume));
        }
    }
    for media_base in ["/media", "/run/media"] {
        let base_path = Path::new(media_base);
        if let Ok(rest) = target.strip_prefix(base_path) {
            let mut comps = rest.components();
            if let (Some(Component::Normal(user)), Some(Component::Normal(volume))) =
                (comps.next(), comps.next())
            {
                return Some(base_path.join(user).join(volume));
            }
        }
    }
    None
}

fn unmounted_external(
    data_dir: PathBuf,
    filesystem: Option<String>,
    mount_point: Option<PathBuf>,
) -> StorageInspection {
    StorageInspection {
        data_dir,
        media_kind: StorageMediaKind::ExternalDisk,
        filesystem,
        mount_point,
        available_bytes: None,
        health: StorageHealth::Unmounted,
        store_id: None,
    }
}

pub(crate) fn inspect_desktop_storage_target(
    layout: &Layout,
    config: &StorageConfig,
    mounts: Option<&[MountEntry]>,
    store_id: Option<String>,
    health_for: impl Fn(&Path, Option<&str>, Option<&str>) -> StorageHealth,
) -> StorageInspection {
    let target = config.data_path();
    if !config.uses_custom_data_dir(layout) {
        let covering = mounts.and_then(|items| covering_mount(&layout.home, items));
        let media_kind = covering.map_or(StorageMediaKind::LocalDisk, |entry| {
            if matches!(entry.fstype.as_str(), "tmpfs" | "ramfs") {
                StorageMediaKind::Tmpfs
            } else {
                StorageMediaKind::LocalDisk
            }
        });
        return StorageInspection {
            data_dir: target,
            media_kind,
            filesystem: covering.map(|entry| entry.fstype.clone()),
            mount_point: covering.map(|entry| entry.mount_point.clone()),
            available_bytes: available_space_near(&layout.home),
            health: StorageHealth::Ready,
            store_id: None,
        };
    }

    let covering = mounts.and_then(|items| covering_mount(&target, items));
    let filesystem = covering.map(|entry| entry.fstype.clone());
    let mount_point = covering.map(|entry| entry.mount_point.clone());
    let is_tmpfs = match covering {
        Some(entry) => matches!(entry.fstype.as_str(), "tmpfs" | "ramfs"),
        None => {
            cfg!(target_os = "linux")
                && (target.starts_with("/dev/shm") || target.starts_with("/run/shm"))
        }
    };
    if is_tmpfs {
        if config.bound_store_id.is_some() || desktop_external_mount_root(layout, &target).is_some()
        {
            return unmounted_external(target, filesystem, mount_point);
        }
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

    if let Some(ext_root) = desktop_external_mount_root(layout, &target) {
        let root_mounted = ext_root.is_dir()
            && covering.is_none_or(|entry| {
                entry.mount_point != Path::new("/") && entry.mount_point != Path::new("/run")
            });
        if !root_mounted {
            return unmounted_external(target, filesystem, mount_point.or(Some(ext_root)));
        }
        let health = health_for(
            &target,
            config.bound_store_id.as_deref(),
            store_id.as_deref(),
        );
        return StorageInspection {
            available_bytes: available_space_near(&target),
            data_dir: target,
            media_kind: StorageMediaKind::ExternalDisk,
            filesystem,
            mount_point: mount_point.or(Some(ext_root)),
            health,
            store_id,
        };
    }

    if deepest_existing_ancestor(&target).is_none() {
        return unmounted_external(target, filesystem, mount_point);
    }

    let health = health_for(
        &target,
        config.bound_store_id.as_deref(),
        store_id.as_deref(),
    );
    StorageInspection {
        available_bytes: available_space_near(&target),
        data_dir: target,
        media_kind: StorageMediaKind::LocalDisk,
        filesystem,
        mount_point,
        health,
        store_id,
    }
}

pub(crate) fn host_prefix(layout: &Layout) -> PathBuf {
    if layout.openwrt
        && let Some(etc) = layout.home.parent()
        && etc.file_name().and_then(|n| n.to_str()) == Some("etc")
        && let Some(prefix) = etc.parent()
    {
        return prefix.to_path_buf();
    }
    PathBuf::from("/")
}

pub(crate) fn is_tmp_automount_subpath(prefix: &Path, target: &Path) -> bool {
    target.starts_with(prefix.join("tmp/mnt"))
        || target.starts_with(prefix.join("tmp/mountd"))
        || target.starts_with(prefix.join("var/mnt"))
        || target.starts_with(prefix.join("var/run/mountd"))
}

pub(crate) fn is_protected_target(
    layout: &Layout,
    target: &Path,
    mount_point: Option<&Path>,
) -> bool {
    if is_reserved_system_directory(target)
        || target == layout.home
        || target == volatile_root(layout)
    {
        return true;
    }
    if mount_point.is_some_and(|mp| mp == target) {
        return true;
    }
    if !layout.openwrt
        && desktop_external_mount_root(layout, target)
            .as_deref()
            .is_some_and(|mp| mp == target)
    {
        return true;
    }
    let prefix = host_prefix(layout);
    [
        prefix.as_path(),
        &prefix.join("tmp"),
        &prefix.join("tmp/mnt"),
        &prefix.join("tmp/mountd"),
        &prefix.join("var"),
        &prefix.join("etc"),
        &prefix.join("overlay"),
        &prefix.join("rom"),
        &prefix.join("mnt"),
        &prefix.join("media"),
    ]
    .contains(&target)
}

pub(crate) fn ensure_directory_adoptable(
    target: &Path,
    allow_sempre_tmpfs_subdirs: bool,
) -> Result<(), MountGuardError> {
    let meta = match fs::symlink_metadata(target) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(MountGuardError::Io {
                path: target.to_path_buf(),
                source,
            });
        }
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(MountGuardError::DirectoryNotEmpty(target.to_path_buf()));
    }
    let entries = fs::read_dir(target).map_err(|source| MountGuardError::Io {
        path: target.to_path_buf(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| MountGuardError::Io {
            path: target.to_path_buf(),
            source,
        })?;
        let name = entry.file_name();
        let allowed = allow_sempre_tmpfs_subdirs
            && matches!(name.to_str(), Some("traffic" | "sing-box" | STORE_ID_FILE));
        if !allowed {
            return Err(MountGuardError::DirectoryNotEmpty(target.to_path_buf()));
        }
    }
    Ok(())
}
