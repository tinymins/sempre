//! Zero-UCI-mutation temporary `dnsmasq` query-log guard in tmpfs RAM (`/tmp/dnsmasq*.d`)
//! and `nftables` counter helper for `OpenWrt` live capture.
use std::{
    fs,
    path::{Path, PathBuf},
};

use tokio::process::Command;
use tracing::warn;

use super::model::{DnsTraceNode, Provenance};

const DNSMASQ_MARKER: &str = "dnsmasq-debug-log.active";
const TEMP_CONF_NAME: &str = "sempre-debug-log.conf";

pub(crate) fn cleanup_stale_dnsmasq_debug_log(layout: &sempre_state::Layout) {
    if !layout.openwrt {
        return;
    }
    let run_dir = layout.daemon_control.parent().unwrap_or(&layout.home);
    let marker = run_dir.join(DNSMASQ_MARKER);
    if !marker.is_file() {
        return;
    }
    let conf_path = fs::read_to_string(&marker).unwrap_or_default();
    std::thread::spawn(move || {
        let _ = restore_temp_conf_sync(Path::new(conf_path.trim()), &marker);
    });
}

fn discover_ram_dnsmasq_conf_dir() -> Result<Option<PathBuf>, String> {
    let entries = fs::read_dir("/var/etc")
        .map_err(|e| format!("无法读取 /var/etc 检查 dnsmasq 运行配置: {e}"))?;
    let mut found_dir = None;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("dnsmasq.conf.") {
            continue;
        }
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        if text
            .lines()
            .any(|line| line.trim().starts_with("log-queries"))
        {
            // Already enabled by user configuration; no temporary override needed.
            return Ok(None);
        }
        for line in text.lines() {
            if let Some(dir) = line.trim().strip_prefix("conf-dir=") {
                let clean = dir.split(',').next().unwrap_or(dir).trim();
                if (clean.starts_with("/tmp/") || clean.starts_with("/var/"))
                    && !clean.contains("..")
                {
                    found_dir = Some(PathBuf::from(clean));
                }
            }
        }
    }
    found_dir.map_or_else(
        || Err("未找到位于内存 (/tmp) 的 dnsmasq conf-dir，已拒绝修改 /etc/config/dhcp".into()),
        |dir| Ok(Some(dir)),
    )
}

fn restore_temp_conf_sync(conf_file: &Path, marker: &Path) -> Result<(), String> {
    if !conf_file.as_os_str().is_empty()
        && (conf_file.starts_with("/tmp/") || conf_file.starts_with("/var/"))
        && conf_file.exists()
        && let Err(err) = fs::remove_file(conf_file)
    {
        let msg = format!(
            "删除临时 dnsmasq 日志配置 {} 失败: {err}",
            conf_file.display()
        );
        warn!("{msg}");
        return Err(msg);
    }
    let status = std::process::Command::new("/etc/init.d/dnsmasq")
        .arg("restart")
        .status()
        .map_err(|err| format!("重启 dnsmasq 恢复日志配置失败: {err}"))?;
    if !status.success() {
        let msg = format!("dnsmasq restart 退出码异常: {status}");
        warn!("{msg}");
        return Err(msg);
    }
    let _ = fs::remove_file(marker);
    Ok(())
}

pub(super) struct DnsmasqLogGuard {
    marker: PathBuf,
    conf_file: PathBuf,
    active: bool,
    pub(super) warning: Option<String>,
}

impl DnsmasqLogGuard {
    pub(super) async fn acquire(run_dir: &Path, enable: bool) -> Self {
        let marker = run_dir.join(DNSMASQ_MARKER);
        if !enable {
            return Self {
                marker,
                conf_file: PathBuf::new(),
                active: false,
                warning: None,
            };
        }
        let conf_dir = match discover_ram_dnsmasq_conf_dir() {
            Ok(Some(dir)) => dir,
            Ok(None) => {
                return Self {
                    marker,
                    conf_file: PathBuf::new(),
                    active: false,
                    warning: None,
                };
            }
            Err(msg) => {
                return Self {
                    marker,
                    conf_file: PathBuf::new(),
                    active: false,
                    warning: Some(msg),
                };
            }
        };
        if let Err(err) = fs::create_dir_all(&conf_dir) {
            return Self {
                marker,
                conf_file: PathBuf::new(),
                active: false,
                warning: Some(format!("创建 {} 失败: {err}", conf_dir.display())),
            };
        }
        let conf_file = conf_dir.join(TEMP_CONF_NAME);
        let _ = fs::write(&marker, conf_file.display().to_string());
        if let Err(err) = fs::write(&conf_file, "log-queries=extra\n") {
            let _ = fs::remove_file(&marker);
            return Self {
                marker,
                conf_file: PathBuf::new(),
                active: false,
                warning: Some(format!("写入临时日志配置失败: {err}")),
            };
        }
        let ok = Command::new("/etc/init.d/dnsmasq")
            .arg("restart")
            .status()
            .await
            .is_ok_and(|s| s.success());
        if !ok {
            let _ = fs::remove_file(&conf_file);
            return Self {
                marker,
                conf_file: PathBuf::new(),
                active: false,
                warning: Some("应用临时 dnsmasq 查询日志失败，已回退".into()),
            };
        }
        Self {
            marker,
            conf_file,
            active: true,
            warning: None,
        }
    }

    pub(super) async fn release(&mut self) -> Option<String> {
        if !self.active {
            return None;
        }
        self.active = false;
        let conf = self.conf_file.clone();
        let marker = self.marker.clone();
        tokio::task::spawn_blocking(move || restore_temp_conf_sync(&conf, &marker).err())
            .await
            .ok()
            .flatten()
    }
}

impl Drop for DnsmasqLogGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let conf = self.conf_file.clone();
        let marker = self.marker.clone();
        std::thread::spawn(move || {
            let _ = restore_temp_conf_sync(&conf, &marker);
        });
    }
}

pub(super) async fn read_nft_dns_packets() -> Option<u64> {
    let out = Command::new("nft")
        .args(["list", "chain", "inet", "sempre_capture", "dns"])
        .output()
        .await
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if line.contains("redirect to")
            && let Some((_, after)) = line.split_once("packets ")
            && let Some(num) = after.split_whitespace().next()
        {
            return num.parse::<u64>().ok();
        }
    }
    None
}

pub(super) async fn check_dnsmasq_logread(domain: &str, qtype: &str) -> Option<DnsTraceNode> {
    let out = Command::new("logread")
        .args(["-e", "dnsmasq"])
        .output()
        .await
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let matched: Vec<String> = text
        .lines()
        .rev()
        .take(80)
        .filter(|l| l.to_ascii_lowercase().contains(domain))
        .take(6)
        .map(str::to_owned)
        .collect();
    if matched.is_empty() {
        return None;
    }
    Some(DnsTraceNode {
        id: format!("live-dnsmasq-{qtype}"),
        component: "dnsmasq",
        title: "dnsmasq 转发与响应日志".into(),
        status: "passed",
        provenance: Provenance::LogCorrelated,
        ambiguous: false,
        detail: matched.first().cloned().unwrap_or_default(),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: None,
        response: None,
        evidence: matched,
        children: Vec::new(),
    })
}
