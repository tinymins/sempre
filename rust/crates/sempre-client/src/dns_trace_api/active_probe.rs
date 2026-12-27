//! Active DNS trace orchestration across selectable entrypoints and live runtime log correlation.
use std::{
    collections::HashSet,
    fs,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::Utc;
use ipnet::IpNet;
use sempre_core_control::Connection;
use sempre_manager::parse_dnsmasq_uci;
use serde::Deserialize;
use serde_json::Value;

use super::{
    adguard_log::{AdgCorrelateSpec, correlate_adguard_node, filter_list_names},
    discover_entries,
    findings::{FindingInputs, analyze_dns_findings},
    model::{
        DnsEntryOption, DnsQueryTrace, DnsTraceNode, DnsTraceReport, DnsTransportInfo, Provenance,
        normalize_query_types,
    },
    preview::{PreviewContext, preview_dnsmasq},
    probe_driver::{probe_entry_once, run_comparisons},
    singbox_log::{CorrelatedSingBoxDns, correlate_singbox_logs},
    system_resolver::{load_active_core_json, read_resolv_auto},
};
use crate::{
    api::AppState,
    capture_api::{
        DHCP_CONFIG, adguard_auth::fetch_querylog, get_adguard_auth_meta, read_adguard_config,
    },
};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ActiveDnsInput {
    pub target: String,
    pub entry: String,
    pub custom_dns: String,
    pub query_types: Vec<String>,
    pub compare_entries: bool,
}

pub(crate) async fn run_active_dns_trace<F>(
    state: &AppState,
    domain: &str,
    is_ip_literal: bool,
    input: &ActiveDnsInput,
    mut on_query_done: F,
) -> (DnsTraceReport, Vec<IpAddr>)
where
    F: FnMut(&DnsQueryTrace) + Send,
{
    if is_ip_literal {
        return ip_literal_report(domain);
    }
    let entries = discover_entries(state).await;
    let chosen_entry = if input.entry.trim().is_empty() {
        entries
            .iter()
            .find(|e| e.recommended)
            .map_or_else(|| "system".into(), |e| e.id.clone())
    } else {
        input.entry.trim().to_owned()
    };
    let qtypes = normalize_query_types(&input.query_types);
    let fakeip_ranges = state.manager.runtime_fakeip_ranges().unwrap_or_default();
    let core_config = load_active_core_json(state);
    let (core_client, baseline_conn_ids, log_buffer, log_reader) =
        attach_core_log_collector(state).await;

    let mut queries = Vec::new();
    let mut resolved_ips = Vec::new();
    let mut sb_correlations: Vec<(String, CorrelatedSingBoxDns)> = Vec::new();

    for qtype in &qtypes {
        let ctx = SingleQueryCtx {
            domain,
            qtype,
            chosen_entry: &chosen_entry,
            custom_dns: &input.custom_dns,
            entries: &entries,
            core_config: core_config.as_ref(),
            fakeip_ranges: &fakeip_ranges,
            log_buffer: &log_buffer,
            core_client: core_client.as_ref(),
            baseline_conn_ids: &baseline_conn_ids,
        };
        let (trace, ips, sb_corr) = execute_single_qtype(state, &ctx).await;
        for ip in ips {
            if !resolved_ips.contains(&ip) {
                resolved_ips.push(ip);
            }
        }
        if let Some(corr) = sb_corr {
            sb_correlations.push((qtype.clone(), corr));
        }
        on_query_done(&trace);
        queries.push(trace);
    }

    let comparisons = if input.compare_entries {
        let first_qtype = qtypes.first().map_or("A", String::as_str);
        run_comparisons(state, domain, first_qtype, &entries, &fakeip_ranges).await
    } else {
        Vec::new()
    };
    if let Some(handle) = log_reader {
        handle.abort();
    }

    let findings = compute_active_findings(
        state,
        domain,
        &chosen_entry,
        &queries,
        &comparisons,
        &sb_correlations,
    )
    .await;
    (
        DnsTraceReport {
            mode: "active",
            domain: domain.into(),
            is_ip_literal: false,
            entry: chosen_entry,
            query_types: qtypes,
            queries,
            comparisons,
            findings,
        },
        resolved_ips,
    )
}

fn ip_literal_report(domain: &str) -> (DnsTraceReport, Vec<IpAddr>) {
    let ip = domain.parse::<IpAddr>().ok();
    let report = DnsTraceReport {
        mode: "active",
        domain: domain.into(),
        is_ip_literal: true,
        entry: "literal".into(),
        query_types: Vec::new(),
        queries: vec![DnsQueryTrace {
            query_name: domain.into(),
            query_type: "IP".into(),
            elapsed_ms: 0,
            client: None,
            observed_at: None,
            final_response: None,
            nodes: vec![DnsTraceNode {
                id: "active-ip".into(),
                component: "client",
                title: "目标为 IP 地址，无需 DNS 解析".into(),
                status: "passed",
                provenance: Provenance::Measured,
                ambiguous: false,
                detail: format!("直接使用目标 IP `{domain}` 进入后续连接"),
                query_name: Some(domain.into()),
                query_type: None,
                rule: None,
                transport: None,
                response: None,
                evidence: vec![domain.into()],
                children: Vec::new(),
            }],
        }],
        comparisons: Vec::new(),
        findings: Vec::new(),
    };
    (report, ip.into_iter().collect())
}

async fn attach_core_log_collector(
    state: &AppState,
) -> (
    Option<sempre_core_control::Client>,
    HashSet<String>,
    Arc<Mutex<Vec<String>>>,
    Option<tokio::task::JoinHandle<sempre_core_control::DebugLogSession>>,
) {
    let core_client = crate::runtime_control_api::client(state).ok();
    let baseline: HashSet<String> = match core_client.as_ref() {
        Some(client) => client
            .connections()
            .await
            .map(|snap| snap.connections.into_iter().map(|c| c.id).collect())
            .unwrap_or_default(),
        None => HashSet::new(),
    };
    let log_buffer: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let mut debug_session = match core_client.as_ref() {
        Some(client) => client.debug_log_session().await.ok(),
        None => None,
    };
    let log_reader = debug_session.take().map(|mut sess| {
        let sink = Arc::clone(&log_buffer);
        tokio::spawn(async move {
            while let Ok(msg) = sess.stream.next_json().await {
                if let Some(payload) = msg.get("payload").and_then(Value::as_str) {
                    let mut guard = sink.lock().expect("log buffer");
                    if guard.len() < 800 {
                        guard.push(payload.to_owned());
                    }
                }
            }
            sess
        })
    });
    if log_reader.is_some() {
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    (core_client, baseline, log_buffer, log_reader)
}

async fn compute_active_findings(
    state: &AppState,
    domain: &str,
    chosen_entry: &str,
    queries: &[DnsQueryTrace],
    comparisons: &[super::model::DnsEntryComparisonRow],
    sb_correlations: &[(String, CorrelatedSingBoxDns)],
) -> Vec<super::model::DnsTraceFinding> {
    let openwrt = state.manager.store().layout().openwrt;
    let cap_status = if openwrt {
        state.manager.capture_live_status().await
    } else {
        Value::Null
    };
    let cap_settings = state.manager.capture_settings().ok();
    let resolv_conf = fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    analyze_dns_findings(&FindingInputs {
        openwrt,
        domain,
        entry: chosen_entry,
        dns_fallback: cap_status["dns_fallback"].as_bool() == Some(true),
        dns_fallback_reason: cap_status["dns_fallback_reason"].as_str().unwrap_or(""),
        front_dns_port: cap_settings.and_then(|c| c.front_dns_port),
        router_resolv_uses_dnsmasq: resolv_conf.contains("127.0.0.1"),
        queries,
        comparisons,
        singbox_correlations: sb_correlations,
    })
}

struct SingleQueryCtx<'a> {
    domain: &'a str,
    qtype: &'a str,
    chosen_entry: &'a str,
    custom_dns: &'a str,
    entries: &'a [DnsEntryOption],
    core_config: Option<&'a Value>,
    fakeip_ranges: &'a [IpNet],
    log_buffer: &'a Arc<Mutex<Vec<String>>>,
    core_client: Option<&'a sempre_core_control::Client>,
    baseline_conn_ids: &'a HashSet<String>,
}

async fn execute_single_qtype(
    state: &AppState,
    ctx: &SingleQueryCtx<'_>,
) -> (DnsQueryTrace, Vec<IpAddr>, Option<CorrelatedSingBoxDns>) {
    let openwrt = state.manager.store().layout().openwrt;
    let started_utc = Utc::now();
    let started = Instant::now();
    let log_start_idx = ctx.log_buffer.lock().expect("log buffer").len();
    let mut nodes = Vec::new();

    if openwrt && ctx.chosen_entry == "lan_chain" {
        nodes.push(build_active_capture_node(state, ctx.domain, ctx.qtype).await);
    }

    let probe_out = probe_entry_once(
        state,
        ctx.domain,
        ctx.qtype,
        ctx.chosen_entry,
        ctx.custom_dns,
        ctx.entries,
        ctx.fakeip_ranges,
    )
    .await;
    tokio::time::sleep(Duration::from_millis(140)).await;

    let new_lines: Vec<String> = ctx
        .log_buffer
        .lock()
        .expect("log buffer")
        .get(log_start_idx..)
        .unwrap_or(&[])
        .to_vec();
    let new_conns: Vec<Connection> = match ctx.core_client {
        Some(client) => client
            .connections()
            .await
            .map(|snap| {
                snap.connections
                    .into_iter()
                    .filter(|c| !ctx.baseline_conn_ids.contains(&c.id))
                    .collect()
            })
            .unwrap_or_default(),
        None => Vec::new(),
    };

    if openwrt && let Some(adg_node) = maybe_correlate_adguard(state, ctx, started_utc).await {
        nodes.push(adg_node);
    }

    let sb_corr = if new_lines.is_empty() {
        None
    } else {
        let corr = correlate_singbox_logs(
            ctx.domain,
            ctx.qtype,
            &new_lines,
            ctx.core_config,
            &new_conns,
            ctx.fakeip_ranges,
        );
        if let Some(sb_node) = corr.node.clone() {
            nodes.push(sb_node);
            if openwrt && corr.probed_local_upstream {
                nodes.push(build_dnsmasq_context_node(ctx.domain, ctx.qtype));
            }
        }
        Some(corr)
    };

    nodes.extend(probe_out.extra_nodes);
    nodes.push(probe_out.final_node);

    let total_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    (
        DnsQueryTrace {
            query_name: ctx.domain.into(),
            query_type: ctx.qtype.into(),
            elapsed_ms: total_ms,
            client: None,
            observed_at: Some(started_utc.to_rfc3339()),
            final_response: probe_out.response,
            nodes,
        },
        probe_out.ips,
        sb_corr,
    )
}

async fn build_active_capture_node(state: &AppState, domain: &str, qtype: &str) -> DnsTraceNode {
    let cap_status = state.manager.capture_live_status().await;
    let active_port = cap_status["dns_port"].as_u64().unwrap_or(1053);
    let fallback = cap_status["dns_fallback"].as_bool() == Some(true);
    DnsTraceNode {
        id: format!("act-cap-{qtype}"),
        component: "openwrt_capture",
        title: "OpenWrt DNS 接管 (nftables)".into(),
        status: if fallback { "warning" } else { "passed" },
        provenance: Provenance::RuleInferred,
        ambiguous: false,
        detail: format!(
            "模拟局域网客户端接管入口 → 转发至 127.0.0.1:{active_port}{}",
            if fallback {
                "（前置故障降级中）"
            } else {
                ""
            }
        ),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: Some(DnsTransportInfo {
            server: format!("127.0.0.1:{active_port}"),
            protocol: "udp".into(),
            outbound_tag: None,
            proxy_chain: Vec::new(),
        }),
        response: None,
        evidence: vec![format!(
            "kernel_nft_active={}; dns_port={active_port}",
            cap_status["kernel_nft_active"]
        )],
        children: Vec::new(),
    }
}

async fn maybe_correlate_adguard(
    state: &AppState,
    ctx: &SingleQueryCtx<'_>,
    started_utc: chrono::DateTime<Utc>,
) -> Option<DnsTraceNode> {
    let adg_port = ctx
        .entries
        .iter()
        .find(|e| e.id == "adguard")
        .and_then(|e| e.endpoint.rsplit_once(':')?.1.parse::<u16>().ok())?;
    let traversed = ctx.chosen_entry == "adguard"
        || (ctx.chosen_entry == "lan_chain"
            && ctx
                .entries
                .iter()
                .find(|e| e.id == "lan_chain")
                .is_some_and(|e| e.endpoint.ends_with(&format!(":{adg_port}"))));
    if !traversed {
        return None;
    }
    let adg_file = read_adguard_config();
    let yaml_str = adg_file.as_ref().map(|(_, y)| y.as_str());
    let names = filter_list_names(yaml_str);
    let (web_port, requires_auth) = get_adguard_auth_meta(yaml_str);
    let ql = fetch_querylog(state, web_port, requires_auth, Some(ctx.domain), 20).await;
    let spec = AdgCorrelateSpec {
        domain: ctx.domain,
        qtype: ctx.qtype,
        port: adg_port,
        started_at: started_utc,
        client_filter: None,
    };
    Some(correlate_adguard_node(&spec, &ql, &names, ctx.fakeip_ranges).0)
}

fn build_dnsmasq_context_node(domain: &str, qtype: &str) -> DnsTraceNode {
    let dhcp_txt = fs::read_to_string(DHCP_CONFIG).unwrap_or_default();
    let uci = parse_dnsmasq_uci(&dhcp_txt);
    let resolv_auto = read_resolv_auto();
    let leases = fs::read_to_string("/tmp/dhcp.leases").unwrap_or_default();
    let hosts = fs::read_to_string("/etc/hosts").unwrap_or_default();
    let pctx = PreviewContext {
        openwrt: true,
        entry: "dnsmasq",
        custom_dns: "",
        system_nameserver: None,
        capture: None,
        dns_fallback: false,
        active_dns_port: 0,
        core_dns_port: 1053,
        client_mac: None,
        adguard_yaml: None,
        dnsmasq_port: uci.port,
        dnsmasq_servers: &uci.servers,
        resolv_auto_servers: &resolv_auto,
        dhcp_leases: &leases,
        etc_hosts: &hosts,
        core_config: None,
        frontend_steps: None,
    };
    preview_dnsmasq(domain, qtype, &pctx)
}
