//! Correlates `AdGuard Home` `/control/querylog` entries into structured `DnsTraceNode` trees.
use std::collections::HashMap;

use chrono::{DateTime, Utc};
use ipnet::IpNet;
use serde_json::Value;

use super::model::{
    DnsAnswerItem, DnsResponseInfo, DnsRuleHit, DnsTraceNode, DnsTransportInfo, Provenance,
    is_fake_ip,
};
use crate::capture_api::adguard_auth::AdGuardQueryLogResult;

pub(crate) struct AdgCorrelateSpec<'a> {
    pub domain: &'a str,
    pub qtype: &'a str,
    pub port: u16,
    pub started_at: DateTime<Utc>,
    pub client_filter: Option<&'a str>,
}

#[derive(Clone, Debug)]
pub(crate) struct MatchedAdGuardEntry {
    pub time_rfc3339: String,
    pub client: String,
    pub qname: String,
    pub qtype: String,
    pub reason: String,
    pub cached: bool,
    pub upstream: String,
    pub elapsed_ms: u64,
    pub rcode: String,
    pub rules: Vec<(String, Option<i64>)>,
    pub answers: Vec<DnsAnswerItem>,
    pub raw_json: String,
}

pub(crate) fn filter_list_names(adguard_yaml: Option<&str>) -> HashMap<i64, String> {
    let mut names = HashMap::new();
    let Some(yaml) = adguard_yaml else {
        return names;
    };
    let Ok(parsed) = serde_yaml::from_str::<Value>(yaml) else {
        return names;
    };
    for item in parsed["filters"].as_array().into_iter().flatten() {
        if let (Some(id), Some(name)) = (item["id"].as_i64(), item["name"].as_str()) {
            names.insert(id, name.to_owned());
        }
    }
    names
}

pub(crate) fn parse_querylog_entry(
    entry: &Value,
    fakeip_ranges: &[IpNet],
) -> Option<MatchedAdGuardEntry> {
    let qname = entry["question"]["name"]
        .as_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let qtype = entry["question"]["type"]
        .as_str()
        .unwrap_or("A")
        .to_ascii_uppercase();
    let elapsed_ms = entry["elapsedMs"]
        .as_str()
        .and_then(|v| v.split('.').next()?.parse::<u64>().ok())
        .or_else(|| entry["elapsedMs"].as_u64())
        .unwrap_or(0);
    let rcode = entry["status"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("NOERROR")
        .to_owned();

    let mut rules = Vec::new();
    if let Some(arr) = entry["rules"].as_array() {
        for r in arr {
            if let Some(txt) = r["text"].as_str().filter(|s| !s.is_empty()) {
                rules.push((txt.to_owned(), r["filter_list_id"].as_i64()));
            }
        }
    } else if let Some(txt) = entry["rule"].as_str().filter(|s| !s.is_empty()) {
        rules.push((txt.to_owned(), entry["filterId"].as_i64()));
    }

    let answers = entry["answer"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|ans| {
            let record_type = ans["type"].as_str().unwrap_or("A").to_owned();
            let val = match &ans["value"] {
                Value::String(s) => s.clone(),
                other if !other.is_null() => other.to_string(),
                _ => return None,
            };
            let fake = val
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| is_fake_ip(ip, fakeip_ranges));
            Some(DnsAnswerItem {
                record_type,
                value: val,
                ttl: ans["ttl"].as_u64().and_then(|v| u32::try_from(v).ok()),
                is_fake_ip: fake,
            })
        })
        .collect();

    Some(MatchedAdGuardEntry {
        time_rfc3339: entry["time"].as_str().unwrap_or("").to_owned(),
        client: entry["client"].as_str().unwrap_or("").to_owned(),
        qname,
        qtype,
        reason: entry["reason"].as_str().unwrap_or("").to_owned(),
        cached: entry["cached"].as_bool() == Some(true),
        upstream: entry["upstream"].as_str().unwrap_or("").to_owned(),
        elapsed_ms,
        rcode,
        rules,
        answers,
        raw_json: serde_json::to_string(entry).unwrap_or_default(),
    })
}

