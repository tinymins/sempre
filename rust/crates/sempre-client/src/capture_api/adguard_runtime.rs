//! Process, `procd` init, `uci`, and `--check-config` helpers for system `AdGuard Home`.
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use tokio::{process::Command, time::sleep};

use super::{
    ADGUARD_UCI,
    adguard_yaml::{AdGuardUci, parse_uci},
};
use crate::api::AppState;

pub(super) const INIT_SCRIPT: &str = "/etc/init.d/adguardhome";
const BIN_CANDIDATES: [&str; 2] = ["/usr/bin/AdGuardHome", "/opt/AdGuardHome/AdGuardHome"];

pub(super) fn read_uci() -> AdGuardUci {
    fs::read_to_string(ADGUARD_UCI)
        .ok()
        .map_or_else(AdGuardUci::default, |text| parse_uci(&text))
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

pub(super) async fn write_adguard_yaml(uci: &AdGuardUci, yaml: &str) -> Result<(), String> {
    let path = PathBuf::from(&uci.config_file);
    let Some(dir) = path.parent() else {
        return Err(format!("invalid AdGuard Home path {}", uci.config_file));
    };
    fs::create_dir_all(dir).map_err(|err| format!("create {}: {err}", dir.display()))?;
    sempre_state::write_atomic(&path, yaml.as_bytes(), 0o600)
        .map_err(|err| format!("write {}: {err}", path.display()))?;
    let owner = format!("{}:{}", uci.user, uci.group);
    let dir_str = dir.to_string_lossy().into_owned();
    let _ = run_cmd("chown", &["-R", &owner, &dir_str]).await;
    Ok(())
}

pub(super) async fn enable_uci_and_start(uci: &AdGuardUci, yaml: &str) -> Result<(), String> {
    if let Ok(doc) = serde_yaml::from_str::<serde_json::Value>(yaml)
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
        }
    }
    let _ = run_cmd("uci", &["set", "adguardhome.config.enabled=1"]).await;
    let _ = run_cmd("uci", &["commit", "adguardhome"]).await;
    let _ = run_init("enable").await;
    run_init("start").await
}

pub(super) async fn wait_for_adguard_dns(port: u16) -> bool {
    for _ in 0..16 {
        if sempre_transparent::probe_udp_dns(port, Duration::from_millis(800)).await {
            return true;
        }
        sleep(Duration::from_millis(500)).await;
    }
    false
}

pub(super) async fn wait_for_process() -> bool {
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
    if process_running().await {
        return true;
    }
    dns_port.is_some_and(|port| state.manager.capture_dns_listening(port))
        || web_port.is_some_and(|port| {
            state.manager.capture_dns_listener_state(port)
                != sempre_transparent::DnsListenerState::Unavailable
        })
}

pub(super) async fn process_running() -> bool {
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

pub(super) async fn command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().await.ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}
