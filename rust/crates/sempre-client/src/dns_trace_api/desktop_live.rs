//! Desktop (`macOS`, `Windows`, `Linux`) structured frontend DNS step rendering,
//! zero-overhead real-time query stream capture, and OS system DNS takeover canary verification.
use std::{
    collections::HashSet,
    net::IpAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{TimeZone, Utc};
use ipnet::IpNet;
use sempre_core_control::Connection;
use sempre_dns::{DnsQueryEvent, FrontendDnsEvent, probe_dns_detailed};
use serde_json::{Value, json};

use super::{
    live_capture::{LiveCaptureInput, emit_encrypted_bypass_findings},
    model::{
        DnsAnswerItem, DnsQueryTrace, DnsResponseInfo, DnsRuleHit, DnsTraceNode, DnsTransportInfo,
        Provenance, is_fake_ip,
    },
    singbox_log::correlate_singbox_logs,
    system_resolver::load_active_core_json,
};
use crate::{
    api::AppState, capture_api::resolve_core_dns_port,
    network_topology_api::TakeoverVerificationRecord,
};

pub(crate) fn build_measured_frontend_children(
    qtype: &str,
    prefix: &str,
    events: &[FrontendDnsEvent],
    fakeip_ranges: &[IpNet],
) -> Vec<DnsTraceNode> {
    events
        .iter()
        .enumerate()
        .map(|(idx, ev)| map_frontend_step(qtype, prefix, idx, ev, fakeip_ranges))
        .collect()
}

fn map_frontend_step(
    qtype: &str,
    prefix: &str,
    idx: usize,
    ev: &FrontendDnsEvent,
    fakeip_ranges: &[IpNet],
) -> DnsTraceNode {
    if ev.kind == "upstream_exchange" {
        let answers = parse_string_answers(qtype, &ev.answers, fakeip_ranges);
        let ok = ev.matched != Some(false);
        return DnsTraceNode {
            id: format!("{prefix}-{qtype}-ex-{idx}"),
            component: "sempre_frontend",
            title: format!("#{:02} 上游请求 → {}", idx + 1, ev.upstream),
            status: if ok { "passed" } else { "failed" },
            provenance: Provenance::Measured,
            ambiguous: false,
            detail: format!("{} ({} ms)", ev.action, ev.elapsed_ms),
            query_name: None,
            query_type: Some(qtype.into()),
            rule: None,
            transport: Some(DnsTransportInfo {
                server: ev.upstream.clone(),
                protocol: if ev.upstream.starts_with("https://") {
                    "doh".into()
                } else if ev.upstream.starts_with("tls://") {
                    "dot".into()
                } else {
                    "dns".into()
                },
                outbound_tag: None,
                proxy_chain: Vec::new(),
            }),
            response: Some(DnsResponseInfo {
                rcode: ev.rcode.clone(),
                answers,
                elapsed_ms: ev.elapsed_ms,
            }),
            evidence: ev.answers.clone(),
            children: Vec::new(),
        };
    }

    let status = match ev.matched {
        Some(true) => "passed",
        Some(false) => "skipped",
        None => "info",
    };
    let detail = match ev.matched {
        Some(true) => format!("命中 → {}", ev.action),
        Some(false) => format!("未命中 → {}", ev.action),
        None => ev.action.clone(),
    };
    DnsTraceNode {
        id: format!("{prefix}-{qtype}-step-{idx}"),
        component: "sempre_frontend",
        title: format!("#{:02} {}", idx + 1, ev.expression),
        status,
        provenance: Provenance::Measured,
        ambiguous: false,
        detail: detail.clone(),
        query_name: None,
        query_type: Some(qtype.into()),
        rule: Some(DnsRuleHit {
            source: "sempre_frontend".into(),
            expression: ev.expression.clone(),
            matched: ev.matched,
            action: detail,
        }),
        transport: None,
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }
}

pub(crate) async fn run_desktop_live_capture<F>(
    state: &AppState,
    input: &LiveCaptureInput,
    mut send_event: F,
) where
    F: FnMut(&'static str, Value) + Send,
{
    let duration = input.duration_secs.clamp(5, 60);
    let started_at = Utc::now();
    let mut rx = state.manager.subscribe_live_dns_queries();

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
                    let mut g = sink.lock().expect("desktop live log buffer");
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

    let domain_filter = input.domain_filter.trim().to_ascii_lowercase();
    let client_filter = input.client_ip.trim().to_owned();
    let fakeip_ranges = state.manager.runtime_fakeip_ranges().unwrap_or_default();
    let core_config = load_active_core_json(state);
    let mut seen_bypass = HashSet::new();
    let mut captured_count = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(duration);

    while tokio::time::Instant::now() < deadline {
        tokio::select! {
            res = tokio::time::timeout_at(deadline, rx.recv()) => {
                let Ok(Ok(ev)) = res else { continue };
                if !matches_desktop_filter(&ev, &client_filter, &domain_filter) {
                    continue;
                }
                let conns = fetch_connections(core_client.as_ref()).await;
                emit_encrypted_bypass_findings(&conns, &client_filter, &mut seen_bypass, &mut send_event);
                if ev.decision == "core" {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                }
                let lines = log_buffer.lock().expect("desktop live log buffer").clone();
                let trace = build_desktop_live_trace(
                    captured_count,
                    &ev,
                    &lines,
                    core_config.as_ref(),
                    &conns,
                    &fakeip_ranges,
                );
                captured_count += 1;
                send_event("live-query", serde_json::to_value(trace).unwrap_or(Value::Null));
            }
            () = tokio::time::sleep(Duration::from_millis(1200)) => {
                let conns = fetch_connections(core_client.as_ref()).await;
                emit_encrypted_bypass_findings(&conns, &client_filter, &mut seen_bypass, &mut send_event);
            }
        }
    }

    if let Some(task) = log_task {
        task.abort();
    }
    send_event(
        "live-completed",
        json!({
            "captured_queries": captured_count,
            "nft_redirected_packets_delta": Value::Null,
        }),
    );
}

fn matches_desktop_filter(ev: &DnsQueryEvent, client_filter: &str, domain_filter: &str) -> bool {
    let qname = ev.name.trim_end_matches('.').to_ascii_lowercase();
    if qname.is_empty()
        || qname.ends_with(".sempre-verify.alt")
        || qname.ends_with("sempre-probe.alt")
    {
        return false;
    }
    if !client_filter.is_empty() && !ev.client.starts_with(client_filter) {
        return false;
    }
    if !domain_filter.is_empty() && !qname.contains(domain_filter) {
        return false;
    }
    true
}

fn build_desktop_live_trace(
    idx: usize,
    ev: &DnsQueryEvent,
    lines_snapshot: &[String],
    core_config: Option<&Value>,
    conns: &[Connection],
    fakeip_ranges: &[IpNet],
) -> DnsQueryTrace {
    let qname = ev.name.trim_end_matches('.').to_owned();
    let qtype = ev.record_type.clone();
    let answers = parse_string_answers(&qtype, &ev.answers, fakeip_ranges);
    let rcode = if ev.decision == "reject" {
        "NXDOMAIN"
    } else if ev.error.is_empty() {
        "NOERROR"
    } else {
        "SERVFAIL"
    };
    let resp = DnsResponseInfo {
        rcode: rcode.into(),
        answers,
        elapsed_ms: ev.latency_ms,
    };
    let fe_children = build_measured_frontend_children(
        &qtype,
        &format!("desk-live-{idx}"),
        &ev.events,
        fakeip_ranges,
    );
    let mut nodes = vec![DnsTraceNode {
        id: format!("desk-fe-{idx}"),
        component: "sempre_frontend",
        title: format!("Sempre 前置 DNS · 实时命中 ({})", ev.decision),
        status: if ev.error.is_empty() {
            "passed"
        } else {
            "failed"
        },
        provenance: Provenance::Measured,
        ambiguous: false,
        detail: format!(
            "客户端 `{}` → 决策 `{}` ({}) → 上游 `{}`",
            ev.client, ev.decision, ev.detail, ev.upstream
        ),
        query_name: Some(qname.clone()),
        query_type: Some(qtype.clone()),
        rule: None,
        transport: (!ev.upstream.is_empty()).then(|| DnsTransportInfo {
            server: ev.upstream.clone(),
            protocol: "dns".into(),
            outbound_tag: None,
            proxy_chain: Vec::new(),
        }),
        response: Some(resp.clone()),
        evidence: Vec::new(),
        children: fe_children,
    }];

    if ev.decision == "core" {
        let sb = correlate_singbox_logs(
            &qname,
            &qtype,
            lines_snapshot,
            core_config,
            conns,
            fakeip_ranges,
        );
        if let Some(sb_node) = sb.node {
            nodes.push(sb_node);
        }
    }

    let observed_at = Utc
        .timestamp_millis_opt(ev.time)
        .single()
        .unwrap_or_else(Utc::now)
        .to_rfc3339();

    DnsQueryTrace {
        query_name: qname,
        query_type: qtype,
        elapsed_ms: ev.latency_ms,
        client: Some(ev.client.clone()),
        observed_at: Some(observed_at),
        final_response: Some(resp),
        nodes,
    }
}

async fn fetch_connections(client: Option<&sempre_core_control::Client>) -> Vec<Connection> {
    match client {
        Some(c) => c
            .connections()
            .await
            .map(|s| s.connections)
            .unwrap_or_default(),
        None => Vec::new(),
    }
}

fn parse_string_answers(
    default_qtype: &str,
    raw_answers: &[String],
    fakeip_ranges: &[IpNet],
) -> Vec<DnsAnswerItem> {
    raw_answers
        .iter()
        .map(|item| {
            let val = item
                .split_whitespace()
                .last()
                .unwrap_or(item)
                .trim_end_matches('.');
            let parsed_ip = val.parse::<IpAddr>().ok();
            let rtype = match parsed_ip {
                Some(IpAddr::V4(_)) => "A",
                Some(IpAddr::V6(_)) => "AAAA",
                None => default_qtype,
            };
            DnsAnswerItem {
                record_type: rtype.into(),
                value: val.to_owned(),
                ttl: None,
                is_fake_ip: parsed_ip.is_some_and(|ip| is_fake_ip(ip, fakeip_ranges)),
            }
        })
        .collect()
}

pub(crate) async fn verify_system_takeover(state: &AppState) -> Value {
    let checked_at = Utc::now().to_rfc3339();
    let token = &uuid::Uuid::new_v4().simple().to_string()[..10];
    if state.manager.store().layout().openwrt {
        return verify_openwrt_takeover(state, token, checked_at).await;
    }

    let canary = format!("canary-{token}.sempre-verify.alt");
    let mut rx = state.manager.subscribe_live_dns_queries();
    let t0 = Instant::now();
    let lookup_fut = tokio::time::timeout(
        Duration::from_millis(1800),
        tokio::net::lookup_host((canary.as_str(), 80)),
    );
    let recv_fut = async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while let Ok(Ok(ev)) = tokio::time::timeout_at(deadline, rx.recv()).await {
            if ev.name.trim_end_matches('.').eq_ignore_ascii_case(&canary) {
                return Some(ev);
            }
        }
        None
    };
    let (_, matched) = tokio::join!(lookup_fut, recv_fut);
    let elapsed_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
    let verified = matched.is_some();
    let detail = if let Some(ev) = matched {
        format!(
            "系统 getaddrinfo 探针 `{canary}` 已被 Sempre 前置 DNS 实测截获（来源 `{}`，耗时 {elapsed_ms} ms）",
            ev.client
        )
    } else {
        format!(
            "系统 getaddrinfo 探针 `{canary}` 未在 2s 内到达 Sempre 前置 DNS，请检查前置开关或系统 DNS 设置"
        )
    };
    *state
        .takeover_verification
        .lock()
        .expect("takeover verification lock") = Some(TakeoverVerificationRecord {
        verified,
        detail: detail.clone(),
        checked_at: checked_at.clone(),
    });
    json!({
        "verified": verified,
        "canary": canary,
        "elapsed_ms": elapsed_ms,
        "checked_at": checked_at,
        "detail": detail,
    })
}

async fn verify_openwrt_takeover(state: &AppState, token: &str, checked_at: String) -> Value {
    let canary = format!("canary-{token}.sempre-probe.alt");
    let cap_status = state.manager.capture_live_status().await;
    let nft_active = cap_status["active"].as_bool() == Some(true);
    let core_port = resolve_core_dns_port(state, &cap_status);
    let active_port = cap_status["dns_port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .unwrap_or(core_port);
    let endpoint = format!("127.0.0.1:{active_port}");
    let t0 = Instant::now();
    let probe_res = probe_dns_detailed(&endpoint, &canary, "A").await;
    let elapsed_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
    let verified = nft_active && probe_res.is_ok();
    let detail = match (nft_active, probe_res) {
        (true, Ok(ex)) => format!(
            "nftables 规则已加载，接管目标 `{endpoint}` 实测响应 `{}` ({elapsed_ms} ms)",
            ex.rcode_name
        ),
        (false, _) => "nftables 透明接管表当前未处于活动状态".into(),
        (true, Err(err)) => format!("nftables 已加载，但接管目标 `{endpoint}` 探测失败：{err}"),
    };
    *state
        .takeover_verification
        .lock()
        .expect("takeover verification lock") = Some(TakeoverVerificationRecord {
        verified,
        detail: detail.clone(),
        checked_at: checked_at.clone(),
    });
    json!({
        "verified": verified,
        "canary": canary,
        "elapsed_ms": elapsed_ms,
        "checked_at": checked_at,
        "detail": detail,
    })
}
