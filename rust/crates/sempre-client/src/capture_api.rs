//! `OpenWrt` gateway capture API: settings, live status, LAN devices, and ADG/`dnsmasq` checks.
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use sempre_manager::{DnsmasqUciConfig, parse_dnsmasq_uci};
use sempre_transparent::CaptureSettings;
use serde::Serialize;
use serde_json::{Value, json};

use crate::api::{AppState, api_error};

const DHCP_CONFIG: &str = "/etc/config/dhcp";
const ADGUARD_UCI: &str = "/etc/config/adguardhome";
const DHCP_LEASES: &str = "/tmp/dhcp.leases";
const PROC_ARP: &str = "/proc/net/arp";
const ADGUARD_PATHS: [&str; 6] = [
    "/etc/adguardhome/adguardhome.yaml",
    "/etc/adguardhome/AdGuardHome.yaml",
    "/etc/AdGuardHome.yaml",
    "/etc/adguardhome.yaml",
    "/etc/AdGuardHome/AdGuardHome.yaml",
    "/usr/bin/AdGuardHome/AdGuardHome.yaml",
];

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/capture", get(get_capture).put(update_capture))
        .route("/api/v1/capture/geoip/refresh", post(refresh_geoip))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct LanDevice {
    pub mac: String,
    pub ip: String,
    pub hostname: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsmasqInspection {
    pub port: u16,
    pub listening: bool,
    pub servers: Vec<String>,
    pub loop_detected: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[allow(clippy::struct_excessive_bools)] // Independent AdGuard diagnostic flags.
pub(crate) struct AdGuardInspection {
    pub detected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub listening: bool,
    pub upstreams: Vec<String>,
    pub points_to_core: bool,
    pub foreign_encrypted_upstreams: Vec<String>,
    pub cache_optimistic: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsTopologyIssue {
    pub code: &'static str,
    pub severity: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsTopologyReport {
    pub core_dns_port: u16,
    pub dnsmasq: DnsmasqInspection,
    pub adguard: AdGuardInspection,
    pub issues: Vec<DnsTopologyIssue>,
}

async fn get_capture(State(state): State<Arc<AppState>>) -> Response {
    match build_snapshot(&state) {
        Ok(body) => Json(body).into_response(),
        Err(error) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "CAPTURE_READ_FAILED",
            error.to_string(),
        ),
    }
}

async fn update_capture(
    State(state): State<Arc<AppState>>,
    Json(input): Json<CaptureSettings>,
) -> Response {
    if let Err(error) = state.manager.update_capture_settings(input).await {
        return api_error(
            StatusCode::BAD_REQUEST,
            "CAPTURE_UPDATE_FAILED",
            error.to_string(),
        );
    }
    get_capture(State(state)).await
}

async fn refresh_geoip(State(state): State<Arc<AppState>>) -> Response {
    if let Err(error) = state.manager.refresh_capture_geoip().await {
        return api_error(
            StatusCode::BAD_GATEWAY,
            "CAPTURE_GEOIP_REFRESH_FAILED",
            error.to_string(),
        );
    }
    get_capture(State(state)).await
}

fn build_snapshot(state: &AppState) -> Result<Value, sempre_manager::ManagerError> {
    let settings = state.manager.capture_settings()?;
    let status = state.manager.capture_status();
    let core_dns_port = resolve_core_dns_port(state, &status);
    let interfaces = sempre_network::inventory()
        .map(|inv| {
            inv.interfaces
                .into_iter()
                .map(|item| item.name)
                .filter(|name| name != "lo")
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let leases = fs::read_to_string(DHCP_LEASES).unwrap_or_default();
    let arp = fs::read_to_string(PROC_ARP).unwrap_or_default();
    let lan_devices = parse_lan_devices(&leases, &arp);

    let dhcp_text = fs::read_to_string(DHCP_CONFIG).unwrap_or_default();
    let adguard_file = read_adguard_config();
    let dns_topology = inspect_dns_topology(
        &settings,
        core_dns_port,
        &dhcp_text,
        adguard_file
            .as_ref()
            .map(|(path, text)| (path.as_str(), text.as_str())),
        |port| state.manager.capture_dns_listening(port),
    );
    Ok(json!({
        "openwrt": state.manager.store().layout().openwrt,
        "settings": settings,
        "status": status,
        "interfaces": interfaces,
        "lan_devices": lan_devices,
        "dns_topology": dns_topology,
    }))
}

fn read_adguard_config() -> Option<(String, String)> {
    let uci_path = fs::read_to_string(ADGUARD_UCI)
        .ok()
        .and_then(|text| parse_adguard_uci_config_path(&text));
    uci_path
        .into_iter()
        .chain(ADGUARD_PATHS.into_iter().map(str::to_owned))
        .find_map(|path| {
            fs::read_to_string(&path)
                .ok()
                .map(|content| (path, content))
        })
}

fn parse_adguard_uci_config_path(uci: &str) -> Option<String> {
    uci.lines().find_map(|raw| {
        let line = raw.trim();
        let rest = line.strip_prefix("option")?.trim_start();
        let value = rest.strip_prefix("config_file")?.trim();
        let unquoted = value.trim_matches(['\'', '"']).trim();
        (!unquoted.is_empty()).then(|| unquoted.to_owned())
    })
}

fn resolve_core_dns_port(state: &AppState, status: &Value) -> u16 {
    if let Some(port) = status["core_dns_port"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
    {
        return port;
    }
    if let Ok(document) = state.manager.state()
        && let Some(path) = document.runtime.runtime_config.as_deref()
        && let Some(port) = read_dns_inbound_port(Path::new(path))
    {
        return port;
    }
    1053
}

fn read_dns_inbound_port(path: &Path) -> Option<u16> {
    let data = fs::read(path).ok()?;
    let config: Value = serde_json::from_slice(&data).ok()?;
    config["inbounds"]
        .as_array()?
        .iter()
        .find(|inbound| inbound["tag"] == "dns-in")
        .and_then(|inbound| inbound["listen_port"].as_u64())
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
}

pub(crate) fn parse_lan_devices(leases: &str, arp: &str) -> Vec<LanDevice> {
    let mut by_mac: BTreeMap<String, LanDevice> = BTreeMap::new();
    for line in leases.lines() {
        let mut fields = line.split_whitespace();
        let _expiry = fields.next();
        let Some(mac) = fields.next().filter(|mac| valid_mac(mac)) else {
            continue;
        };
        let Some(ip) = fields.next() else { continue };
        let hostname = fields
            .next()
            .filter(|name| *name != "*")
            .unwrap_or("")
            .to_owned();
        let key = mac.to_ascii_lowercase();
        by_mac.insert(
            key.clone(),
            LanDevice {
                mac: key,
                ip: ip.to_owned(),
                hostname,
            },
        );
    }
    for line in arp.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let Some(ip) = fields.next() else { continue };
        let _hw_type = fields.next();
        let flags = fields.next().unwrap_or("");
        let Some(mac) = fields.next().filter(|mac| valid_mac(mac)) else {
            continue;
        };
        if flags == "0x0" || mac == "00:00:00:00:00:00" {
            continue;
        }
        let key = mac.to_ascii_lowercase();
        by_mac.entry(key.clone()).or_insert_with(|| LanDevice {
            mac: key,
            ip: ip.to_owned(),
            hostname: String::new(),
        });
    }
    by_mac.into_values().collect()
}

fn valid_mac(value: &str) -> bool {
    let parts = value.split(':').collect::<Vec<_>>();
    parts.len() == 6
        && parts
            .iter()
            .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(crate) fn inspect_dns_topology(
    settings: &CaptureSettings,
    core_dns_port: u16,
    dhcp_uci: &str,
    adguard_yaml: Option<(&str, &str)>,
    mut is_listening: impl FnMut(u16) -> bool,
) -> DnsTopologyReport {
    let DnsmasqUciConfig { port, servers } = parse_dnsmasq_uci(dhcp_uci);
    let dnsmasq_listening = port != 0 && is_listening(port);
    let loop_detected = servers.iter().any(|server| {
        targets_loopback_port(server, core_dns_port)
            || settings
                .front_dns_port
                .is_some_and(|front| targets_loopback_port(server, front))
    });
    let dnsmasq = DnsmasqInspection {
        port,
        listening: dnsmasq_listening,
        servers,
        loop_detected,
    };

    let adguard = adguard_yaml.map_or_else(AdGuardInspection::default, |(path, yaml)| {
        parse_adguard_yaml(path, yaml, core_dns_port, &mut is_listening)
    });

    let mut issues = Vec::new();
    if dnsmasq.loop_detected {
        issues.push(DnsTopologyIssue {
            code: "dnsmasq_loop",
            severity: "error",
        });
    }
    if adguard.port == Some(53) && (dnsmasq.port == 53 || settings.front_dns_port.is_none()) {
        issues.push(DnsTopologyIssue {
            code: "adguard_port_53_conflict",
            severity: "error",
        });
    }
    if let Some(front) = settings.front_dns_port
        && front != core_dns_port
        && !is_listening(front)
    {
        issues.push(DnsTopologyIssue {
            code: "front_dns_not_listening",
            severity: "warning",
        });
    }
    if adguard.detected && settings.front_dns_port == adguard.port && adguard.port.is_some() {
        if !adguard.points_to_core {
            issues.push(DnsTopologyIssue {
                code: "adguard_missing_core_upstream",
                severity: "warning",
            });
        }
        if adguard.points_to_core && adguard.cache_optimistic {
            issues.push(DnsTopologyIssue {
                code: "adguard_cache_optimistic",
                severity: "warning",
            });
        }
        if !adguard.foreign_encrypted_upstreams.is_empty() {
            issues.push(DnsTopologyIssue {
                code: "adguard_foreign_upstream",
                severity: "warning",
            });
        }
    }

    DnsTopologyReport {
        core_dns_port,
        dnsmasq,
        adguard,
        issues,
    }
}

fn parse_adguard_yaml(
    path: &str,
    yaml: &str,
    core_dns_port: u16,
    is_listening: &mut impl FnMut(u16) -> bool,
) -> AdGuardInspection {
    let parsed: Value = serde_yaml::from_str(yaml).unwrap_or(Value::Null);
    let dns = &parsed["dns"];
    let port = dns["port"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0);
    let upstreams = dns["upstream_dns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let points_to_core = upstreams
        .iter()
        .any(|entry| targets_loopback_port(entry, core_dns_port));
    let foreign_encrypted_upstreams = upstreams
        .iter()
        .filter(|entry| is_foreign_encrypted_upstream(entry))
        .cloned()
        .collect();
    let cache_optimistic = dns["cache_optimistic"].as_bool() == Some(true);
    let listening = port.is_some_and(is_listening);
    AdGuardInspection {
        detected: true,
        config_path: Some(path.to_owned()),
        port,
        listening,
        upstreams,
        points_to_core,
        foreign_encrypted_upstreams,
        cache_optimistic,
    }
}

fn targets_loopback_port(entry: &str, wanted_port: u16) -> bool {
    let after_bracket = entry
        .rsplit_once(']')
        .map_or(entry, |(_, tail)| tail)
        .trim();
    let target = if after_bracket.starts_with('/') {
        after_bracket
            .rsplit_once('/')
            .map_or(after_bracket, |(_, tail)| tail)
            .trim()
    } else {
        after_bracket
    };
    for prefix in [
        "127.0.0.1:",
        "127.0.0.1#",
        "localhost:",
        "localhost#",
        "[::1]:",
        "::1#",
        "udp://127.0.0.1:",
        "tcp://127.0.0.1:",
    ] {
        if let Some(port_text) = target.strip_prefix(prefix) {
            let digits = port_text
                .split(['/', ' '])
                .next()
                .unwrap_or("")
                .parse::<u16>();
            if digits == Ok(wanted_port) {
                return true;
            }
        }
    }
    false
}

fn is_foreign_encrypted_upstream(entry: &str) -> bool {
    let lower = entry.to_ascii_lowercase();
    if !(lower.starts_with("https://")
        || lower.starts_with("tls://")
        || lower.starts_with("quic://"))
    {
        return false;
    }
    [
        "dns.google",
        "8.8.8.8",
        "8.8.4.4",
        "cloudflare-dns.com",
        "1.1.1.1",
        "1.0.0.1",
        "dns.quad9.net",
        "9.9.9.9",
        "opendns.com",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topology_and_lan_devices_detect_loops_adguard_and_dhcp_clients() {
        let leases = "1700000000 AA:BB:CC:DD:EE:01 192.168.1.10 apple-tv *\n";
        let arp = "IP address HW type Flags HW address Mask Device\n\
192.168.1.10 0x1 0x2 aa:bb:cc:dd:ee:01 * br-lan\n\
192.168.1.20 0x1 0x2 aa:bb:cc:dd:ee:02 * br-lan\n\
192.168.1.30 0x1 0x0 00:00:00:00:00:00 * br-lan\n";
        let devices = parse_lan_devices(leases, arp);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].hostname, "apple-tv");
        assert_eq!(devices[1].ip, "192.168.1.20");

        let dhcp = "config dnsmasq\n\toption port '53'\n\tlist server '127.0.0.1#1053'\n";
        let adg_uci = "config adguardhome 'config'\n\toption config_file '/etc/adguardhome/adguardhome.yaml'\n";
        assert_eq!(
            parse_adguard_uci_config_path(adg_uci).as_deref(),
            Some("/etc/adguardhome/adguardhome.yaml")
        );
        let adg = "dns:\n  port: 5553\n  cache_optimistic: true\n  upstream_dns:\n    - 127.0.0.1:1053\n    - https://dns.google/dns-query\n";
        let settings = CaptureSettings {
            front_dns_port: Some(5553),
            ..CaptureSettings::default()
        };
        let report = inspect_dns_topology(
            &settings,
            1053,
            dhcp,
            Some(("/etc/AdGuardHome.yaml", adg)),
            |port| port == 53,
        );
        assert!(report.dnsmasq.loop_detected);
        assert_eq!(report.adguard.port, Some(5553));
        assert!(report.adguard.points_to_core);
        let codes = report
            .issues
            .iter()
            .map(|item| item.code)
            .collect::<Vec<_>>();
        assert!(codes.contains(&"dnsmasq_loop"));
        assert!(codes.contains(&"front_dns_not_listening"));
        assert!(codes.contains(&"adguard_cache_optimistic"));
        assert!(codes.contains(&"adguard_foreign_upstream"));
    }
}
