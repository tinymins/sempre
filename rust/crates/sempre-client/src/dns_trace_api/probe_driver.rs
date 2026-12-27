//! Low-level single-entry DNS probes and multi-entry comparison runner.
use std::{
    fs,
    net::IpAddr,
    time::{Duration, Instant},
};

use ipnet::IpNet;
use sempre_dns::{ParsedDnsAnswer, probe_dns_detailed};
use serde_json::Value;

use super::model::{
    DnsAnswerItem, DnsEntryComparisonRow, DnsEntryOption, DnsResponseInfo, DnsTraceNode,
    DnsTransportInfo, Provenance, is_fake_ip, map_parsed_answers,
};
use crate::api::AppState;

pub(super) struct ProbeOutcome {
    pub extra_nodes: Vec<DnsTraceNode>,
    pub final_node: DnsTraceNode,
    pub response: Option<DnsResponseInfo>,
    pub ips: Vec<IpAddr>,
}

pub(super) async fn probe_entry_once(
    state: &AppState,
    domain: &str,
    qtype: &str,
    entry: &str,
    custom_dns: &str,
    entries: &[DnsEntryOption],
    fakeip_ranges: &[IpNet],
) -> ProbeOutcome {
    if entry == "sempre_frontend"
        && let Some(fe) = state.manager.dns_diagnostic_handle().await
    {
        return probe_frontend_resolver(&fe, domain, qtype, fakeip_ranges).await;
    }
    if entry == "core"
        && !state.manager.store().layout().openwrt
        && let Ok(client) = crate::runtime_control_api::client(state)
    {
        return probe_core_clash_api(&client, domain, qtype, fakeip_ranges).await;
    }
    if entry == "system" {
        return probe_os_system_dns(domain, qtype, fakeip_ranges).await;
    }

    let endpoint = if entry == "custom" {
        normalize_custom_endpoint(custom_dns)
    } else {
        entries
            .iter()
            .find(|e| e.id == entry)
            .map_or_else(|| "127.0.0.1:53".into(), |e| e.endpoint.clone())
    };
    match probe_dns_detailed(&endpoint, domain, qtype).await {
        Ok(ex) => {
            let answers = map_parsed_answers(&ex.answers, fakeip_ranges);
            let resp = DnsResponseInfo {
                rcode: ex.rcode_name.into(),
                answers,
                elapsed_ms: ex.elapsed_ms,
            };
            ProbeOutcome {
                extra_nodes: Vec::new(),
                final_node: final_answer_node(domain, qtype, &endpoint, &resp),
                response: Some(resp),
                ips: ex.addresses,
            }
        }
        Err(err) => failed_probe_outcome(domain, qtype, &endpoint, &err.to_string()),
    }
}

async fn probe_frontend_resolver(
    fe: &sempre_dns::DnsDiagnosticHandle,
    domain: &str,
    qtype: &str,
    fakeip_ranges: &[IpNet],
) -> ProbeOutcome {
    match fe.resolve_with_progress(domain, qtype, |_| {}).await {
        Ok(res) => {
            let answers = map_parsed_answers(&res.answers, fakeip_ranges);
            let resp = DnsResponseInfo {
                rcode: res.rcode_name.into(),
                answers,
                elapsed_ms: res.elapsed_ms,
            };
            let fe_node = DnsTraceNode {
                id: format!("fe-meas-{qtype}"),
                component: "sempre_frontend",
                title: "Sempre 前置 DNS · 实测执行".into(),
                status: if res.response_code == 0 {
                    "passed"
                } else {
                    "warning"
                },
                provenance: Provenance::Measured,
                ambiguous: false,
                detail: format!("决策 `{}` → 上游 `{}`", res.detail, res.upstream),
                query_name: Some(domain.into()),
                query_type: Some(qtype.into()),
                rule: None,
                transport: Some(DnsTransportInfo {
                    server: res.upstream,
                    protocol: "dns".into(),
                    outbound_tag: None,
                    proxy_chain: Vec::new(),
                }),
                response: Some(resp.clone()),
                evidence: res.steps,
                children: Vec::new(),
            };
            ProbeOutcome {
                extra_nodes: vec![fe_node],
                final_node: final_answer_node(domain, qtype, "Sempre 前置 DNS", &resp),
                response: Some(resp),
                ips: res.addresses,
            }
        }
        Err(err) => failed_probe_outcome(domain, qtype, "sempre_frontend", &err.to_string()),
    }
}

