//! `OpenWrt` real-time LAN client DNS trace (`SSE`): observes live device queries across
//! `nftables`, `AdGuard Home QueryLog`, `sing-box` debug logs, encrypted DNS bypass, and optional `dnsmasq`.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::{DateTime, Utc};
use ipnet::IpNet;
use sempre_core_control::Connection;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    adguard_log::{build_correlated_adg_node, filter_list_names, parse_querylog_entry},
    desktop_live::run_desktop_live_capture,
    live_dnsmasq::{DnsmasqLogGuard, check_dnsmasq_logread, read_nft_dns_packets},
    model::{DnsQueryTrace, DnsResponseInfo, DnsTraceFinding, DnsTraceNode, Provenance},
    singbox_live::{
        DirectSingBoxQuery, extract_direct_singbox_queries, is_known_encrypted_dns_destination,
    },
    singbox_log::correlate_singbox_logs,
    system_resolver::load_active_core_json,
};
use crate::{
    api::AppState,
    capture_api::{
        adguard_auth::fetch_querylog, get_adguard_auth_meta, read_adguard_config,
        resolve_core_dns_port,
    },
};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct LiveCaptureInput {
    pub client_ip: String,
    pub domain_filter: String,
    pub duration_secs: u64,
    pub capture_dnsmasq_log: bool,
}

pub(crate) async fn run_live_capture<F>(
    state: &AppState,
    input: &LiveCaptureInput,
    mut send_event: F,
) where
    F: FnMut(&'static str, Value) + Send,
{
    if !state.manager.store().layout().openwrt {
        run_desktop_live_capture(state, input, send_event).await;
        return;
    }
    let duration = input.duration_secs.clamp(5, 60);
    let started_at = Utc::now();
    let layout = state.manager.store().layout();
    let run_dir = layout
        .daemon_control
        .parent()
        .unwrap_or(&layout.home)
        .to_path_buf();
    let mut dnsmasq_guard =
        DnsmasqLogGuard::acquire(&run_dir, input.capture_dnsmasq_log && layout.openwrt).await;
    if let Some(warn) = dnsmasq_guard.warning.as_ref() {
        send_event(
            "live-finding",
            serde_json::to_value(DnsTraceFinding {
                code: "dnsmasq_temp_log_unavailable",
                severity: "warning",
                title: "dnsmasq 临时查询日志未启用".into(),
                detail: warn.clone(),
                evidence: Vec::new(),
            })
            .unwrap_or(Value::Null),
        );
    }

    let nft_before = read_nft_dns_packets().await;
    let core_client = crate::runtime_control_api::client(state).ok();
    let log_buffer: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let mut debug_sess = match core_client.as_ref() {
        Some(client) => client.debug_log_session().await.ok(),
        None => None,
    };
    let log_task = debug_sess.take().map(|mut sess| {
        let sink = Arc::clone(&log_buffer);
        tokio::spawn(async move {
            while let Ok(msg) = sess.stream.next_json().await {
                if let Some(payload) = msg.get("payload").and_then(Value::as_str) {
                    let mut g = sink.lock().expect("live log buffer");
                    if g.len() < 2000 {
                        g.push(payload.to_owned());
                    }
                }
            }
            sess
        })
    });

    send_event(
        "live-started",
        json!({
            "started_at": started_at.to_rfc3339(),
            "duration_secs": duration,
            "client_ip": input.client_ip.trim(),
            "domain_filter": input.domain_filter.trim(),
        }),
    );

    let mut env = LiveLoopEnv::new(state, input, started_at, log_buffer).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(duration);
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(750)).await;
        poll_live_tick(state, core_client.as_ref(), &mut env, &mut send_event).await;
    }

    if let Some(task) = log_task {
        task.abort();
    }
    dnsmasq_guard.release().await;
    let nft_after = read_nft_dns_packets().await;
    send_event(
        "live-completed",
        json!({
            "captured_queries": env.captured_count,
            "nft_redirected_packets_delta": nft_after.zip(nft_before).map(|(a, b)| a.saturating_sub(b)),
        }),
    );
}

