//! Process, `procd` init, `uci`, `--check-config`, caching, and transactional rollback for `AdGuard Home`.
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, SystemTime},
};

use tokio::{process::Command, time::sleep};

use super::{
    ADGUARD_UCI,
    adguard_yaml::{AdGuardUci, parse_uci, validate_safe_config_path},
};
use crate::api::AppState;

pub(super) const INIT_SCRIPT: &str = "/etc/init.d/adguardhome";
const BIN_CANDIDATES: [&str; 2] = ["/usr/bin/AdGuardHome", "/opt/AdGuardHome/AdGuardHome"];

type VersionCache = (String, Option<SystemTime>, String);
type FileCacheEntry = (Option<SystemTime>, u64, String);

pub(super) struct AdGuardRollbackSnapshot {
    uci: AdGuardUci,
    prev_yaml: Option<String>,
    prev_uci_raw: Option<String>,
    prev_init_enabled: bool,
    was_running: bool,
}

fn version_cache() -> &'static Mutex<Option<VersionCache>> {
    static CACHE: OnceLock<Mutex<Option<VersionCache>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn text_cache() -> &'static Mutex<HashMap<String, FileCacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<String, FileCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn read_cached_text(path: &str) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta.modified().ok();
    let len = meta.len();
    if let Ok(guard) = text_cache().lock()
        && let Some((cached_mtime, cached_len, text)) = guard.get(path)
        && *cached_mtime == mtime
        && *cached_len == len
    {
        return Some(text.clone());
    }
    let content = fs::read_to_string(path).ok()?;
    if let Ok(mut guard) = text_cache().lock() {
        if guard.len() > 8 {
            guard.clear();
        }
        guard.insert(path.to_owned(), (mtime, len, content.clone()));
    }
    Some(content)
}

pub(super) async fn cached_binary_version(binary: &str) -> Option<String> {
    let mtime = fs::metadata(binary).and_then(|m| m.modified()).ok();
    if let Ok(guard) = version_cache().lock()
        && let Some((cached_bin, cached_mtime, ver)) = guard.as_ref()
        && cached_bin == binary
        && *cached_mtime == mtime
    {
        return Some(ver.clone());
    }
    let ver = command_stdout(binary, &["--version"]).await.map(|out| {
        out.lines()
            .next()
            .unwrap_or("")
            .trim_start_matches("AdGuard Home, version ")
            .trim()
            .to_owned()
    })?;
    if let Ok(mut guard) = version_cache().lock() {
        *guard = Some((binary.to_owned(), mtime, ver.clone()));
    }
    Some(ver)
}

pub(super) fn read_uci() -> AdGuardUci {
    fs::read_to_string(ADGUARD_UCI)
        .ok()
        .map_or_else(AdGuardUci::default, |text| parse_uci(&text))
}

/// Evaluates effective autostart across `OhMyWrt`, `ImmortalWrt`, and vanilla `OpenWrt`.
pub(super) async fn is_autostart_enabled(uci: &AdGuardUci) -> bool {
    if !Path::new(INIT_SCRIPT).is_file() {
        return false;
    }
    let init_enabled = run_init("enabled").await.is_ok();
    if !init_enabled {
        return false;
    }
    if let Some(uci_flag) = uci.enabled {
        return uci_flag;
    }
    // Modern OpenWrt `adguardhome.init` defaults `enabled:bool:0` when omitted; older scripts omit it.
    let requires_uci_flag = read_cached_text(INIT_SCRIPT).is_some_and(|script| {
        script.contains("'enabled:bool:0'") || script.contains("\"enabled:bool:0\"")
    });
    !requires_uci_flag
}

pub(super) fn find_binary() -> Option<String> {
    BIN_CANDIDATES
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .map(str::to_owned)
}

