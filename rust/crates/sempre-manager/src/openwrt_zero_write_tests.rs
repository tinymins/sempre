use std::{
    fs,
    future::Future,
    path::Path,
    pin::Pin,
    sync::Arc,
    time::{Duration, SystemTime},
};

use sempre_converter::Source;
use sempre_core::Adapter;
use sempre_state::{Deployment, Layout, Store};
use serde_json::{Map, json};
use tokio::sync::watch;

use crate::{Manager, ManagerError, ValidationRunner, VersionRunner, packaged_core_path};

#[derive(Default)]
struct FakeRunner;

impl VersionRunner for FakeRunner {
    fn version<'a>(
        &'a self,
        _: &'a dyn Adapter,
        _: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<String, ManagerError>> + Send + 'a>> {
        Box::pin(async { Ok("1.13.2".into()) })
    }
}

impl ValidationRunner for FakeRunner {
    fn validate<'a>(
        &'a self,
        _: &'a dyn Adapter,
        _: &'a Path,
        config: &'a Path,
        _: &'a Path,
    ) -> Pin<Box<dyn Future<Output = Result<(), ManagerError>> + Send + 'a>> {
        Box::pin(async move {
            assert!(config.is_file());
            Ok(())
        })
    }
}

fn raw_source() -> Source {
    Source {
        id: "source-1".into(),
        kind: "raw".into(),
        enabled: true,
        url: String::new(),
        remark: "fixture".into(),
        prefix: String::new(),
        content: "trojan://secret@example.com:443#edge".into(),
        user_agent: String::new(),
        extra: Map::new(),
    }
}

fn stamp_mtime(path: &Path, sentinel: SystemTime) {
    fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open persistent file")
        .set_modified(sentinel)
        .expect("set mtime");
}

#[cfg(unix)]
#[tokio::test]
async fn openwrt_failure_retry_loop_writes_volatile_runtime_without_touching_persistent_state() {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    let root = tempfile::tempdir().expect("temporary directory");
    let layout = Layout::openwrt_at(root.path());
    let manager =
        Arc::new(Manager::with_runner(Store::new(layout.clone()), FakeRunner).expect("manager"));
    let binary = packaged_core_path(&layout);
    fs::create_dir_all(binary.parent().expect("binary parent")).expect("binary directory");
    fs::write(&binary, "#!/bin/sh\nexit 9\n").expect("failing core");
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).expect("executable");
    manager.adopt_firmware_core().await.expect("adopt core");

    let hash = "d".repeat(64);
    let config = layout.config("sing-box", &hash);
    fs::create_dir_all(config.parent().expect("config parent")).expect("config directory");
    fs::write(&config, b"{}").expect("config");
    manager
        .store
        .update(|document| {
            document.configs.insert("sing-box".into(), hash.clone());
            document.active = Some(Deployment {
                core: "sing-box".into(),
                repository: None,
                reference: "stable".into(),
                version: "1.13.2".into(),
                config_hash: hash.clone(),
            });
            document.pending = false;
            Ok(())
        })
        .expect("seed active deployment");

    let sentinel = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    stamp_mtime(&layout.state, sentinel);
    let initial_ino = fs::metadata(&layout.state).expect("state metadata").ino();

    let (shutdown, receiver) = watch::channel(false);
    let running = Arc::clone(&manager);
    let task = tokio::spawn(async move {
        running
            .run_supervisor_with_grace(receiver, Duration::from_millis(50))
            .await
    });

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !manager
        .state()
        .is_ok_and(|doc| doc.runtime.last_failure.is_some())
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for failure telemetry"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert!(layout.runtime_state.is_file());
    let after_meta = fs::metadata(&layout.state).expect("state metadata after retry");
    assert_eq!(after_meta.ino(), initial_ino);
    assert_eq!(after_meta.modified().expect("mtime"), sentinel);
    shutdown.send(true).expect("shutdown");
    task.await.expect("task").expect("supervisor");
}