#[allow(clippy::struct_excessive_bools)]
struct LiveLoopEnv {
    client_filter: String,
    domain_filter: String,
    capture_dnsmasq_log: bool,
    started_at: DateTime<Utc>,
    fakeip_ranges: Vec<IpNet>,
    core_config: Option<Value>,
    filter_names: HashMap<i64, String>,
    use_adguard_primary: bool,
    dns_fallback: bool,
    web_port: u16,
    requires_auth: bool,
    adg_dns_port: u16,
    core_dns_port: u16,
    log_buffer: Arc<Mutex<Vec<String>>>,
    seen_adg: HashSet<String>,
    seen_sb_ctx: HashSet<String>,
    seen_bypass_conns: HashSet<String>,
    captured_count: usize,
}

impl LiveLoopEnv {
    async fn new(
        state: &AppState,
        input: &LiveCaptureInput,
        started_at: DateTime<Utc>,
        log_buffer: Arc<Mutex<Vec<String>>>,
    ) -> Self {
        let cap_status = state.manager.capture_live_status().await;
        let dns_fallback = cap_status["dns_fallback"].as_bool() == Some(true);
        let core_dns_port = resolve_core_dns_port(state, &cap_status);
        let has_front = state
            .manager
            .capture_settings()
            .ok()
            .and_then(|c| c.front_dns_port)
            .is_some();
        let adg_file = read_adguard_config();
        let adg_yaml = adg_file.as_ref().map(|(_, y)| y.as_str());
        let (web_port, requires_auth) = get_adguard_auth_meta(adg_yaml);
        let adg_dns_port = adg_yaml
            .and_then(|y| serde_yaml::from_str::<Value>(y).ok())
            .and_then(|v| v["dns"]["port"].as_u64())
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(5553);
        Self {
            client_filter: input.client_ip.trim().to_owned(),
            domain_filter: input.domain_filter.trim().to_ascii_lowercase(),
            capture_dnsmasq_log: input.capture_dnsmasq_log,
            started_at,
            fakeip_ranges: state.manager.runtime_fakeip_ranges().unwrap_or_default(),
            core_config: load_active_core_json(state),
            filter_names: filter_list_names(adg_yaml),
            use_adguard_primary: has_front && !dns_fallback && adg_file.is_some(),
            dns_fallback,
            web_port,
            requires_auth,
            adg_dns_port,
            core_dns_port,
            log_buffer,
            seen_adg: HashSet::new(),
            seen_sb_ctx: HashSet::new(),
            seen_bypass_conns: HashSet::new(),
            captured_count: 0,
        }
    }
}

