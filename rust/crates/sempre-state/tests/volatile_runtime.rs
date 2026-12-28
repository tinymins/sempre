use std::fs;

use sempre_state::{DesiredState, Layout, RuntimeState, Store};

#[test]
fn openwrt_runtime_updates_leave_persistent_state_untouched_and_consistent_across_stores() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let layout = Layout::openwrt_at(temporary.path());
    let daemon = Store::new(layout.clone());
    let cli = Store::new(layout.clone());
    daemon.initialize().expect("initialize state");
    let initial_cli = cli.read().expect("initial CLI read");
    assert_eq!(initial_cli.runtime.state, RuntimeState::Idle);

    let state_before = fs::read(&layout.state).expect("persistent bytes before");
    #[cfg(unix)]
    let inode_before = std::os::unix::fs::MetadataExt::ino(
        &fs::metadata(&layout.state).expect("persistent metadata"),
    );

    daemon
        .update(|document| {
            document.runtime.state = RuntimeState::Running;
            document.runtime.pid = Some(4242);
            document.runtime.restart_count = 3;
            Ok(())
        })
        .expect("update volatile runtime");

    assert_eq!(
        fs::read(&layout.state).expect("persistent bytes after"),
        state_before
    );
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(
            &fs::metadata(&layout.state).expect("persistent metadata after")
        ),
        inode_before
    );

    // A second Store (simulating `sempre status`) must observe the new volatile state,
    // and an in-process update closure must also read the merged runtime fields.
    let observed = cli.read().expect("CLI read after volatile update");
    assert_eq!(observed.runtime.state, RuntimeState::Running);
    assert_eq!(observed.runtime.pid, Some(4242));
    assert_eq!(observed.runtime.restart_count, 3);

    daemon
        .update(|document| {
            assert_eq!(document.runtime.pid, Some(4242));
            document.desired_state = DesiredState::Stopped;
            document.runtime.state = RuntimeState::Stopping;
            Ok(())
        })
        .expect("persistent + volatile update");
    let after_stop = cli.read().expect("CLI read after stop");
    assert_eq!(after_stop.desired_state, DesiredState::Stopped);
    assert_eq!(after_stop.runtime.state, RuntimeState::Stopping);
    let stored: sempre_state::Document =
        serde_json::from_slice(&fs::read(&layout.state).expect("stored state"))
            .expect("decode stored state");
    assert_eq!(stored.desired_state, DesiredState::Stopped);
    assert_eq!(stored.runtime.pid, None);
}

#[test]
fn openwrt_distinguishes_committed_persistent_updates_from_critical_pid_write_failures() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let layout = Layout::openwrt_at(temporary.path());
    let store = Store::new(layout.clone());
    store.initialize().expect("initialize state");

    // Blocking runtime.json with a directory makes volatile writes fail while /etc/sempre is healthy.
    fs::create_dir_all(&layout.runtime_state).expect("block runtime.json with directory");

    // 1. Critical pure-volatile PID update MUST fail so Supervisor does not leak an untracked core.
    let pid_update = store.update(|document| {
        document.runtime.state = RuntimeState::Starting;
        document.runtime.pid = Some(9999);
        Ok(())
    });
    assert!(
        pid_update.is_err(),
        "critical PID write failure must surface"
    );

    // 2. Non-critical telemetry failure (restart_count / last_error) degrades gracefully.
    let telemetry = store
        .update_volatile_best_effort(|document| {
            document.runtime.restart_count = 5;
            document.last_error = Some("resolve failed".into());
            Ok(())
        })
        .expect("best-effort volatile telemetry must not fail");
    assert_eq!(telemetry.runtime.restart_count, 5);

    // 3. Persistent update MUST return Ok once state.json commits, even when runtime.json fails,
    // so callers never discard newly committed configuration files.
    let committed = store
        .update(|document| {
            document.desired_state = DesiredState::Stopped;
            document.runtime.state = RuntimeState::Stopped;
            Ok(())
        })
        .expect("committed persistent change must succeed despite volatile write failure");
    assert_eq!(committed.desired_state, DesiredState::Stopped);
    let on_disk: sempre_state::Document =
        serde_json::from_slice(&fs::read(&layout.state).expect("read state.json"))
            .expect("decode state.json");
    assert_eq!(on_disk.desired_state, DesiredState::Stopped);
}

#[test]
fn openwrt_never_resurrects_stale_pid_and_locks_do_not_touch_persistent_directories() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let layout = Layout::openwrt_at(temporary.path());
    let store = Store::new(layout.clone());
    store.initialize().expect("initialize state");

    // Inject a stale PID directly into persistent state.json and leave /tmp runtime.json absent.
    let mut polluted: sempre_state::Document =
        serde_json::from_slice(&fs::read(&layout.state).expect("read state"))
            .expect("decode state");
    polluted.runtime.state = RuntimeState::Running;
    polluted.runtime.pid = Some(77777);
    fs::write(
        &layout.state,
        serde_json::to_vec_pretty(&polluted).expect("encode polluted"),
    )
    .expect("write polluted");
    let _ = fs::remove_file(&layout.runtime_state);

    let fresh = Store::new(layout.clone())
        .read()
        .expect("read after reboot");
    assert_eq!(fresh.runtime.state, RuntimeState::Idle);
    assert_eq!(fresh.runtime.pid, None);

    // Remove an unused persistent directory (e.g. tools); acquiring operation/config locks
    // must NOT recreate or chmod persistent directories under /etc/sempre.
    fs::remove_dir_all(&layout.tools).expect("remove persistent tools dir");
    let _op = store.acquire_operation().expect("operation lock");
    let _cfg = store.acquire_config().expect("config lock");
    assert!(
        !layout.tools.exists(),
        "lock acquisition must not ensure persistent directories"
    );
}
