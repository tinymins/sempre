//! `OpenWrt` gateway capture API: settings, live status, LAN devices, and ADG/`dnsmasq` checks.
mod adguard;
pub(crate) mod adguard_auth;
pub(crate) mod adguard_runtime;
mod adguard_yaml;
pub(crate) mod topology;

use std::{fs, path::Path, sync::Arc};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use sempre_transparent::CaptureSettings;
use serde_json::{Value, json};

use crate::api::{AppState, api_error};
use topology::{inspect_dns_topology, parse_lan_devices};

pub(crate) const DHCP_CONFIG: &str = "/etc/config/dhcp";
pub(super) const ADGUARD_UCI: &str = "/etc/config/adguardhome";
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
        .merge(adguard::router())
}

pub(super) async fn get_capture(State(state): State<Arc<AppState>>) -> Response {
    match build_snapshot(&state).await {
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

async fn build_snapshot(state: &AppState) -> Result<Value, sempre_manager::ManagerError> {
    let settings = state.manager.capture_settings()?;
    let status = state.manager.capture_live_status().await;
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
        adguard_runtime::read_cached_text,
        |port| state.manager.capture_dns_listener_state(port),
    );
    let adguard_system = adguard::system_status(state).await;
    Ok(json!({
        "openwrt": state.manager.store().layout().openwrt,
        "settings": settings,
        "status": status,
        "interfaces": interfaces,
        "lan_devices": lan_devices,
        "dns_topology": dns_topology,
        "adguard_system": adguard_system,
    }))
}

pub(crate) fn read_adguard_config() -> Option<(String, String)> {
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

pub(crate) fn get_adguard_auth_meta(yaml: Option<&str>) -> (u16, bool) {
    let (users, web_port) = yaml.map_or_else(
        || (Vec::new(), None),
        adguard_yaml::extract_usernames_and_web_port,
    );
    (
        web_port.unwrap_or(adguard_yaml::DEFAULT_WEB_PORT),
        !users.is_empty(),
    )
}

fn parse_adguard_uci_config_path(uci: &str) -> Option<String> {
    let parsed = adguard_yaml::parse_uci(uci);
    (!parsed.config_file.is_empty()).then_some(parsed.config_file)
}

pub(crate) fn resolve_core_dns_port(state: &AppState, status: &Value) -> u16 {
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

#[cfg(test)]
mod tests {
    use sempre_transparent::DnsListenerState;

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
        let adg = "dns:\n  port: 5553\n  bind_hosts:\n    - 127.0.0.1\n  cache_optimistic: true\n  upstream_dns_file: /etc/domains-min.txt\n  upstream_dns:\n    - 9.9.9.9\n";
        let settings = CaptureSettings {
            front_dns_port: Some(5553),
            ..CaptureSettings::default()
        };
        let report = inspect_dns_topology(
            &settings,
            1053,
            dhcp,
            Some(("/etc/adguardhome/adguardhome.yaml", adg)),
            |path| {
                (path == "/etc/domains-min.txt")
                    .then(|| "127.0.0.1:1053\nhttps://dns.google/dns-query\n".into())
            },
            |port| {
                if port == 53 {
                    DnsListenerState::Ready
                } else {
                    DnsListenerState::Unavailable
                }
            },
        );
        assert!(report.dnsmasq.loop_detected);
        assert_eq!(report.adguard.port, Some(5553));
        assert!(report.adguard.points_to_core);
        assert!(report.adguard.loopback_only);
        let codes = report
            .issues
            .iter()
            .map(|item| item.code)
            .collect::<Vec<_>>();
        assert!(codes.contains(&"dnsmasq_loop"));
        assert!(codes.contains(&"front_dns_not_listening"));
        assert!(codes.contains(&"adguard_loopback_only"));
        assert!(codes.contains(&"adguard_cache_optimistic"));
        assert!(codes.contains(&"adguard_foreign_upstream"));
    }
}
