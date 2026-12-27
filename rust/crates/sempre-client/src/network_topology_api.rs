//! `GET /api/v1/network/topology` — Cross-platform DNS & takeover architecture topology endpoint.
mod core_dns;
mod desktop;
mod desktop_core;
pub(crate) mod model;
mod openwrt;
mod openwrt_downstream;

#[cfg(test)]
mod tests;

use std::{fs, sync::Arc};

use axum::{
    Json, Router,
    extract::State,
    response::{IntoResponse, Response},
    routing::get,
};
use sempre_manager::NetworkMode;
use serde_json::Value;

use crate::{
    api::AppState,
    capture_api::{
        DHCP_CONFIG, adguard_runtime, read_adguard_config, resolve_core_dns_port,
        topology::inspect_dns_topology,
    },
    dns_trace_api::system_resolver::{
        discover_primary_system_nameserver, parse_resolv_conf_primary_ns, read_resolv_auto,
    },
};
use desktop::{DesktopTopologyInput, build_desktop_topology};
pub(crate) use model::{NetworkTopology, TakeoverVerificationRecord};
use openwrt::{OpenwrtTopologyInput, build_openwrt_topology};

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/network/topology", get(get_topology))
}

async fn get_topology(State(state): State<Arc<AppState>>) -> Response {
    let topology = collect_live_topology(&state).await;
    Json(topology).into_response()
}

pub(crate) async fn collect_live_topology(state: &AppState) -> NetworkTopology {
    let is_openwrt = state.manager.store().layout().openwrt;
    let doc = state.manager.state().ok();
    let runtime_state = doc
        .as_ref()
        .and_then(|d| serde_json::to_value(d.runtime.state).ok())
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "stopped".into());
    let (core_name, core_version) = doc.as_ref().and_then(|d| d.active.as_ref()).map_or_else(
        || (String::new(), String::new()),
        |a| (a.core.clone(), a.version.clone()),
    );
    let profile_name = resolve_active_profile_name(state, doc.as_ref());

    let (config_source, config_revision, core_config) =
        match state.manager.effective_runtime_config() {
            Ok(eff) => {
                let rev: String = eff.hash.chars().take(12).collect();
                let parsed: Option<Value> = serde_json::from_str(&eff.content)
                    .or_else(|_| serde_yaml::from_str(&eff.content))
                    .ok();
                (eff.source, rev, parsed)
            }
            Err(_) => ("none", String::new(), None),
        };

    let ipv6_default_route = detect_ipv6_default_route();
    let verified = state
        .takeover_verification
        .lock()
        .expect("takeover verification lock")
        .clone();

    if is_openwrt {
        collect_openwrt_live_topology(
            state,
            ipv6_default_route,
            runtime_state,
            core_name,
            core_version,
            profile_name,
            config_revision,
            config_source,
            core_config,
            verified,
        )
        .await
    } else {
        let gateway_mode = state.manager.network_settings().mode == NetworkMode::Gateway;
        let system_primary_dns = discover_primary_system_nameserver().await;
        let input = DesktopTopologyInput {
            os: host_os_name(),
            arch: std::env::consts::ARCH,
            gateway_mode,
            ipv6_default_route,
            runtime_state,
            core_name,
            core_version,
            profile_name,
            config_revision,
            config_source,
            dns_settings_enabled: state.manager.dns_settings().enabled,
            frontend_status: state.manager.dns_frontend_status(),
            system_primary_dns,
            core_config,
            verified,
        };
        build_desktop_topology(&input)
    }
}

#[allow(clippy::too_many_arguments)]
async fn collect_openwrt_live_topology(
    state: &AppState,
    ipv6_default_route: bool,
    runtime_state: String,
    core_name: String,
    core_version: String,
    profile_name: String,
    config_revision: String,
    config_source: &'static str,
    core_config: Option<Value>,
    verified: Option<TakeoverVerificationRecord>,
) -> NetworkTopology {
    let capture = state.manager.capture_settings().unwrap_or_default();
    let cap_status = state.manager.capture_live_status().await;
    let core_dns_port = resolve_core_dns_port(state, &cap_status);
    let active_dns_port = cap_status["dns_port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .unwrap_or(core_dns_port);
    let capture_active = cap_status["active"].as_bool() == Some(true);
    let dns_fallback = cap_status["dns_fallback"].as_bool() == Some(true);
    let dns_fallback_reason = cap_status["dns_fallback_reason"]
        .as_str()
        .unwrap_or("")
        .to_owned();

    let dhcp_text = fs::read_to_string(DHCP_CONFIG).unwrap_or_default();
    let adguard_file = read_adguard_config();
    let dns_report = inspect_dns_topology(
        &capture,
        core_dns_port,
        &dhcp_text,
        adguard_file
            .as_ref()
            .map(|(path, text)| (path.as_str(), text.as_str())),
        adguard_runtime::read_cached_text,
        |port| state.manager.capture_dns_listener_state(port),
    );
    let (adguard_lan_split, adguard_filter_count) =
        inspect_adguard_extras(adguard_file.as_ref().map(|(_, y)| y.as_str()), &dns_report);
    let router_resolv_dns = fs::read_to_string("/etc/resolv.conf")
        .ok()
        .and_then(|t| parse_resolv_conf_primary_ns(&t));

    let input = OpenwrtTopologyInput {
        arch: std::env::consts::ARCH,
        ipv6_default_route,
        runtime_state,
        core_name,
        core_version,
        profile_name,
        config_revision,
        config_source,
        capture,
        capture_active,
        active_dns_port,
        core_dns_port,
        dns_fallback,
        dns_fallback_reason,
        dns_report,
        adguard_lan_split,
        adguard_filter_count,
        resolv_auto_servers: read_resolv_auto(),
        router_resolv_dns,
        core_config,
        verified,
    };
    build_openwrt_topology(&input)
}

fn inspect_adguard_extras(
    yaml: Option<&str>,
    report: &crate::capture_api::topology::DnsTopologyReport,
) -> (bool, usize) {
    let lan_split = report
        .adguard
        .upstreams
        .iter()
        .any(|u| u.contains("/lan/") || u.contains("/local/"));
    let filter_count = yaml
        .and_then(|y| serde_yaml::from_str::<Value>(y).ok())
        .and_then(|v| {
            v["filters"].as_array().map(|arr| {
                arr.iter()
                    .filter(|f| f["enabled"].as_bool() != Some(false))
                    .count()
            })
        })
        .unwrap_or(0);
    (lan_split, filter_count)
}

fn resolve_active_profile_name(state: &AppState, doc: Option<&sempre_state::Document>) -> String {
    let Some(id) = doc.and_then(|d| d.active_profile_id.as_deref()) else {
        return String::new();
    };
    if let Ok(cat) = state.manager.subscriptions().read()
        && let Some(p) = cat.profiles.iter().find(|p| p.id == id)
    {
        return p.name.clone();
    }
    id.to_owned()
}

const fn host_os_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

fn detect_ipv6_default_route() -> bool {
    sempre_network::route_table().map_or(true, |routes| {
        routes
            .iter()
            .any(|r| r.family == "ipv6" && (r.destination == "default" || r.destination == "::/0"))
    })
}
