//! OS system DNS endpoint discovery and effective runtime core configuration loader.
use std::fs;
#[cfg(target_os = "windows")]
use std::net::IpAddr;

use serde_json::Value;

use crate::api::AppState;

pub(crate) async fn discover_primary_system_nameserver() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        if let Ok(Ok(Some(ip))) =
            tokio::task::spawn_blocking(sempre_network::windows::primary_system_dns).await
        {
            return Some(match ip {
                IpAddr::V4(v4) => format!("{v4}:53"),
                IpAddr::V6(v6) => format!("[{v6}]:53"),
            });
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = tokio::process::Command::new("/usr/sbin/scutil")
            .arg("--dns")
            .output()
            .await
            && out.status.success()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(ep) = parse_macos_scutil_primary_ns(&text) {
                return Some(ep);
            }
        }
    }
    if let Ok(resolv) = fs::read_to_string("/etc/resolv.conf")
        && let Some(ep) = parse_resolv_conf_primary_ns(&resolv)
    {
        return Some(ep);
    }
    None
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_macos_scutil_primary_ns(scutil_out: &str) -> Option<String> {
    let mut in_scoped = false;
    let mut host: Option<String> = None;
    let mut port: u16 = 53;
    for line in scutil_out.lines().map(str::trim) {
        if line.starts_with("DNS configuration (for scoped queries)") {
            in_scoped = true;
            if host.is_some() {
                break;
            }
        }
        if in_scoped {
            continue;
        }
        if line.starts_with("resolver #") && host.is_some() {
            break;
        }
        if host.is_none()
            && let Some((_, val)) = line.split_once("nameserver[0] :")
        {
            let h = val.trim();
            if !h.is_empty() {
                host = Some(h.to_owned());
            }
        } else if let Some((_, val)) = line.split_once("port :")
            && let Ok(p) = val.trim().parse::<u16>()
            && p != 0
        {
            port = p;
        }
    }
    host.map(|h| {
        if h.contains(':') {
            format!("[{h}]:{port}")
        } else {
            format!("{h}:{port}")
        }
    })
}

pub(crate) fn parse_resolv_conf_primary_ns(resolv: &str) -> Option<String> {
    for line in resolv.lines() {
        let clean = line.split('#').next().unwrap_or("").trim();
        if let Some(rest) = clean.strip_prefix("nameserver") {
            let ns = rest.trim();
            if !ns.is_empty() {
                return Some(if ns.contains(':') {
                    format!("[{ns}]:53")
                } else {
                    format!("{ns}:53")
                });
            }
        }
    }
    None
}

pub(crate) fn normalize_custom_endpoint(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "223.5.5.5:53".into();
    }
    if trimmed.contains("://") || trimmed.contains(':') {
        trimmed.into()
    } else {
        format!("{trimmed}:53")
    }
}

pub(crate) fn load_active_core_info(state: &AppState) -> (Option<String>, Option<Value>) {
    if let Ok(effective) = state.manager.effective_runtime_config() {
        let parsed = serde_json::from_str(&effective.content)
            .or_else(|_| serde_yaml::from_str(&effective.content))
            .ok();
        return (Some(effective.core), parsed);
    }
    let selected = state
        .manager
        .state()
        .ok()
        .and_then(|doc| doc.selected.map(|sel| sel.core));
    (selected, None)
}

pub(crate) fn load_active_core_json(state: &AppState) -> Option<Value> {
    load_active_core_info(state).1
}

pub(crate) fn read_resolv_auto() -> Vec<String> {
    fs::read_to_string("/tmp/resolv.conf.d/resolv.conf.auto")
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().strip_prefix("nameserver"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
