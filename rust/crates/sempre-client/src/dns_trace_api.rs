//! HTTP API endpoints for DNS rule preview, multi-entry active probing, and `OpenWrt` live client capture.
pub(crate) mod active_probe;
mod adguard_log;
pub(crate) mod desktop_live;
mod findings;
pub(crate) mod live_capture;
pub(crate) mod live_dnsmasq;
pub(crate) mod model;
mod preview;
mod preview_adguard;
mod preview_core;
mod preview_openwrt;
pub(crate) mod probe_driver;
mod singbox_live;
mod singbox_log;
pub(crate) mod system_resolver;

#[cfg(test)]
mod tests;

use std::{fs, net::IpAddr, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post},
};
use sempre_manager::parse_dnsmasq_uci;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{
    api::{AppState, api_error},
    capture_api::{DHCP_CONFIG, read_adguard_config, resolve_core_dns_port},
};
use active_probe::{ActiveDnsInput, run_active_dns_trace};
use live_capture::{LiveCaptureInput, run_live_capture};
use model::{DnsEntryOption, DnsTraceReport, extract_target_domain, normalize_query_types};
use preview::{PreviewContext, build_preview_report};
use system_resolver::{
    discover_primary_system_nameserver, load_active_core_json, normalize_custom_endpoint,
    read_resolv_auto,
};

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/network/diagnostics/dns/entries", get(get_entries))
        .route(
            "/api/v1/network/diagnostics/dns/preview",
            post(post_preview),
        )
        .route("/api/v1/network/diagnostics/dns/trace", post(post_trace))
        .route("/api/v1/network/diagnostics/dns/live", post(post_live))
        .route(
            "/api/v1/network/diagnostics/dns/verify-takeover",
            post(post_verify_takeover),
        )
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PreviewInput {
    target: String,
    query_types: Vec<String>,
    entry: String,
    custom_dns: String,
    client_mac: Option<String>,
}

