use std::{fmt::Write as _, fs};

use sempre_state::{
    DEFAULT_STATS_SAVE_INTERVAL_SECONDS, Layout, MountGuardError, STORE_ID_FILE, StorageConfig,
    StorageConfigStore, StorageHealth, StorageMediaKind, inspect_storage_target_with_mounts,
    parse_mountinfo, prepare_and_bind_with_mounts, verify_ready_for_background_with_mounts,
};

fn sample_mountinfo(prefix: &std::path::Path, ssd_mounted: bool) -> String {
    let root = prefix.display();
    let mut text = format!(
        "21 1 0:20 / {root} rw,noatime - overlay overlay rw,lowerdir=/rom,upperdir={root}/overlay/upper\n\
         22 21 0:21 / {root}/tmp rw,nosuid,nodev,noatime - tmpfs tmpfs rw\n\
         23 21 31:2 / {root}/rom ro,relatime - squashfs /dev/mtdblock2 ro\n"
    );
    if ssd_mounted {
        let _ = writeln!(
            text,
            "44 21 8:1 / {root}/mnt/usb\\040ssd rw,noatime - ext4 /dev/sda1 rw\n\
             45 22 259:1 / {root}/tmp/mnt/nvme rw,noatime - ext4 /dev/nvme0n1p1 rw"
        );
    }
    text
}

#[test]
fn default_openwrt_storage_uses_tmpfs_data_dir_without_writing_config_on_read() {
    let temp = tempfile::tempdir().expect("tempdir");
    let layout = Layout::openwrt_at(temp.path());
    let config = StorageConfigStore::read(&layout).expect("default config");
    assert_eq!(
        config.data_dir,
        temp.path().join("tmp/sempre/data").display().to_string()
    );
    assert_eq!(
        config.stats_save_interval_seconds,
        DEFAULT_STATS_SAVE_INTERVAL_SECONDS
    );
    assert!(config.save_stats_on_shutdown);
    assert!(!layout.storage_config.exists());

    let mounts = parse_mountinfo(&sample_mountinfo(temp.path(), true));
    let tmp_inspection = inspect_storage_target_with_mounts(&layout, &config, Some(&mounts));
    assert_eq!(tmp_inspection.media_kind, StorageMediaKind::Tmpfs);
    assert_eq!(tmp_inspection.health, StorageHealth::Ready);

    let mut overlay_cfg = config.clone();
    overlay_cfg.data_dir = temp
        .path()
        .join("etc/sempre/local-stats")
        .display()
        .to_string();
    let overlay_inspection =
        inspect_storage_target_with_mounts(&layout, &overlay_cfg, Some(&mounts));
    assert_eq!(
        overlay_inspection.media_kind,
        StorageMediaKind::SystemOverlay
    );

    let mut ssd_cfg = config.clone();
    ssd_cfg.data_dir = temp.path().join("mnt/usb ssd/sempre").display().to_string();
    fs::create_dir_all(temp.path().join("mnt/usb ssd")).expect("mountpoint");
    let ssd_inspection = inspect_storage_target_with_mounts(&layout, &ssd_cfg, Some(&mounts));
    assert_eq!(ssd_inspection.media_kind, StorageMediaKind::ExternalDisk);
    assert_eq!(ssd_inspection.filesystem.as_deref(), Some("ext4"));

    // An external drive mounted under `/tmp/mnt/nvme` must be classified as `ExternalDisk` (not `Tmpfs`).
    let mut tmp_mnt_cfg = config;
    tmp_mnt_cfg.data_dir = temp
        .path()
        .join("tmp/mnt/nvme/sempre/")
        .display()
        .to_string();
    fs::create_dir_all(temp.path().join("tmp/mnt/nvme")).expect("tmp/mnt/nvme mountpoint");
    let tmp_mnt_inspection =
        inspect_storage_target_with_mounts(&layout, &tmp_mnt_cfg, Some(&mounts));
    assert_eq!(
        tmp_mnt_inspection.media_kind,
        StorageMediaKind::ExternalDisk
    );
    assert_eq!(tmp_mnt_inspection.filesystem.as_deref(), Some("ext4"));
}

