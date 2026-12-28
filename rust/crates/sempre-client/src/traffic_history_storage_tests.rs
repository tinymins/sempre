use chrono::Utc;

use crate::traffic_history::{TrafficDelta, TrafficDimension, TrafficStore, capped};
use crate::traffic_rotation::TrafficSettings;

const MINUTE: i64 = 60_000;

fn delta(label: String) -> TrafficDelta {
    TrafficDelta {
        dimension: TrafficDimension::Host,
        label,
        download: 1,
        upload: 1,
    }
}

fn fill(store: &TrafficStore, minutes: i64) {
    let now = Utc::now().timestamp_millis();
    for minute in 0..minutes {
        let deltas = (0..20)
            .map(|n| delta(format!("host-{minute}-{n}.example")))
            .collect();
        store.record(now - minute * MINUTE, deltas).expect("record");
    }
}

#[test]
fn maintenance_does_not_rewrite_the_file_for_every_sample() {
    let root = tempfile::tempdir().expect("root");
    let path = root.path().join("history");
    let store = TrafficStore::open(path.clone()).expect("open");
    let cursor = path.join("cursor");
    let baseline = std::fs::read(&cursor).ok();
    fill(&store, 2);
    store
        .maintain(Utc::now().timestamp_millis())
        .expect("maintain");
    assert_eq!(std::fs::read(&cursor).ok(), baseline);
    store.flush().expect("flush");
    assert_ne!(std::fs::read(&cursor).ok(), baseline);
}

#[test]
fn storage_ceiling_bounds_the_file_and_keeps_recent_records() {
    let root = tempfile::tempdir().expect("root");
    let path = root.path().join("history");
    let limit = 64 << 10;
    let store = TrafficStore::open_with_ceiling(path.clone(), Some(limit)).expect("open");
    fill(&store, 300);
    store.flush().expect("flush");
    let bytes: u64 = std::fs::read_dir(&path)
        .unwrap()
        .map(|file| file.unwrap().metadata().unwrap().len())
        .sum();
    assert!(bytes <= limit, "{bytes} bytes");
    assert!(bytes >= 32 << 10, "{bytes} bytes");
    drop(store);
    let reopened = TrafficStore::open_with_ceiling(path, Some(limit)).unwrap();
    let history = reopened
        .history(0, TrafficDimension::Host, Utc::now().timestamp_millis())
        .unwrap();
    let data = serde_json::to_value(history).unwrap();
    let totals = data["totals"].as_array().unwrap();
    for n in 0..20 {
        let row = totals
            .iter()
            .find(|row| row["label"] == format!("host-0-{n}.example"))
            .expect("latest record");
        assert_eq!(row["download"], 1);
        assert_eq!(row["upload"], 1);
    }
}

#[test]
fn reported_limit_never_exceeds_the_storage_ceiling() {
    let ceiling = 4 << 20;
    let limited = |max_bytes| TrafficSettings {
        max_bytes,
        ..TrafficSettings::default()
    };
    assert_eq!(
        capped(limited(Some(32 << 20)), Some(ceiling)).max_bytes,
        Some(ceiling)
    );
    assert_eq!(
        capped(limited(None), Some(ceiling)).max_bytes,
        Some(ceiling)
    );
    assert_eq!(
        capped(limited(Some(1 << 20)), Some(ceiling)).max_bytes,
        Some(1 << 20)
    );
    assert_eq!(capped(limited(None), None).max_bytes, None);
}