pub(crate) fn correlate_adguard_node(
    spec: &AdgCorrelateSpec<'_>,
    log_result: &AdGuardQueryLogResult,
    filter_names: &HashMap<i64, String>,
    fakeip_ranges: &[IpNet],
) -> (DnsTraceNode, Option<MatchedAdGuardEntry>) {
    let entries = match log_result {
        AdGuardQueryLogResult::Entries(list) => list,
        AdGuardQueryLogResult::Unconfigured => {
            return (
                unobserved_adg_node(
                    spec.domain,
                    spec.qtype,
                    spec.port,
                    "未绑定 AdGuard Home Web 密码，内部过滤/缓存明细未观测（可在「透明接管」绑定或重置 ADG 密码后开启实时 QueryLog 关联）",
                ),
                None,
            );
        }
        AdGuardQueryLogResult::Unauthorized => {
            return (
                unobserved_adg_node(
                    spec.domain,
                    spec.qtype,
                    spec.port,
                    "已保存的 AdGuard Home 凭据认证失败 (401)，请重新绑定或重置 ADG 密码",
                ),
                None,
            );
        }
        AdGuardQueryLogResult::Unavailable(err) => {
            return (
                unobserved_adg_node(
                    spec.domain,
                    spec.qtype,
                    spec.port,
                    &format!("AdGuard Home QueryLog API 暂不可达：{err}"),
                ),
                None,
            );
        }
    };

    let lower_domain = spec
        .domain
        .trim()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let candidates: Vec<MatchedAdGuardEntry> = entries
        .iter()
        .filter_map(|raw| parse_querylog_entry(raw, fakeip_ranges))
        .filter(|item| {
            item.qname == lower_domain
                && item.qtype.eq_ignore_ascii_case(spec.qtype)
                && spec
                    .client_filter
                    .is_none_or(|wanted| item.client == wanted)
                && DateTime::parse_from_rfc3339(&item.time_rfc3339).map_or(true, |ts| {
                    let diff = (ts.with_timezone(&Utc) - spec.started_at).num_milliseconds();
                    (-1500..=15_000).contains(&diff)
                })
        })
        .collect();

    let Some(hit) = candidates.first().cloned() else {
        return (
            unobserved_adg_node(
                spec.domain,
                spec.qtype,
                spec.port,
                "本次时间窗内未在 AdGuard Home QueryLog 中检索到匹配记录",
            ),
            None,
        );
    };
    let ambiguous = candidates.len() > 1;
    let node = build_correlated_adg_node(
        spec.domain,
        spec.qtype,
        spec.port,
        &hit,
        ambiguous,
        filter_names,
    );
    (node, Some(hit))
}

pub(crate) fn build_correlated_adg_node(
    domain: &str,
    qtype: &str,
    port: u16,
    hit: &MatchedAdGuardEntry,
    ambiguous: bool,
    filter_names: &HashMap<i64, String>,
) -> DnsTraceNode {
    let is_rewrite = hit.reason.starts_with("Rewrite");
    let is_blocked = hit.reason.starts_with("Filtered");
    let mut children = vec![
        build_adg_rewrite_child(qtype, hit, is_rewrite, ambiguous),
        build_adg_filter_child(qtype, hit, is_blocked, ambiguous, filter_names),
    ];
    if !is_blocked && !is_rewrite {
        children.extend(build_adg_cache_and_upstream_children(qtype, hit, ambiguous));
    }

    let summary = if is_blocked {
        format!("命中过滤拦截 ({})，未请求任何上游 DNS", hit.reason)
    } else if is_rewrite {
        format!("命中 DNS 重写 ({})，直接返回结果", hit.reason)
    } else if hit.cached {
        format!("命中 ADG 缓存直接返回 ({} ms)", hit.elapsed_ms)
    } else {
        format!("转发至上游 `{}` ({} ms)", hit.upstream, hit.elapsed_ms)
    };

    DnsTraceNode {
        id: format!("adg-log-{qtype}"),
        component: "adguard",
        title: format!("AdGuard Home (:{port})"),
        status: if is_blocked { "warning" } else { "passed" },
        provenance: Provenance::LogCorrelated,
        ambiguous,
        detail: summary,
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: (!hit.upstream.is_empty()).then(|| DnsTransportInfo {
            server: hit.upstream.clone(),
            protocol: "dns".into(),
            outbound_tag: None,
            proxy_chain: Vec::new(),
        }),
        response: Some(DnsResponseInfo {
            rcode: hit.rcode.clone(),
            answers: hit.answers.clone(),
            elapsed_ms: hit.elapsed_ms,
        }),
        evidence: vec![
            format!(
                "client={}; reason={}; cached={}; upstream={}",
                hit.client, hit.reason, hit.cached, hit.upstream
            ),
            hit.raw_json.clone(),
        ],
        children,
    }
}