pub(crate) async fn discover_entries(state: &AppState) -> Vec<DnsEntryOption> {
    let openwrt = state.manager.store().layout().openwrt;
    let mut out = Vec::new();
    if openwrt {
        let cap_status = state.manager.capture_live_status().await;
        let core_port = resolve_core_dns_port(state, &cap_status);
        let active_port = cap_status["dns_port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p != 0)
            .unwrap_or(core_port);
        out.push(DnsEntryOption {
            id: "lan_chain".into(),
            label: "LAN 接管链路 (推荐)".into(),
            endpoint: format!("127.0.0.1:{active_port}"),
            recommended: true,
            topology_node_id: "openwrt.capture",
        });
        if let Some((_, yaml)) = read_adguard_config()
            && let Ok(parsed) = serde_yaml::from_str::<Value>(&yaml)
            && let Some(adg_port) = parsed["dns"]["port"]
                .as_u64()
                .and_then(|p| u16::try_from(p).ok())
                .filter(|p| *p != 0)
        {
            out.push(DnsEntryOption {
                id: "adguard".into(),
                label: format!("AdGuard Home (:{adg_port})"),
                endpoint: format!("127.0.0.1:{adg_port}"),
                recommended: false,
                topology_node_id: "adguard",
            });
        }
        out.push(DnsEntryOption {
            id: "core".into(),
            label: format!("sing-box DNS (:{core_port})"),
            endpoint: format!("127.0.0.1:{core_port}"),
            recommended: false,
            topology_node_id: "core.dns",
        });
        let dnsmasq_port =
            parse_dnsmasq_uci(&fs::read_to_string(DHCP_CONFIG).unwrap_or_default()).port;
        if dnsmasq_port != 0 {
            out.push(DnsEntryOption {
                id: "dnsmasq".into(),
                label: format!("dnsmasq (:{dnsmasq_port})"),
                endpoint: format!("127.0.0.1:{dnsmasq_port}"),
                recommended: false,
                topology_node_id: "dnsmasq",
            });
        }
        out.push(DnsEntryOption {
            id: "system".into(),
            label: "路由器本机系统 DNS".into(),
            endpoint: "/etc/resolv.conf".into(),
            recommended: false,
            topology_node_id: "client.router",
        });
    } else {
        let has_fe = state.manager.dns_diagnostic_handle().await.is_some();
        if has_fe {
            out.push(DnsEntryOption {
                id: "sempre_frontend".into(),
                label: "Sempre 前置 DNS (推荐)".into(),
                endpoint: "internal-resolver".into(),
                recommended: true,
                topology_node_id: "sempre.frontend",
            });
        }
        if crate::runtime_control_api::client(state).is_ok() {
            out.push(DnsEntryOption {
                id: "core".into(),
                label: "受管核心 DNS (Clash API)".into(),
                endpoint: "core:/dns/query".into(),
                recommended: !has_fe,
                topology_node_id: "core.dns",
            });
        }
        out.push(DnsEntryOption {
            id: "system".into(),
            label: "当前系统 DNS".into(),
            endpoint: "OS resolver".into(),
            recommended: false,
            topology_node_id: "system.resolver",
        });
    }
    out.push(DnsEntryOption {
        id: "custom".into(),
        label: "自定义 DNS 服务器".into(),
        endpoint: "custom".into(),
        recommended: false,
        topology_node_id: "upstream.direct",
    });
    out
}

async fn post_verify_takeover(State(state): State<Arc<AppState>>) -> Response {
    Json(desktop_live::verify_system_takeover(&state).await).into_response()
}

async fn get_entries(State(state): State<Arc<AppState>>) -> Response {
    let entries = discover_entries(&state).await;
    Json(json!({
        "openwrt": state.manager.store().layout().openwrt,
        "entries": entries,
    }))
    .into_response()
}

async fn post_preview(
    State(state): State<Arc<AppState>>,
    Json(input): Json<PreviewInput>,
) -> Response {
    let (domain, is_ip) = match extract_target_domain(&input.target) {
        Ok(pair) => pair,
        Err(msg) => return api_error(StatusCode::BAD_REQUEST, "INVALID_DNS_TARGET", msg),
    };
    let report = compute_preview(
        &state,
        &domain,
        is_ip,
        &input.query_types,
        &input.entry,
        &input.custom_dns,
        input.client_mac.as_deref(),
    )
    .await;
    Json(report).into_response()
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn compute_preview(
    state: &AppState,
    domain: &str,
    is_ip: bool,
    raw_qtypes: &[String],
    entry: &str,
    custom_dns: &str,
    client_mac: Option<&str>,
) -> DnsTraceReport {
    let openwrt = state.manager.store().layout().openwrt;
    let qtypes = normalize_query_types(raw_qtypes);
    let capture = state.manager.capture_settings().ok();
    let cap_status = if openwrt {
        state.manager.capture_live_status().await
    } else {
        Value::Null
    };
    let core_dns_port = resolve_core_dns_port(state, &cap_status);
    let active_dns_port = cap_status["dns_port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .unwrap_or(core_dns_port);
    let dns_fallback = cap_status["dns_fallback"].as_bool() == Some(true);
    let adguard_file = if openwrt { read_adguard_config() } else { None };
    let dhcp_txt = if openwrt {
        fs::read_to_string(DHCP_CONFIG).unwrap_or_default()
    } else {
        String::new()
    };
    let dnsmasq = parse_dnsmasq_uci(&dhcp_txt);
    let resolv_auto = if openwrt {
        read_resolv_auto()
    } else {
        Vec::new()
    };
    let leases = if openwrt {
        fs::read_to_string("/tmp/dhcp.leases").unwrap_or_default()
    } else {
        String::new()
    };
    let hosts = if openwrt {
        fs::read_to_string("/etc/hosts").unwrap_or_default()
    } else {
        String::new()
    };
    let system_ns = if entry == "system" {
        discover_primary_system_nameserver().await
    } else {
        None
    };
    let custom_ep = normalize_custom_endpoint(custom_dns);
    let core_cfg = load_active_core_json(state);
    let fe_handle = state.manager.dns_diagnostic_handle().await;
    let fe_clos = fe_handle
        .as_ref()
        .map(|h| move |name: &str, qt: &str| h.preview_structured(name, qt));
    let fe_ref = fe_clos
        .as_ref()
        .map(|f| f as &dyn Fn(&str, &str) -> Vec<sempre_dns::FrontendRuleStep>);

    let ctx = PreviewContext {
        openwrt,
        entry,
        custom_dns: &custom_ep,
        system_nameserver: system_ns.as_deref(),
        capture: capture.as_ref(),
        dns_fallback,
        active_dns_port,
        core_dns_port,
        client_mac,
        adguard_yaml: adguard_file.as_ref().map(|(_, y)| y.as_str()),
        dnsmasq_port: dnsmasq.port,
        dnsmasq_servers: &dnsmasq.servers,
        resolv_auto_servers: &resolv_auto,
        dhcp_leases: &leases,
        etc_hosts: &hosts,
        core_config: core_cfg.as_ref(),
        frontend_steps: fe_ref,
    };
    build_preview_report(domain, is_ip, &qtypes, &ctx)
}

async fn post_trace(
    State(state): State<Arc<AppState>>,
    Json(input): Json<ActiveDnsInput>,
) -> Response {
    let (domain, is_ip) = match extract_target_domain(&input.target) {
        Ok(pair) => pair,
        Err(msg) => return api_error(StatusCode::BAD_REQUEST, "INVALID_DNS_TARGET", msg),
    };
    let (tx, rx) = mpsc::unbounded_channel::<(&'static str, Value)>();
    tokio::spawn(async move {
        let trace_id = uuid::Uuid::new_v4().to_string();
        let _ = tx.send((
            "dns-trace-started",
            json!({ "trace_id": trace_id, "domain": domain }),
        ));
        let tx_step = tx.clone();
        let id_step = trace_id.clone();
        let work = run_active_dns_trace(&state, &domain, is_ip, &input, move |query_trace| {
            let _ = tx_step.send((
                "dns-trace-query",
                json!({ "trace_id": id_step, "query": query_trace }),
            ));
        });
        match tokio::time::timeout(Duration::from_secs(30), work).await {
            Ok((report, _)) => {
                let _ = tx.send((
                    "dns-trace-completed",
                    json!({ "trace_id": trace_id, "report": report }),
                ));
            }
            Err(_) => {
                let _ = tx.send((
                    "error",
                    json!({ "trace_id": trace_id, "message": "DNS 链路实测超过 30 秒超时" }),
                ));
            }
        }
    });
    sse_response(rx)
}

async fn post_live(
    State(state): State<Arc<AppState>>,
    Json(input): Json<LiveCaptureInput>,
) -> Response {
    if !state.manager.store().layout().openwrt {
        return api_error(
            StatusCode::BAD_REQUEST,
            "OPENWRT_ONLY",
            "Live LAN client DNS capture is only available on OpenWrt gateways",
        );
    }
    let (tx, rx) = mpsc::unbounded_channel::<(&'static str, Value)>();
    tokio::spawn(async move {
        run_live_capture(&state, &input, |name, payload| {
            let _ = tx.send((name, payload));
        })
        .await;
    });
    sse_response(rx)
}

pub(crate) async fn run_for_full_trace(
    state: &AppState,
    host: &str,
    entry: Option<&str>,
    query_types: &[String],
    custom_dns: Option<&str>,
) -> (DnsTraceReport, Vec<IpAddr>) {
    let is_ip = host.parse::<IpAddr>().is_ok();
    let input = ActiveDnsInput {
        target: host.to_owned(),
        entry: entry.unwrap_or("").to_owned(),
        custom_dns: custom_dns.unwrap_or("").to_owned(),
        query_types: if query_types.is_empty() {
            vec!["A".into(), "AAAA".into()]
        } else {
            query_types.to_vec()
        },
        compare_entries: false,
    };
    run_active_dns_trace(state, host, is_ip, &input, |_| {}).await
}

fn sse_response(rx: mpsc::UnboundedReceiver<(&'static str, Value)>) -> Response {
    let stream = futures_util::stream::unfold(rx, |mut receiver| async move {
        let (name, data) = receiver.recv().await?;
        Some((Event::default().event(name).json_data(data), receiver))
    });
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(12)))
        .into_response()
}