#[test]
fn single_cursor_watermark_crash_replay_is_idempotent_across_retire_and_write() {
    use crate::traffic_history::{Row, segments::Segments};
    use std::io::Write as _;

    let root = tempfile::tempdir().expect("root");
    let ram_dir = root.path().join("ram");
    let disk_dir = root.path().join("disk");
    let mut ram = Segments::open(&ram_dir).expect("open ram");
    let sid = ram.ensure_session_id().expect("session id");
    let mut disk = Segments::open(&disk_dir).expect("open disk");

    let t0 = 1_700_000_040_000_i64;
    let batch_a = vec![
        Row(t0, TrafficDimension::Host, "alpha.example".into(), 100, 50),
        Row(
            t0 + MINUTE,
            TrafficDimension::Host,
            "beta.example".into(),
            200,
            75,
        ),
    ];
    ram.persist(&batch_a, i64::MIN, None, 64)
        .expect("persist batch a");

    let (unsynced_a, wm_a) = ram
        .read_unsynced_since(disk.source_watermark())
        .expect("read unsynced a");
    assert_eq!(unsynced_a.len(), 2);
    disk.persist_with_watermark(&unsynced_a, i64::MIN, None, 64, wm_a.clone())
        .expect("sync batch a");
    disk.sync_publication().expect("sync disk a");
    assert_eq!(disk.source_watermark(), wm_a.as_ref());
    assert_eq!(disk.source_watermark().expect("wm").session_id, sid);

    // Append batch B to RAM, then simulate a power cut on Disk after data hit `.jsonl`
    // before `cursor` was replaced (uncommitted trailing bytes on segment 1).
    let batch_b = vec![Row(
        t0 + 2 * MINUTE,
        TrafficDimension::Host,
        "gamma.example".into(),
        300,
        125,
    )];
    ram.persist(&batch_b, i64::MIN, None, 64)
        .expect("persist batch b");
    drop(disk);
    let seg1 = disk_dir.join(format!("{:016x}.jsonl", 1_u64));
    std::fs::OpenOptions::new()
        .append(true)
        .open(&seg1)
        .expect("open seg1")
        .write_all(b"[1700000160000,\"host\",\"gamma.example\",300,125]\npartial-crash")
        .expect("append uncommitted crash tail");

    // Reopening Disk truncates the uncommitted tail back to `cursor` (preserving `wm_a`),
    // and replaying `read_unsynced_since` commits batch B once with zero duplication.
    let mut recovered_disk = Segments::open(&disk_dir).expect("recover disk");
    assert_eq!(recovered_disk.source_watermark(), wm_a.as_ref());
    let (replay_b, wm_b) = ram
        .read_unsynced_since(recovered_disk.source_watermark())
        .expect("read replay b");
    assert_eq!(replay_b.len(), 1);
    recovered_disk
        .persist_with_watermark(&replay_b, i64::MIN, None, 64, wm_b.clone())
        .expect("commit replay b");

    let mut total_down = 0;
    recovered_disk
        .visit(i64::MIN, i64::MAX, |row| total_down += row.3)
        .expect("visit recovered");
    assert_eq!(total_down, 600);
    assert!(
        ram.read_unsynced_since(recovered_disk.source_watermark())
            .expect("no remaining")
            .0
            .is_empty()
    );
}

#[test]
fn ram_session_and_high_water_prevent_segment_id_reuse_after_full_eviction_and_clear() {
    use crate::traffic_history::{Row, segments::Segments};

    let root = tempfile::tempdir().expect("root");
    let ram_dir = root.path().join("ram");
    let disk_dir = root.path().join("disk");
    let mut ram = Segments::open(&ram_dir).expect("open ram");
    let first_session = ram.ensure_session_id().expect("session");
    let mut disk = Segments::open(&disk_dir).expect("open disk");

    let t0 = 1_700_000_040_000_i64;
    ram.persist(
        &[Row(
            t0,
            TrafficDimension::Host,
            "one.example".into(),
            10,
            20,
        )],
        i64::MIN,
        None,
        64,
    )
    .expect("write seg 1");
    let (rows1, wm1) = ram.read_unsynced_since(None).expect("unsynced 1");
    assert_eq!(wm1.as_ref().expect("wm1").seg_id, 1);
    disk.persist_with_watermark(&rows1, i64::MIN, None, 64, wm1.clone())
        .expect("sync 1");

    // Force complete eviction of all RAM segments (`first=0, last=0`).
    let dropped = ram
        .evict_for_ram_budget(0, 64, disk.source_watermark())
        .expect("evict synced");
    assert!(
        dropped.is_empty(),
        "evicting synced segments must lose 0 rows"
    );
    assert!(ram.empty());

    // Next write in the same session MUST allocate segment ID 2 (not reuse ID 1).
    ram.persist(
        &[Row(
            t0 + MINUTE,
            TrafficDimension::Host,
            "two.example".into(),
            40,
            80,
        )],
        i64::MIN,
        None,
        64,
    )
    .expect("write seg 2");
    let (rows2, wm2) = ram
        .read_unsynced_since(disk.source_watermark())
        .expect("unsynced 2");
    assert_eq!(rows2.len(), 1);
    assert_eq!(wm2.expect("wm2").seg_id, 2);

    // `clear()` rotates `session_id` in the single `cursor` file so post-clear data is distinct.
    ram.clear().expect("clear ram");
    assert_ne!(ram.session_id(), first_session);
    assert!(!ram.session_id().is_empty());
}