fn build_adg_rewrite_child(
    qtype: &str,
    hit: &MatchedAdGuardEntry,
    is_rewrite: bool,
    ambiguous: bool,
) -> DnsTraceNode {
    DnsTraceNode {
        id: format!("adg-log-rw-{qtype}"),
        component: "adguard",
        title: "DNS 重写".into(),
        status: if is_rewrite { "passed" } else { "skipped" },
        provenance: Provenance::LogCorrelated,
        ambiguous,
        detail: if is_rewrite {
            format!("命中重写 ({})", hit.reason)
        } else {
            "未命中".into()
        },
        query_name: None,
        query_type: None,
        rule: Some(DnsRuleHit {
            source: "AdGuard Rewrite".into(),
            expression: hit.reason.clone(),
            matched: Some(is_rewrite),
            action: if is_rewrite { "rewrite" } else { "continue" }.into(),
        }),
        transport: None,
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }
}

fn build_adg_filter_child(
    qtype: &str,
    hit: &MatchedAdGuardEntry,
    is_blocked: bool,
    ambiguous: bool,
    filter_names: &HashMap<i64, String>,
) -> DnsTraceNode {
    if !is_blocked && hit.rules.is_empty() {
        return DnsTraceNode {
            id: format!("adg-log-flt-{qtype}"),
            component: "adguard",
            title: "广告过滤".into(),
            status: "skipped",
            provenance: Provenance::LogCorrelated,
            ambiguous,
            detail: "未命中拦截规则".into(),
            query_name: None,
            query_type: None,
            rule: None,
            transport: None,
            response: None,
            evidence: Vec::new(),
            children: Vec::new(),
        };
    }
    let (rule_text, list_id) = hit
        .rules
        .first()
        .cloned()
        .unwrap_or_else(|| (hit.reason.clone(), None));
    let list_name = list_id
        .and_then(|id| filter_names.get(&id).cloned())
        .unwrap_or_else(|| {
            if list_id == Some(0) {
                "自定义过滤规则 (user_rules)".into()
            } else {
                "AdGuard 过滤规则集".into()
            }
        });
    let action = if is_blocked { "BLOCK" } else { "ALLOW" };
    DnsTraceNode {
        id: format!("adg-log-flt-{qtype}"),
        component: "adguard",
        title: if is_blocked {
            "命中广告/安全过滤规则"
        } else {
            "命中放行规则"
        }
        .into(),
        status: if is_blocked { "warning" } else { "passed" },
        provenance: Provenance::LogCorrelated,
        ambiguous,
        detail: format!("规则集：{list_name} · 规则 `{rule_text}` · 处理方式 {action}"),
        query_name: None,
        query_type: None,
        rule: Some(DnsRuleHit {
            source: list_name,
            expression: rule_text,
            matched: Some(true),
            action: action.into(),
        }),
        transport: None,
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }
}

fn build_adg_cache_and_upstream_children(
    qtype: &str,
    hit: &MatchedAdGuardEntry,
    ambiguous: bool,
) -> Vec<DnsTraceNode> {
    let mut out = vec![DnsTraceNode {
        id: format!("adg-log-cache-{qtype}"),
        component: "adguard",
        title: "DNS 缓存".into(),
        status: if hit.cached { "passed" } else { "skipped" },
        provenance: Provenance::LogCorrelated,
        ambiguous,
        detail: if hit.cached {
            "命中 AdGuard Home 本地缓存，未请求上游 DNS".into()
        } else {
            "未命中缓存".into()
        },
        query_name: None,
        query_type: None,
        rule: None,
        transport: None,
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }];
    if !hit.cached && !hit.upstream.is_empty() {
        let proto = if hit.upstream.starts_with("https://") {
            "doh"
        } else if hit.upstream.starts_with("tls://") {
            "dot"
        } else {
            "udp"
        };
        out.push(DnsTraceNode {
            id: format!("adg-log-up-{qtype}"),
            component: "adguard",
            title: "转发至上游 DNS".into(),
            status: "passed",
            provenance: Provenance::LogCorrelated,
            ambiguous,
            detail: format!("上游 `{}` · 耗时 {} ms", hit.upstream, hit.elapsed_ms),
            query_name: None,
            query_type: None,
            rule: None,
            transport: Some(DnsTransportInfo {
                server: hit.upstream.clone(),
                protocol: proto.into(),
                outbound_tag: None,
                proxy_chain: Vec::new(),
            }),
            response: None,
            evidence: Vec::new(),
            children: Vec::new(),
        });
    }
    out
}

fn unobserved_adg_node(domain: &str, qtype: &str, port: u16, reason: &str) -> DnsTraceNode {
    DnsTraceNode {
        id: format!("adg-unobs-{qtype}"),
        component: "adguard",
        title: format!("AdGuard Home (:{port}) · 内部明细未观测"),
        status: "info",
        provenance: Provenance::Unobserved,
        ambiguous: false,
        detail: reason.into(),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: None,
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }
}