async fn poll_live_tick<F>(
    state: &AppState,
    core_client: Option<&sempre_core_control::Client>,
    env: &mut LiveLoopEnv,
    send_event: &mut F,
) where
    F: FnMut(&'static str, Value) + Send,
{
    let conns: Vec<Connection> = match core_client {
        Some(c) => c
            .connections()
            .await
            .map(|s| s.connections)
            .unwrap_or_default(),
        None => Vec::new(),
    };
    emit_encrypted_bypass_findings(
        &conns,
        &env.client_filter,
        &mut env.seen_bypass_conns,
        send_event,
    );

    if env.use_adguard_primary {
        let search = (!env.domain_filter.is_empty()).then_some(env.domain_filter.as_str());
        if let crate::capture_api::adguard_auth::AdGuardQueryLogResult::Entries(items) =
            fetch_querylog(state, env.web_port, env.requires_auth, search, 35).await
        {
            for raw in items.iter().rev() {
                let Some(entry) = parse_querylog_entry(raw, &env.fakeip_ranges) else {
                    continue;
                };
                if !matches_live_filters(&entry, env) {
                    continue;
                }
                let key = format!(
                    "{}|{}|{}|{}",
                    entry.time_rfc3339, entry.client, entry.qname, entry.qtype
                );
                if !env.seen_adg.insert(key) {
                    continue;
                }
                let trace = build_live_query_trace(&entry, &conns, env).await;
                env.captured_count += 1;
                send_event(
                    "live-query",
                    serde_json::to_value(trace).unwrap_or(Value::Null),
                );
            }
            return;
        }
    }

    poll_direct_singbox_queries(&conns, env, send_event).await;
}

async fn poll_direct_singbox_queries<F>(
    conns: &[Connection],
    env: &mut LiveLoopEnv,
    send_event: &mut F,
) where
    F: FnMut(&'static str, Value) + Send,
{
    let lines_snapshot = env.log_buffer.lock().expect("live log buffer").clone();
    for item in extract_direct_singbox_queries(&lines_snapshot, &env.fakeip_ranges) {
        if !env.client_filter.is_empty() && item.client != env.client_filter {
            continue;
        }
        if !env.domain_filter.is_empty() && !item.qname.contains(&env.domain_filter) {
            continue;
        }
        if !env.seen_sb_ctx.insert(item.ctx_id.clone()) {
            continue;
        }
        let trace = build_direct_singbox_trace(&item, &lines_snapshot, conns, env).await;
        env.captured_count += 1;
        send_event(
            "live-query",
            serde_json::to_value(trace).unwrap_or(Value::Null),
        );
    }
}

async fn build_direct_singbox_trace(
    item: &DirectSingBoxQuery,
    lines_snapshot: &[String],
    conns: &[Connection],
    env: &LiveLoopEnv,
) -> DnsQueryTrace {
    let cap_detail = if env.dns_fallback {
        format!(
            "前置故障降级中：客户端 `{}` → sing-box (:{})",
            item.client, env.core_dns_port
        )
    } else {
        format!(
            "客户端 `{}` → sing-box (:{})",
            item.client, env.core_dns_port
        )
    };
    let mut nodes = vec![DnsTraceNode {
        id: format!("live-cap-sb-{}", item.ctx_id),
        component: "openwrt_capture",
        title: "LAN 客户端请求已进入 sing-box DNS".into(),
        status: if env.dns_fallback {
            "warning"
        } else {
            "passed"
        },
        provenance: Provenance::LogCorrelated,
        ambiguous: false,
        detail: cap_detail,
        query_name: Some(item.qname.clone()),
        query_type: Some(item.qtype.clone()),
        rule: None,
        transport: None,
        response: None,
        evidence: vec![format!("ctx_id={}; client={}", item.ctx_id, item.client)],
        children: Vec::new(),
    }];
    let sb = correlate_singbox_logs(
        &item.qname,
        &item.qtype,
        lines_snapshot,
        env.core_config.as_ref(),
        conns,
        &env.fakeip_ranges,
    );
    if let Some(sb_node) = sb.node {
        nodes.push(sb_node);
    }
    if env.capture_dnsmasq_log
        && sb.probed_local_upstream
        && let Some(dm_node) = check_dnsmasq_logread(&item.qname, &item.qtype).await
    {
        nodes.push(dm_node);
    }
    DnsQueryTrace {
        query_name: item.qname.clone(),
        query_type: item.qtype.clone(),
        elapsed_ms: item.elapsed_ms,
        client: Some(item.client.clone()),
        observed_at: Some(Utc::now().to_rfc3339()),
        final_response: Some(DnsResponseInfo {
            rcode: item.rcode.clone(),
            answers: item.answers.clone(),
            elapsed_ms: item.elapsed_ms,
        }),
        nodes,
    }
}

fn matches_live_filters(
    entry: &super::adguard_log::MatchedAdGuardEntry,
    env: &LiveLoopEnv,
) -> bool {
    if entry.qname.ends_with("sempre-probe.alt") {
        return false;
    }
    if !env.client_filter.is_empty() && entry.client != env.client_filter {
        return false;
    }
    if !env.domain_filter.is_empty() && !entry.qname.contains(&env.domain_filter) {
        return false;
    }
    if let Ok(ts) = DateTime::parse_from_rfc3339(&entry.time_rfc3339)
        && ts.with_timezone(&Utc) < env.started_at
    {
        return false;
    }
    true
}

async fn build_live_query_trace(
    entry: &super::adguard_log::MatchedAdGuardEntry,
    conns: &[Connection],
    env: &LiveLoopEnv,
) -> DnsQueryTrace {
    let lines_snapshot = env.log_buffer.lock().expect("live log buffer").clone();
    let mut nodes = vec![
        DnsTraceNode {
            id: format!("live-cap-{}", env.captured_count),
            component: "openwrt_capture",
            title: "LAN 客户端请求已进入前置 DNS".into(),
            status: "passed",
            provenance: Provenance::LogCorrelated,
            ambiguous: false,
            detail: format!(
                "客户端 `{}` → AdGuard Home (:{})",
                entry.client, env.adg_dns_port
            ),
            query_name: Some(entry.qname.clone()),
            query_type: Some(entry.qtype.clone()),
            rule: None,
            transport: None,
            response: None,
            evidence: vec![format!("client={}", entry.client)],
            children: Vec::new(),
        },
        build_correlated_adg_node(
            &entry.qname,
            &entry.qtype,
            env.adg_dns_port,
            entry,
            false,
            &env.filter_names,
        ),
    ];

    if !entry.cached && !entry.reason.starts_with("Filtered") {
        let sb = correlate_singbox_logs(
            &entry.qname,
            &entry.qtype,
            &lines_snapshot,
            env.core_config.as_ref(),
            conns,
            &env.fakeip_ranges,
        );
        if let Some(sb_node) = sb.node {
            nodes.push(sb_node);
        }
        if env.capture_dnsmasq_log
            && let Some(dm_node) = check_dnsmasq_logread(&entry.qname, &entry.qtype).await
        {
            nodes.push(dm_node);
        }
    }

    DnsQueryTrace {
        query_name: entry.qname.clone(),
        query_type: entry.qtype.clone(),
        elapsed_ms: entry.elapsed_ms,
        client: Some(entry.client.clone()),
        observed_at: Some(entry.time_rfc3339.clone()),
        final_response: Some(DnsResponseInfo {
            rcode: entry.rcode.clone(),
            answers: entry.answers.clone(),
            elapsed_ms: entry.elapsed_ms,
        }),
        nodes,
    }
}

pub(super) fn emit_encrypted_bypass_findings<F>(
    conns: &[Connection],
    client_filter: &str,
    seen_bypass_conns: &mut HashSet<String>,
    send_event: &mut F,
) where
    F: FnMut(&'static str, Value) + Send,
{
    for conn in conns {
        if seen_bypass_conns.contains(&conn.id) {
            continue;
        }
        if !client_filter.is_empty() && conn.metadata.source_ip != client_filter {
            continue;
        }
        if is_known_encrypted_dns_destination(
            &conn.metadata.host,
            &conn.metadata.destination_ip,
            &conn.metadata.destination_port,
        ) {
            seen_bypass_conns.insert(conn.id.clone());
            let target_label = if conn.metadata.host.is_empty() {
                &conn.metadata.destination_ip
            } else {
                &conn.metadata.host
            };
            let finding = DnsTraceFinding {
                code: "client_encrypted_dns_bypass",
                severity: "warning",
                title: "检测到客户端发起加密 DNS (DoH/DoT)，绕过了路由器 53 端口 DNS 接管".into(),
                detail: format!(
                    "客户端 `{}` 直接连接了加密 DNS `{}:{}`（通过策略 `{}`），此类流量不经过 AdGuard Home 或 53 端口劫持。建议关闭客户端浏览器「安全 DNS」或系统加密 DNS。",
                    conn.metadata.source_ip,
                    target_label,
                    conn.metadata.destination_port,
                    conn.chains.join(" → ")
                ),
                evidence: vec![format!(
                    "src={}:{} -> dst={}:{} ({})",
                    conn.metadata.source_ip,
                    conn.metadata.source_port,
                    conn.metadata.destination_ip,
                    conn.metadata.destination_port,
                    conn.metadata.host
                )],
            };
            send_event(
                "live-finding",
                serde_json::to_value(finding).unwrap_or(Value::Null),
            );
        }
    }
}
