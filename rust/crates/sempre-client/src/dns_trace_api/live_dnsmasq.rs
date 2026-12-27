//! Crash-safe temporary `dnsmasq` query-log guard and `nftables` counter helper for `OpenWrt` live capture.
use std::{
    fs,
    path::{Path, PathBuf},
};

use tokio::process::Command;

use super::model::{DnsTraceNode, Provenance};

const DNSMASQ_MARKER: &str = "dnsmasq-debug-log.active";

pub(crate) fn cleanup_stale_dnsmasq_debug_log(layout: &sempre_state::Layout) {
    if !layout.openwrt {
        return;
    }
    let run_dir = layout.daemon_control.parent().unwrap_or(&layout.home);
    let marker = run_dir.join(DNSMASQ_MARKER);
    if !marker.is_file() {
        return;
    }
    let prev = fs::read_to_string(&marker).unwrap_or_default();
    let _ = fs::remove_file(&marker);
    std::thread::spawn(move || {
        restore_dnsmasq_logqueries_sync(prev.trim());
    });
}

fn restore_dnsmasq_logqueries_sync(prev: &str) {
    if prev.is_empty() {
        let _ = std::process::Command::new("uci")
            .args(["-q", "delete", "dhcp.@dnsmasq[0].logqueries"])
            .status();
    } else {
        let _ = std::process::Command::new("uci")
            .args(["set", &format!("dhcp.@dnsmasq[0].logqueries={prev}")])
            .status();
    }
    let _ = std::process::Command::new("uci")
        .args(["commit", "dhcp"])
        .status();
    let _ = std::process::Command::new("/etc/init.d/dnsmasq")
        .arg("reload")
        .status();
}

pub(super) struct DnsmasqLogGuard {
    marker: PathBuf,
    previous: String,
    active: bool,
}

impl DnsmasqLogGuard {
    pub(super) async fn acquire(run_dir: &Path, enable: bool) -> Self {
        let marker = run_dir.join(DNSMASQ_MARKER);
        if !enable {
            return Self {
                marker,
                previous: String::new(),
                active: false,
            };
        }
        let prev = Command::new("uci")
            .args(["-q", "get", "dhcp.@dnsmasq[0].logqueries"])
            .output()
            .await
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        if prev == "1" {
            return Self {
                marker,
                previous: prev,
                active: false,
            };
        }
        let _ = fs::write(&marker, &prev);
        let _ = Command::new("uci")
            .args(["set", "dhcp.@dnsmasq[0].logqueries=1"])
            .status()
            .await;
        let _ = Command::new("uci").args(["commit", "dhcp"]).status().await;
        let _ = Command::new("/etc/init.d/dnsmasq")
            .arg("reload")
            .status()
            .await;
        Self {
            marker,
            previous: prev,
            active: true,
        }
    }
}

impl Drop for DnsmasqLogGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let prev = self.previous.clone();
        let _ = fs::remove_file(&self.marker);
        std::thread::spawn(move || {
            restore_dnsmasq_logqueries_sync(&prev);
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
