//! Structured tree data structures and four-tier provenance model for DNS chain tracing.
use std::net::IpAddr;

use ipnet::IpNet;
use sempre_dns::ParsedDnsAnswer;
use serde::{Deserialize, Serialize};

/// Every DNS trace node declares how its conclusion was obtained.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Provenance {
    /// Measured directly from a DNS packet / socket / API response in this run (🟢).
    Measured,
    /// Correlated from component runtime logs (`AdGuard QueryLog`, `sing-box` debug, `logread`) (🔵).
    LogCorrelated,
    /// Predicted statically from active effective configuration files (🟡).
    RuleInferred,
    /// Not observable under current permissions or logging settings (⚪).
    Unobserved,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct DnsRuleHit {
    pub source: String,
    pub expression: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched: Option<bool>,
    pub action: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct DnsTransportInfo {
    pub server: String,
    pub protocol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbound_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_chain: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct DnsAnswerItem {
    pub record_type: String,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl: Option<u32>,
    pub is_fake_ip: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct DnsResponseInfo {
    pub rcode: String,
    pub answers: Vec<DnsAnswerItem>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsTraceNode {
    pub id: String,
    pub component: &'static str,
    pub title: String,
    pub status: &'static str,
    pub provenance: Provenance,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ambiguous: bool,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<DnsRuleHit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transport: Option<DnsTransportInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response: Option<DnsResponseInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<DnsTraceNode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsQueryTrace {
    pub query_name: String,
    pub query_type: String,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub final_response: Option<DnsResponseInfo>,
    pub nodes: Vec<DnsTraceNode>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct DnsEntryOption {
    pub id: String,
    pub label: String,
    pub endpoint: String,
    pub recommended: bool,
    pub topology_node_id: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsEntryComparisonRow {
    pub entry_id: String,
    pub label: String,
    pub endpoint: String,
    pub query_type: String,
    pub status: &'static str,
    pub rcode: String,
    pub answers: Vec<DnsAnswerItem>,
    pub elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsTraceFinding {
    pub code: &'static str,
    pub severity: &'static str,
    pub title: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsTraceReport {
    pub mode: &'static str,
    pub domain: String,
    pub is_ip_literal: bool,
    pub entry: String,
    pub query_types: Vec<String>,
    pub queries: Vec<DnsQueryTrace>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comparisons: Vec<DnsEntryComparisonRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<DnsTraceFinding>,
}

pub(crate) fn normalize_query_types(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        let upper = item.trim().to_ascii_uppercase();
        if upper == "ALL" {
            for kind in ["A", "AAAA", "HTTPS"] {
                if !out.iter().any(|existing| existing == kind) {
                    out.push(kind.to_owned());
                }
            }
        } else if matches!(upper.as_str(), "A" | "AAAA" | "HTTPS" | "CNAME" | "TXT")
            && !out.contains(&upper)
        {
            out.push(upper);
        }
    }
    if out.is_empty() {
        out.push("A".into());
    }
    out
}

pub(crate) fn extract_target_domain(target: &str) -> Result<(String, bool), String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("target domain or URL is required".into());
    }
    if trimmed.contains("://") {
        let parsed = url::Url::parse(trimmed).map_err(|err| err.to_string())?;
        let host = parsed
            .host_str()
            .ok_or_else(|| "URL has no host".to_owned())?
            .trim_matches(['[', ']'])
            .trim_end_matches('.')
            .to_owned();
        let is_ip = host.parse::<IpAddr>().is_ok();
        return Ok((host, is_ip));
    }
    let without_path = trimmed.split(['/', '?', '#']).next().unwrap_or(trimmed);
    let candidate = without_path.trim_matches(['[', ']']).trim_end_matches('.');
    if let Ok(ip) = candidate.parse::<IpAddr>() {
        return Ok((ip.to_string(), true));
    }
    let host = if let Some((h, port)) = candidate.rsplit_once(':')
        && !h.contains(':')
        && port.parse::<u16>().is_ok()
    {
        h
    } else {
        candidate
    };
    if host.is_empty()
        || host.len() > 253
        || host
            .split('.')
            .any(|label| label.is_empty() || label.len() > 63 || !label.is_ascii())
    {
        return Err(format!("invalid domain name {target:?}"));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok((ip.to_string(), true));
    }
    Ok((host.to_ascii_lowercase(), false))
}

pub(crate) fn is_fake_ip(ip: IpAddr, configured_ranges: &[IpNet]) -> bool {
    if configured_ranges.iter().any(|range| range.contains(&ip)) {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            octets[0] == 198 && (octets[1] & 0xfe) == 18
        }
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfc00,
    }
}

pub(crate) fn map_parsed_answers(
    answers: &[ParsedDnsAnswer],
    fakeip_ranges: &[IpNet],
) -> Vec<DnsAnswerItem> {
    answers
        .iter()
        .map(|ans| {
            let fake = ans
                .data
                .parse::<IpAddr>()
                .is_ok_and(|ip| is_fake_ip(ip, fakeip_ranges));
            DnsAnswerItem {
                record_type: ans.record_type.clone(),
                value: ans.data.clone(),
                ttl: Some(ans.ttl),
                is_fake_ip: fake,
            }
        })
        .collect()
}