async fn probe_core_clash_api(
    client: &sempre_core_control::Client,
    domain: &str,
    qtype: &str,
    fakeip_ranges: &[IpNet],
) -> ProbeOutcome {
    let t0 = Instant::now();
    match client.dns_query(domain, qtype).await {
        Ok(val) => {
            let elapsed_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
            let status_code = u8::try_from(val["Status"].as_u64().unwrap_or(0)).unwrap_or(0);
            let rcode = sempre_dns::rcode_name(status_code).to_owned();
            let (answers, ips) = parse_doh_json_answers(&val, fakeip_ranges);
            let resp = DnsResponseInfo {
                rcode,
                answers,
                elapsed_ms,
            };
            ProbeOutcome {
                extra_nodes: Vec::new(),
                final_node: final_answer_node(domain, qtype, "受管核心 /dns/query", &resp),
                response: Some(resp),
                ips,
            }
        }
        Err(err) => failed_probe_outcome(domain, qtype, "core:/dns/query", &err.to_string()),
    }
}

async fn probe_os_system_dns(domain: &str, qtype: &str, fakeip_ranges: &[IpNet]) -> ProbeOutcome {
    let t0 = Instant::now();
    match tokio::time::timeout(Duration::from_secs(5), tokio::net::lookup_host((domain, 0))).await {
        Ok(Ok(iter)) => {
            let elapsed_ms = u64::try_from(t0.elapsed().as_millis()).unwrap_or(u64::MAX);
            let mut ips = Vec::new();
            for addr in iter.map(|s| s.ip()) {
                let matches_family = (qtype == "A" && addr.is_ipv4())
                    || (qtype == "AAAA" && addr.is_ipv6())
                    || (qtype != "A" && qtype != "AAAA");
                if matches_family && !ips.contains(&addr) {
                    ips.push(addr);
                }
            }
            let answers = ips
                .iter()
                .map(|ip| DnsAnswerItem {
                    record_type: if ip.is_ipv4() { "A" } else { "AAAA" }.into(),
                    value: ip.to_string(),
                    ttl: None,
                    is_fake_ip: is_fake_ip(*ip, fakeip_ranges),
                })
                .collect();
            let resp = DnsResponseInfo {
                rcode: "NOERROR".into(),
                answers,
                elapsed_ms,
            };
            ProbeOutcome {
                extra_nodes: Vec::new(),
                final_node: final_answer_node(domain, qtype, "系统解析器 (OS)", &resp),
                response: Some(resp),
                ips,
            }
        }
        Ok(Err(err)) => failed_probe_outcome(domain, qtype, "system", &err.to_string()),
        Err(_) => failed_probe_outcome(domain, qtype, "system", "System DNS timed out"),
    }
}

pub(super) async fn run_comparisons(
    state: &AppState,
    domain: &str,
    qtype: &str,
    entries: &[DnsEntryOption],
    fakeip_ranges: &[IpNet],
) -> Vec<DnsEntryComparisonRow> {
    let mut rows = Vec::new();
    for opt in entries
        .iter()
        .filter(|e| e.id != "custom" && e.id != "lan_chain")
    {
        let out = probe_entry_once(state, domain, qtype, &opt.id, "", entries, fakeip_ranges).await;
        if let Some(resp) = out.response {
            let ok = resp.rcode == "NOERROR" || resp.rcode == "NXDOMAIN";
            rows.push(DnsEntryComparisonRow {
                entry_id: opt.id.clone(),
                label: opt.label.clone(),
                endpoint: opt.endpoint.clone(),
                query_type: qtype.into(),
                status: if ok { "passed" } else { "failed" },
                rcode: resp.rcode,
                answers: resp.answers,
                elapsed_ms: resp.elapsed_ms,
                error: None,
            });
        } else {
            rows.push(DnsEntryComparisonRow {
                entry_id: opt.id.clone(),
                label: opt.label.clone(),
                endpoint: opt.endpoint.clone(),
                query_type: qtype.into(),
                status: "failed",
                rcode: "ERROR".into(),
                answers: Vec::new(),
                elapsed_ms: 0,
                error: Some(out.final_node.detail),
            });
        }
    }
    rows
}