#[tokio::test]
async fn openwrt_idle_sync_does_zero_writes_and_ram_ceiling_evicts_synced_before_recording_missing_ranges()
 {
    use sempre_state::{Layout, StorageConfig, StorageConfigStore, prepare_and_bind};

    let root = tempfile::tempdir().expect("root");
    let layout = Layout::openwrt_at(root.path());
    std::fs::create_dir_all(&layout.runtime).expect("runtime dir");
    let ssd_mount = root.path().join("mnt/ssd");
    std::fs::create_dir_all(&ssd_mount).expect("mountpoint");

    let mut cfg = StorageConfig::default_for(&layout);
    cfg.data_dir = ssd_mount.join("sempre").display().to_string();
    cfg.traffic_memory_max_bytes = 1 << 20;
    prepare_and_bind(&layout, &mut cfg, false).expect("bind ssd");
    StorageConfigStore::save(&layout, &cfg).expect("save storage.json");

    let store = TrafficStore::open_openwrt(layout.clone()).expect("open openwrt traffic");
    assert!(
        !layout.traffic_settings.exists(),
        "must not write traffic-settings.json on open"
    );

    fill(&store, 10);
    assert!(store.sync_ram_to_disk().await.expect("first sync"));

    let cursor_path = cfg.traffic_dir().join("cursor");
    let sentinel =
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&cursor_path)
        .expect("open cursor")
        .set_modified(sentinel)
        .expect("stamp cursor");

    // Idle sync with no new samples must perform ZERO disk writes.
    assert!(!store.sync_ram_to_disk().await.expect("idle sync"));
    assert_eq!(
        std::fs::metadata(&cursor_path)
            .expect("cursor meta")
            .modified()
            .expect("cursor mtime"),
        sentinel
    );

    // Push > 1 MiB of unsynced rows into RAM without syncing to disk:
    // synced segments evict first, then unsynced overflow records `missing_ranges` without touching disk.
    let base = Utc::now().timestamp_millis();
    for minute in 0..320 {
        let deltas = (0..60)
            .map(|n| {
                delta(format!(
                    "overflow-host-{minute:04}-{n:03}.long-domain.example"
                ))
            })
            .collect();
        store
            .record(base - minute * MINUTE, deltas)
            .expect("record overflow");
        if minute % 40 == 39 {
            store.maintain_ram_now(base).expect("maintain ram");
        }
    }
    store.maintain_ram_now(base).expect("final maintain ram");

    assert_eq!(
        std::fs::metadata(&cursor_path)
            .expect("cursor meta after ram overflow")
            .modified()
            .expect("cursor mtime after ram overflow"),
        sentinel,
        "RAM pressure must never trigger an early disk flush"
    );
    let info = store.persistence_info().expect("persistence info");
    assert!(!info.missing_ranges.is_empty());
    assert_eq!(info.missing_ranges[0].reason, "memory_ceiling_unsynced");
}