pub(super) async fn validate_yaml_with_binary(yaml: &str) -> Result<(), String> {
    let _: serde_yaml::Value =
        serde_yaml::from_str(yaml).map_err(|err| format!("YAML syntax error: {err}"))?;
    let Some(binary) = find_binary() else {
        return Ok(());
    };
    let temp = tempfile::Builder::new()
        .prefix("sempre-adg-check-")
        .suffix(".yaml")
        .tempfile()
        .map_err(|err| format!("create temporary YAML file: {err}"))?;
    fs::write(temp.path(), yaml.as_bytes())
        .map_err(|err| format!("write temporary YAML file: {err}"))?;
    let temp_path = temp.path().to_string_lossy().into_owned();
    let output = Command::new(&binary)
        .args(["--check-config", "--no-permcheck", "-c", &temp_path])
        .output()
        .await
        .map_err(|err| format!("run {binary} --check-config: {err}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = format!("{stderr}\n{stdout}").trim().to_owned();
        Err(if detail.is_empty() {
            "AdGuard Home rejected the configuration".into()
        } else {
            detail
        })
    }
}

/// Safely writes `yaml` to a dedicated subdirectory without recursive `chown -R`.
pub(super) async fn write_adguard_yaml(uci: &AdGuardUci, yaml: &str) -> Result<(), String> {
    validate_safe_config_path(&uci.config_file)?;
    let path = PathBuf::from(&uci.config_file);
    let Some(dir) = path.parent() else {
        return Err(format!("invalid AdGuard Home path {}", uci.config_file));
    };
    let dir_existed = dir.exists();
    fs::create_dir_all(dir).map_err(|err| format!("create {}: {err}", dir.display()))?;
    let owner = format!("{}:{}", uci.user, uci.group);
    if !dir_existed {
        let dir_str = dir.to_string_lossy().into_owned();
        let _ = run_cmd("chown", &[&owner, &dir_str]).await;
    }
    sempre_state::write_atomic(&path, yaml.as_bytes(), 0o600)
        .map_err(|err| format!("write {}: {err}", path.display()))?;
    let file_str = path.to_string_lossy().into_owned();
    let _ = run_cmd("chown", &[&owner, &file_str]).await;
    Ok(())
}

/// Atomically applies a validated `AdGuard Home` YAML configuration and returns a rollback snapshot.
pub(super) async fn apply_yaml_transaction(
    uci: &AdGuardUci,
    new_yaml: &str,
    force_enable_and_start: bool,
    verify_dns_port: Option<u16>,
) -> Result<AdGuardRollbackSnapshot, (&'static str, String)> {
    validate_safe_config_path(&uci.config_file)
        .map_err(|msg| ("ADGUARD_UNSAFE_CONFIG_PATH", msg))?;
    validate_yaml_with_binary(new_yaml)
        .await
        .map_err(|msg| ("ADGUARD_CONFIG_CHECK_FAILED", msg))?;

    let snapshot = AdGuardRollbackSnapshot {
        uci: uci.clone(),
        prev_yaml: fs::read_to_string(&uci.config_file).ok(),
        prev_uci_raw: fs::read_to_string(ADGUARD_UCI).ok(),
        prev_init_enabled: Path::new(INIT_SCRIPT).is_file() && run_init("enabled").await.is_ok(),
        was_running: process_running().await,
    };
    let should_run = force_enable_and_start || snapshot.was_running;

    if snapshot.was_running {
        let _ = run_init("stop").await;
    }
    if let Err(msg) = write_adguard_yaml(uci, new_yaml).await {
        let rb = rollback_snapshot(&snapshot).await;
        return Err(("ADGUARD_WRITE_FAILED", format!("{msg}{rb}")));
    }

    if force_enable_and_start {
        if let Err(msg) = enable_uci_and_start(uci, new_yaml).await {
            let rb = rollback_snapshot(&snapshot).await;
            return Err(("ADGUARD_START_FAILED", format!("{msg}{rb}")));
        }
    } else if should_run && let Err(msg) = run_init("start").await {
        let rb = rollback_snapshot(&snapshot).await;
        return Err(("ADGUARD_START_FAILED", format!("{msg}{rb}")));
    }

    if should_run {
        if !wait_for_process().await {
            let rb = rollback_snapshot(&snapshot).await;
            return Err((
                "ADGUARD_YAML_ROLLED_BACK",
                format!("AdGuard Home failed to start with the new configuration.{rb}"),
            ));
        }
        if let Some(port) = verify_dns_port
            && !wait_for_adguard_dns(port).await
        {
            let rb = rollback_snapshot(&snapshot).await;
            return Err((
                "ADGUARD_DNS_PROBE_FAILED",
                format!("AdGuard Home did not answer UDP DNS queries on port {port}.{rb}"),
            ));
        }
    }
    Ok(snapshot)
}

/// Restores `adguardhome.yaml`, `/etc/config/adguardhome` (including `jail_mount` and `enabled`),
/// `procd` `init.d` autostart symlink, and running state cleanly across all firmwares.
pub(super) async fn rollback_snapshot(snap: &AdGuardRollbackSnapshot) -> String {
    let _ = run_init("stop").await;
    let file_ok = match snap.prev_yaml.as_deref() {
        Some(prev) => write_adguard_yaml(&snap.uci, prev).await.is_ok(),
        None => match fs::remove_file(&snap.uci.config_file) {
            Ok(()) => true,
            Err(err) => err.kind() == std::io::ErrorKind::NotFound,
        },
    };
    let uci_ok = match snap.prev_uci_raw.as_deref() {
        Some(raw) => {
            sempre_state::write_atomic(Path::new(ADGUARD_UCI), raw.as_bytes(), 0o644).is_ok()
        }
        None => match fs::remove_file(ADGUARD_UCI) {
            Ok(()) => true,
            Err(err) => err.kind() == std::io::ErrorKind::NotFound,
        },
    };
    let _ = run_init(if snap.prev_init_enabled {
        "enable"
    } else {
        "disable"
    })
    .await;
    let run_ok = if snap.was_running {
        run_init("start").await.is_ok() && wait_for_process().await
    } else {
        true
    };
    if file_ok && uci_ok && run_ok {
        " Rolled back to the previous AdGuard Home state.".into()
    } else {
        " Warning: automatic rollback did not complete cleanly; inspect AdGuard Home status.".into()
    }
}

pub(super) async fn set_uci_enabled_if_present(enabled: bool) {
    if !Path::new(ADGUARD_UCI).is_file() {
        return;
    }
    let uci = read_uci();
    let requires_uci_flag = uci.enabled.is_some()
        || read_cached_text(INIT_SCRIPT).is_some_and(|script| {
            script.contains("'enabled:bool:0'") || script.contains("\"enabled:bool:0\"")
        });
    if requires_uci_flag {
        let val = if enabled { "1" } else { "0" };
        let _ = run_cmd(
            "uci",
            &["set", &format!("adguardhome.config.enabled={val}")],
        )
        .await;
        let _ = run_cmd("uci", &["commit", "adguardhome"]).await;
    }
}

async fn enable_uci_and_start(uci: &AdGuardUci, yaml: &str) -> Result<(), String> {
    if Path::new(ADGUARD_UCI).is_file()
        && let Ok(doc) = serde_yaml::from_str::<serde_json::Value>(yaml)
        && let Some(ext_file) = doc["dns"]["upstream_dns_file"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let config_dir = Path::new(&uci.config_file)
            .parent()
            .unwrap_or_else(|| Path::new("/etc/adguardhome"));
        if !Path::new(ext_file).starts_with(config_dir)
            && !uci.jail_mounts.iter().any(|m| m == ext_file)
        {
            let _ = run_cmd(
                "uci",
                &[
                    "add_list",
                    &format!("adguardhome.config.jail_mount={ext_file}"),
                ],
            )
            .await;
            let _ = run_cmd("uci", &["commit", "adguardhome"]).await;
        }
    }
    set_uci_enabled_if_present(true).await;
    let _ = run_init("enable").await;
    run_init("start").await
}

async fn wait_for_adguard_dns(port: u16) -> bool {
    for _ in 0..16 {
        if sempre_transparent::probe_udp_dns(port, Duration::from_millis(800)).await {
            return true;
        }
        sleep(Duration::from_millis(500)).await;
    }
    false
}

async fn wait_for_process() -> bool {
    for _ in 0..10 {
        sleep(Duration::from_millis(400)).await;
        if process_running().await {
            return true;
        }
    }
    false
}

pub(super) async fn is_adguard_running(
    state: &AppState,
    dns_port: Option<u16>,
    web_port: Option<u16>,
) -> bool {
    if dns_port.is_some_and(|port| state.manager.capture_dns_listening(port)) {
        return true;
    }
    if web_port.is_some_and(|port| {
        state.manager.capture_dns_listener_state(port)
            != sempre_transparent::DnsListenerState::Unavailable
    }) {
        return true;
    }
    process_running().await
}

async fn process_running() -> bool {
    Command::new("pidof")
        .arg("AdGuardHome")
        .output()
        .await
        .is_ok_and(|out| out.status.success() && !out.stdout.is_empty())
}

pub(super) async fn run_init(action: &str) -> Result<(), String> {
    run_cmd(INIT_SCRIPT, &[action]).await
}

pub(super) async fn run_cmd(program: &str, args: &[&str]) -> Result<(), String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .await
        .map_err(|err| format!("run {program}: {err}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "{program} {} failed: {}",
            args.join(" "),
            stderr.trim()
        ))
    }
}

async fn command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().await.ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}