fn final_answer_node(
    domain: &str,
    qtype: &str,
    endpoint: &str,
    resp: &DnsResponseInfo,
) -> DnsTraceNode {
    let summary = if resp.answers.is_empty() {
        format!("{} · 无记录返回 ({} ms)", resp.rcode, resp.elapsed_ms)
    } else {
        let items = resp
            .answers
            .iter()
            .map(|a| {
                if a.is_fake_ip {
                    format!("{} (FakeIP)", a.value)
                } else {
                    a.value.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!("{} → {} ({} ms)", resp.rcode, items, resp.elapsed_ms)
    };
    DnsTraceNode {
        id: format!("final-{qtype}"),
        component: "client",
        title: format!("实测返回 ({endpoint})"),
        status: if resp.rcode == "NOERROR" {
            "passed"
        } else {
            "warning"
        },
        provenance: Provenance::Measured,
        ambiguous: false,
        detail: summary,
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: Some(DnsTransportInfo {
            server: endpoint.into(),
            protocol: "dns".into(),
            outbound_tag: None,
            proxy_chain: Vec::new(),
        }),
        response: Some(resp.clone()),
        evidence: Vec::new(),
        children: Vec::new(),
    }
}

fn failed_probe_outcome(domain: &str, qtype: &str, endpoint: &str, err: &str) -> ProbeOutcome {
    ProbeOutcome {
        extra_nodes: Vec::new(),
        final_node: DnsTraceNode {
            id: format!("final-err-{qtype}"),
            component: "client",
            title: format!("查询失败 ({endpoint})"),
            status: "failed",
            provenance: Provenance::Measured,
            ambiguous: false,
            detail: err.into(),
            query_name: Some(domain.into()),
            query_type: Some(qtype.into()),
            rule: None,
            transport: None,
            response: None,
            evidence: vec![err.into()],
            children: Vec::new(),
        },
        response: None,
        ips: Vec::new(),
    }
}

fn parse_doh_json_answers(
    val: &Value,
    fakeip_ranges: &[IpNet],
) -> (Vec<DnsAnswerItem>, Vec<IpAddr>) {
    let mut raw = Vec::new();
    let mut ips = Vec::new();
    for item in val["Answer"].as_array().into_iter().flatten() {
        let rtype = match item["type"].as_u64().unwrap_or(1) {
            1 => "A",
            28 => "AAAA",
            5 => "CNAME",
            65 => "HTTPS",
            _ => "OTHER",
        };
        let data = item["data"]
            .as_str()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_owned();
        if let Ok(ip) = data.parse::<IpAddr>() {
            ips.push(ip);
        }
        raw.push(ParsedDnsAnswer {
            name: item["name"]
                .as_str()
                .unwrap_or("")
                .trim_end_matches('.')
                .into(),
            record_type: rtype.into(),
            ttl: u32::try_from(item["TTL"].as_u64().unwrap_or(0)).unwrap_or(0),
            data,
        });
    }
    (map_parsed_answers(&raw, fakeip_ranges), ips)
}

fn normalize_custom_endpoint(raw: &str) -> String {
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

pub(crate) fn load_active_core_json(state: &AppState) -> Option<Value> {
    let current = state.manager.current_config().ok()?;
    serde_json::from_str(&current.content).ok()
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