#[test]
fn unmounted_external_target_rejects_bind_and_background_without_creating_overlay_dirs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let layout = Layout::openwrt_at(temp.path());
    // Empty mountpoint directory exists on root overlay, while external disk is unmounted.
    let mountpoint = temp.path().join("mnt/usb ssd");
    fs::create_dir_all(&mountpoint).expect("empty mountpoint on root");

    let mut config = StorageConfig::default_for(&layout);
    let external_dir = mountpoint.join("sempre");
    config.data_dir = external_dir.display().to_string();

    let unmounted_mounts = parse_mountinfo(&sample_mountinfo(temp.path(), false));
    let inspection = inspect_storage_target_with_mounts(&layout, &config, Some(&unmounted_mounts));
    assert_eq!(inspection.health, StorageHealth::Unmounted);

    let bind_err =
        prepare_and_bind_with_mounts(&layout, &mut config, false, Some(&unmounted_mounts))
            .expect_err("unmounted bind must fail");
    assert!(matches!(bind_err, MountGuardError::Unmounted(_)));
    assert!(
        !external_dir.exists(),
        "must never mkdir inside unmounted root/overlay mountpoint"
    );

    let bg_err = verify_ready_for_background_with_mounts(&layout, &config, Some(&unmounted_mounts))
        .expect_err("background verify must fail when unmounted");
    assert!(matches!(bg_err, MountGuardError::Unmounted(_)));
    assert!(!external_dir.exists());

    // Likewise, `/tmp/mnt/nvme/sempre` falling back onto `/tmp` (`tmpfs`) when unmounted must report `Unmounted`.
    let tmp_mountpoint = temp.path().join("tmp/mnt/nvme");
    fs::create_dir_all(&tmp_mountpoint).expect("empty tmp/mnt/nvme mountpoint");
    let mut tmp_ext_cfg = StorageConfig::default_for(&layout);
    let tmp_ext_dir = tmp_mountpoint.join("sempre");
    tmp_ext_cfg.data_dir = tmp_ext_dir.display().to_string();
    assert!(matches!(
        prepare_and_bind_with_mounts(&layout, &mut tmp_ext_cfg, false, Some(&unmounted_mounts)),
        Err(MountGuardError::Unmounted(_))
    ));
    assert!(!tmp_ext_dir.exists());
}

#[test]
fn store_id_binding_pauses_on_swapped_drive_until_explicit_rebind() {
    let temp = tempfile::tempdir().expect("tempdir");
    let layout = Layout::openwrt_at(temp.path());
    let mountpoint = temp.path().join("mnt/usb ssd");
    fs::create_dir_all(&mountpoint).expect("mounted ssd");
    let mounts = parse_mountinfo(&sample_mountinfo(temp.path(), true));

    let mut config = StorageConfig::default_for(&layout);
    let external_dir = mountpoint.join("sempre");
    config.data_dir = external_dir.display().to_string();

    let bound = prepare_and_bind_with_mounts(&layout, &mut config, false, Some(&mounts))
        .expect("initial bind");
    assert_eq!(bound.health, StorageHealth::Ready);
    let original_id = config.bound_store_id.clone().expect("bound store id");
    assert!(external_dir.join(STORE_ID_FILE).is_file());

    // Simulate swapping in a different formatted disk (different `.sempre-storage-id`).
    fs::write(external_dir.join(STORE_ID_FILE), "store-other-disk-token\n")
        .expect("write foreign store id");
    let mismatch = verify_ready_for_background_with_mounts(&layout, &config, Some(&mounts))
        .expect_err("foreign disk must pause background writes");
    assert!(matches!(
        mismatch,
        MountGuardError::StoreIdMismatch { expected, found, .. }
            if expected == original_id && found == "store-other-disk-token"
    ));

    // Also simulate a blank swapped disk where `sempre/` directory does not exist at all:
    // background check must NEVER call `create_dir_all` or auto-initialize it.
    fs::remove_dir_all(&external_dir).expect("simulate blank disk");
    let blank_mismatch = verify_ready_for_background_with_mounts(&layout, &config, Some(&mounts))
        .expect_err("blank swapped disk must pause");
    assert!(matches!(
        blank_mismatch,
        MountGuardError::StoreIdMismatch { found, .. } if found == "<missing>"
    ));
    assert!(!external_dir.exists());

    // Non-rebind save still refuses to overwrite/adopt the swapped disk.
    assert!(prepare_and_bind_with_mounts(&layout, &mut config, false, Some(&mounts)).is_err());

    // Explicit `rebind = true` binds the new disk cleanly and normalizes trailing slashes on save.
    config.data_dir = format!("{}/", external_dir.display());
    let rebound = prepare_and_bind_with_mounts(&layout, &mut config, true, Some(&mounts))
        .expect("explicit rebind");
    assert_eq!(rebound.health, StorageHealth::Ready);
    assert_ne!(config.bound_store_id.as_deref(), Some(original_id.as_str()));
    StorageConfigStore::save(&layout, &config).expect("save storage config");
    let reloaded = StorageConfigStore::read(&layout).expect("reload storage config");
    assert_eq!(reloaded.data_dir, external_dir.display().to_string());
    assert_eq!(reloaded.bound_store_id, config.bound_store_id);
}