#[cfg(unix)]
#[tokio::test]
async fn openwrt_readonly_reopen_and_firmware_adopt_skip_redundant_writes() {
    use std::os::unix::fs::MetadataExt as _;

    let root = tempfile::tempdir().expect("temporary directory");
    let layout = Layout::openwrt_at(root.path());
    let manager = Manager::with_runner(Store::new(layout.clone()), FakeRunner).expect("manager");
    assert!(!manager.dns_settings().enabled);
    let packaged = packaged_core_path(&layout);
    fs::write(&packaged, b"#!/bin/sh\nexit 0\n").expect("packaged core");
    manager.adopt_firmware_core().await.expect("adopt core");

    let sentinel = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    stamp_mtime(&layout.dns_settings, sentinel);
    stamp_mtime(&layout.state, sentinel);
    let link = layout.core_binary("sing-box", None, "1.13.2");
    let link_ino = fs::symlink_metadata(&link).expect("symlink meta").ino();

    let reopened = Manager::with_runner(Store::new(layout.clone()), FakeRunner).expect("reopen");
    reopened.adopt_firmware_core().await.expect("re-adopt core");

    assert_eq!(
        fs::metadata(&layout.dns_settings)
            .expect("dns meta")
            .modified()
            .expect("dns mtime"),
        sentinel
    );
    assert_eq!(
        fs::metadata(&layout.state)
            .expect("state meta")
            .modified()
            .expect("state mtime"),
        sentinel
    );
    assert_eq!(
        fs::symlink_metadata(&link)
            .expect("symlink meta after")
            .ino(),
        link_ino
    );
}

#[tokio::test]
async fn openwrt_unchanged_refresh_skips_persistent_writes_and_gc_retains_rollback_rules() {
    let root = tempfile::tempdir().expect("temporary directory");
    let layout = Layout::openwrt_at(root.path());
    let manager = Manager::with_runner(Store::new(layout.clone()), FakeRunner).expect("manager");
    let packaged = packaged_core_path(&layout);
    fs::write(&packaged, b"#!/bin/sh\nexit 0\n").expect("packaged core");
    manager.adopt_firmware_core().await.expect("adopt core");

    let mut profile_id = String::new();
    manager
        .subscriptions
        .update(|catalog| {
            let profile = &mut catalog.profiles[0];
            profile_id.clone_from(&profile.id);
            profile
                .extra
                .insert("use_system_rules".into(), json!(false));
            profile.editor.rule_list = "{}".into();
            profile.sources.push(raw_source());
            Ok(())
        })
        .expect("seed subscription");

    let (_, render) = manager
        .activate_subscription_profile(&profile_id)
        .await
        .expect("initial activate");

    let rollback_rule_stem = "1".repeat(64);
    let rollback_rule_path = layout
        .subscription_cache
        .join(format!("{rollback_rule_stem}.rules"));
    fs::create_dir_all(&layout.subscription_cache).expect("cache dir");
    fs::write(&rollback_rule_path, b"SRS").expect("rollback rules");

    let rollback_cfg_hash = "2".repeat(64);
    let rollback_cfg_path = layout.config("sing-box", &rollback_cfg_hash);
    fs::write(
        &rollback_cfg_path,
        serde_json::to_vec(&json!({
            "route": {
                "rule_set": [{
                    "type": "local",
                    "tag": "rb",
                    "format": "binary",
                    "path": rollback_rule_path,
                }]
            }
        }))
        .expect("rollback json"),
    )
    .expect("write rollback config");

    manager
        .store
        .update(|document| {
            let mut rollback = document.active.clone().expect("active");
            rollback.config_hash.clone_from(&rollback_cfg_hash);
            document.last_good = Some(rollback);
            document.pending = false;
            Ok(())
        })
        .expect("seed rollback deployment");

    let orphan_blob = layout.subscription_blobs.join("3".repeat(64));
    fs::create_dir_all(&layout.subscription_blobs).expect("blobs dir");
    fs::write(&orphan_blob, b"orphan-blob").expect("write orphan blob");
    let orphan_cache = layout
        .subscription_cache
        .join(format!("{}.rules", "4".repeat(64)));
    fs::write(&orphan_cache, b"orphan-cache").expect("write orphan cache");

    let policy_path = layout.dns_frontend_policy(&render.artifact_hash);
    let sentinel = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for path in [&layout.state, &layout.subscription_catalog, &policy_path] {
        stamp_mtime(path, sentinel);
    }

    manager
        .refresh_subscription_profile(&profile_id)
        .await
        .expect("unchanged refresh");

    for path in [&layout.state, &layout.subscription_catalog, &policy_path] {
        assert_eq!(
            fs::metadata(path)
                .expect("persistent meta")
                .modified()
                .expect("persistent mtime"),
            sentinel,
            "unexpected rewrite of {}",
            path.display()
        );
    }
    assert!(!orphan_blob.exists());
    assert!(!orphan_cache.exists());
    assert!(rollback_rule_path.is_file());
}