#[tokio::test]
async fn three_task_stalled_disk_never_blocks_realtime_record_or_ram_maintain_and_shutdown_flushes()
{
    use sempre_state::{Layout, StorageConfig, StorageConfigStore, prepare_and_bind};
    use std::time::Duration;

    let root = tempfile::tempdir().expect("root");
    let layout = Layout::openwrt_at(root.path());
    std::fs::create_dir_all(&layout.runtime).expect("runtime dir");
    let ssd_mount = root.path().join("mnt/ssd");
    std::fs::create_dir_all(&ssd_mount).expect("mountpoint");

    let mut cfg = StorageConfig::default_for(&layout);
    cfg.data_dir = ssd_mount.join("sempre").display().to_string();
    cfg.save_stats_on_shutdown = true;
    prepare_and_bind(&layout, &mut cfg, false).expect("bind ssd");
    StorageConfigStore::save(&layout, &cfg).expect("save storage.json");

    let store = TrafficStore::open_openwrt(layout.clone()).expect("open openwrt store");
    let now = Utc::now().timestamp_millis();

    // Hold `disk_lock` to simulate a stalled external USB/SSD `fsync`.
    let stalled_disk = store.lock_disk_for_test().await;
    tokio::time::timeout(Duration::from_millis(200), async {
        let s1 = std::sync::Arc::clone(&store);
        s1.blocking(move |s| {
            s.record(now, vec![delta("realtime.example".into())])?;
            s.maintain_ram_now(now)
        })
        .await
        .expect("record & maintain while disk stalled");
    })
    .await
    .expect("realtime collector and RAM maintenance must not block on disk_lock");

    // Merged query falls back within bounded timeout while disk is stalled.
    let live_view = tokio::time::timeout(
        Duration::from_secs(2),
        store.history_merged(0, None, TrafficDimension::Host, true),
    )
    .await
    .expect("query must not hang on stalled disk")
    .expect("live history");
    assert_eq!(live_view.totals.len(), 1);

    drop(stalled_disk);
    assert!(store.sync_ram_to_disk().await.expect("shutdown flush"));
    drop(store);

    // Simulate router reboot (wipe `/tmp/sempre`) and verify persisted totals survive on SSD.
    std::fs::remove_dir_all(root.path().join("tmp/sempre")).expect("wipe tmpfs");
    std::fs::create_dir_all(&layout.runtime).expect("recreate tmpfs run");
    let after_reboot = TrafficStore::open_openwrt(layout).expect("reopen after reboot");
    let persisted = after_reboot
        .history_merged(0, None, TrafficDimension::Host, true)
        .await
        .expect("persisted history");
    assert_eq!(persisted.totals.len(), 1);
    assert_eq!(persisted.totals[0].label, "realtime.example");
}

#[tokio::test]
async fn tmpfs_mode_keeps_single_ram_store_and_offline_external_clear_fails_honestly() {
    use crate::traffic_history::TrafficError;
    use sempre_state::{Layout, StorageConfig, StorageConfigStore, prepare_and_bind};

    let root = tempfile::tempdir().expect("root");
    let layout = Layout::openwrt_at(root.path());
    std::fs::create_dir_all(&layout.runtime).expect("runtime dir");

    // 1. Default `/tmp/sempre/data` (`Tmpfs`) must keep only the single RAM store
    //    and never create a duplicate `/tmp/sempre/data/traffic` copy.
    let default_cfg = StorageConfig::default_for(&layout);
    let tmp_store = TrafficStore::open_openwrt(layout.clone()).expect("open tmpfs store");
    fill(&tmp_store, 5);
    assert!(tmp_store.disk_save_interval().is_none());
    assert!(!tmp_store.save_stats_on_shutdown());
    assert!(
        !tmp_store
            .sync_ram_to_disk()
            .await
            .expect("tmpfs sync no-op")
    );
    assert!(
        !default_cfg.traffic_dir().join("cursor").exists(),
        "tmpfs mode must not maintain a duplicate traffic segment directory"
    );
    drop(tmp_store);

    // 2. External disk mode: when external storage goes offline, `clear_all` must return
    //    `MountGuard` error instead of silently succeeding and resurrecting history later.
    let ssd_mount = root.path().join("mnt/ssd");
    std::fs::create_dir_all(&ssd_mount).expect("mountpoint");
    let mut ext_cfg = StorageConfig::default_for(&layout);
    ext_cfg.data_dir = ssd_mount.join("sempre").display().to_string();
    prepare_and_bind(&layout, &mut ext_cfg, false).expect("bind ssd");
    StorageConfigStore::save(&layout, &ext_cfg).expect("save storage.json");

    let ext_store = TrafficStore::open_openwrt(layout).expect("open external store");
    fill(&ext_store, 3);
    assert!(ext_store.sync_ram_to_disk().await.expect("sync to ssd"));
    assert!(ext_cfg.traffic_dir().join("cursor").is_file());

    let parked_mount = root.path().join("mnt/ssd.unmounted");
    std::fs::rename(&ssd_mount, &parked_mount).expect("simulate unmount");
    let offline_clear = ext_store
        .clear_all()
        .await
        .expect_err("offline external disk clear must fail honestly");
    assert!(matches!(offline_clear, TrafficError::MountGuard(_)));
    assert!(
        !ssd_mount.exists(),
        "offline clear must never mkdir on unmounted path"
    );

    std::fs::rename(&parked_mount, &ssd_mount).expect("remount ssd");
    ext_store.clear_all().await.expect("online clear succeeds");
    let after_clear = ext_store
        .history_merged(0, None, TrafficDimension::Host, true)
        .await
        .expect("history after clear");
    assert!(after_clear.totals.is_empty());
}
