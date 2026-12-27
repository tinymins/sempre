//! Correlates `sing-box` debug DNS log lines and core outbound connections into `DnsTraceNode`s.
use ipnet::IpNet;
use sempre_core_control::Connection;
use serde_json::Value;

use super::{
    model::{
        DnsAnswerItem, DnsResponseInfo, DnsRuleHit, DnsTraceNode, DnsTransportInfo, Provenance,
        is_fake_ip,
    },
    preview_core::describe_singbox_server,
};

#[derive(Clone, Debug, Default)]
pub(crate) struct CorrelatedSingBoxDns {
    pub matched_lines: Vec<String>,
    pub probed_local_upstream: bool,
    #[cfg_attr(not(test), allow(dead_code))]
    pub local_rejected_by_filter: bool,
    pub used_fake_ip: bool,
    pub node: Option<DnsTraceNode>,
}

pub(crate) fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            let _ = chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn correlate_singbox_logs(
    domain: &str,
    qtype: &str,
    raw_lines: &[String],
    core_config: Option<&Value>,
    new_connections: &[Connection],
    fakeip_ranges: &[IpNet],
) -> CorrelatedSingBoxDns {
    let (matched_lines, req_ids) = collect_domain_dns_lines(domain, qtype, raw_lines);
    if matched_lines.is_empty() {
        return CorrelatedSingBoxDns::default();
    }

    let ambiguous = req_ids.len() > 1;
    let dns_cfg = core_config.map(|c| &c["dns"]);
    let has_specific_exchanged = matched_lines
        .iter()
        .any(|l| l.contains("dns: exchanged ") && l.contains(" IN "));
    let mut children = Vec::new();
    let mut flags = LogFlags::default();

    for (idx, line) in matched_lines.iter().enumerate() {
        if has_specific_exchanged && line.contains("dns: exchanged ") && !line.contains(" IN ") {
            continue;
        }
        if let Some(child) = parse_singbox_dns_line(
            domain,
            qtype,
            idx,
            line,
            ambiguous,
            dns_cfg,
            new_connections,
            fakeip_ranges,
            &mut flags,
        ) {
            children.push(child);
        }
    }

    let summary = if flags.probed_local && flags.used_fake_ip {
        "已执行本地解析试探（未命中国内 IP）→ 最终分配 FakeIP"
    } else if flags.used_fake_ip {
        "命中远程/FakeIP 规则，直接分配 FakeIP"
    } else if flags.cache_hit {
        "命中 sing-box 内部 DNS 缓存直接返回"
    } else if flags.probed_local {
        "通过本地/国内 DNS 上游完成解析"
    } else {
        "已关联 sing-box DNS 路由与上游交换日志"
    };

    let node = DnsTraceNode {
        id: format!("sb-log-{qtype}"),
        component: "sing_box",
        title: "sing-box DNS 路由与上游交换".into(),
        status: "passed",
        provenance: Provenance::LogCorrelated,
        ambiguous,
        detail: summary.into(),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: None,
        response: None,
        evidence: matched_lines.clone(),
        children,
    };

    CorrelatedSingBoxDns {
        matched_lines,
        probed_local_upstream: flags.probed_local,
        local_rejected_by_filter: flags.local_rejected,
        used_fake_ip: flags.used_fake_ip,
        node: Some(node),
    }
}

#[derive(Default)]
#[allow(clippy::struct_excessive_bools)]
struct LogFlags {
    probed_local: bool,
    local_rejected: bool,
    used_fake_ip: bool,
    cache_hit: bool,
}

fn collect_domain_dns_lines(
    domain: &str,
    qtype: &str,
    raw_lines: &[String],
) -> (Vec<String>, Vec<String>) {
    let clean = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let fqdn = format!("{clean}.");
    let mut req_ids = Vec::new();
    for raw in raw_lines {
        let line = strip_ansi(raw);
        let lower = line.to_ascii_lowercase();
        if (lower.contains(&fqdn)
            || lower.contains(&format!(" {clean} "))
            || lower.ends_with(&format!(" {clean}")))
            && lower.contains("dns")
            && let Some(id) = extract_singbox_ctx_id(&line)
            && !req_ids.contains(&id)
        {
            req_ids.push(id);
        }
    }

    let qtype_lower = qtype.to_ascii_lowercase();
    let mut matched = Vec::new();
    for raw in raw_lines {
        let line = strip_ansi(raw);
        let lower = line.to_ascii_lowercase();
        if !lower.contains("dns") {
            continue;
        }
        let by_id = extract_singbox_ctx_id(&line).is_some_and(|id| req_ids.contains(&id));
        let by_domain = (lower.contains(&fqdn) || lower.contains(&clean))
            && (!lower.contains(" in ")
                || lower.contains(&format!(" in {qtype_lower}"))
                || lower.contains(&format!(" {qtype_lower} ")));
        if (by_id || by_domain) && !matched.contains(&line) {
            matched.push(line);
        }
    }
    (matched, req_ids)
}

#[allow(clippy::too_many_arguments)]
fn parse_singbox_dns_line(
    domain: &str,
    qtype: &str,
    idx: usize,
    line: &str,
    ambiguous: bool,
    dns_cfg: Option<&Value>,
    new_connections: &[Connection],
    fakeip_ranges: &[IpNet],
    flags: &mut LogFlags,
) -> Option<DnsTraceNode> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("dns: response rejected for ") {
        flags.local_rejected = true;
        return None;
    }
    if lower.contains("dns:") && (lower.contains("match[") || lower.contains("dns: match ")) {
        return Some(build_rule_match_child(
            domain, qtype, idx, line, &lower, ambiguous, dns_cfg, flags,
        ));
    }
    if lower.contains("cached") {
        flags.cache_hit = true;
        return Some(DnsTraceNode {
            id: format!("sb-log-{qtype}-cache-{idx}"),
            component: "sing_box",
            title: "命中 sing-box DNS 缓存".into(),
            status: "passed",
            provenance: Provenance::LogCorrelated,
            ambiguous,
            detail: compact_dns_payload(line),
            query_name: Some(domain.into()),
            query_type: Some(qtype.into()),
            rule: None,
            transport: None,
            response: None,
            evidence: vec![line.to_owned()],
            children: Vec::new(),
        });
    }
    if lower.contains("rejected") || lower.contains("address_filter") {
        flags.local_rejected = true;
        let rejected_ips: Vec<String> = extract_ips_from_log_line(line, fakeip_ranges)
            .into_iter()
            .map(|a| a.value)
            .collect();
        let title = if rejected_ips.is_empty() {
            "本地响应未通过地址过滤（未采用）".into()
        } else {
            format!(
                "本地响应未通过地址过滤（丢弃返回 IP {}，未采用）",
                rejected_ips.join(", ")
            )
        };
        return Some(DnsTraceNode {
            id: format!("sb-log-{qtype}-rej-{idx}"),
            component: "sing_box",
            title,
            status: "warning",
            provenance: Provenance::LogCorrelated,
            ambiguous,
            detail: compact_dns_payload(line),
            query_name: Some(domain.into()),
            query_type: Some(qtype.into()),
            rule: Some(DnsRuleHit {
                source: "address_filter / geoip-cn".into(),
                expression: "check domestic IP".into(),
                matched: Some(false),
                action: "reject response & continue fallback".into(),
            }),
            transport: None,
            response: None,
            evidence: vec![line.to_owned()],
            children: Vec::new(),
        });
    }
    if lower.contains("exchanged") || lower.contains("exchange ") || lower.contains("lookup ") {
        if lower.contains("dns: exchange ") && !lower.contains("via ") && !lower.contains("dns[") {
            return None;
        }
        return Some(build_exchange_child(
            domain,
            qtype,
            idx,
            line,
            &lower,
            ambiguous,
            dns_cfg,
            new_connections,
            fakeip_ranges,
            flags,
        ));
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn build_rule_match_child(
    domain: &str,
    qtype: &str,
    idx: usize,
    line: &str,
    lower: &str,
    ambiguous: bool,
    dns_cfg: Option<&Value>,
    flags: &mut LogFlags,
) -> DnsTraceNode {
    let route_target = extract_route_target(line);
    let server_desc = match (dns_cfg, route_target.as_deref()) {
        (Some(dns), Some(tag)) => format!("{tag} ({})", describe_singbox_server(dns, tag)),
        (_, Some(tag)) => tag.to_owned(),
        _ => String::new(),
    };
    let is_local = !server_desc.is_empty() && is_domestic_or_local_server(&server_desc, lower);
    if is_local {
        flags.probed_local = true;
    }
    let is_fake =
        server_desc.to_ascii_lowercase().contains("fakeip") || lower.contains("route(fakeip");
    if is_fake {
        flags.used_fake_ip = true;
    }
    let title = if is_local {
        format!("尝试本地/国内规则试探 → {server_desc}")
    } else if is_fake {
        "命中 FakeIP 分配规则".into()
    } else {
        "命中 sing-box DNS 规则".into()
    };
    DnsTraceNode {
        id: format!("sb-log-{qtype}-rule-{idx}"),
        component: "sing_box",
        title,
        status: "passed",
        provenance: Provenance::LogCorrelated,
        ambiguous,
        detail: compact_dns_payload(line),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: Some(DnsRuleHit {
            source: "sing-box dns router".into(),
            expression: compact_dns_payload(line),
            matched: Some(true),
            action: if server_desc.is_empty() {
                "route".into()
            } else {
                format!("route → {server_desc}")
            },
        }),
        transport: (!server_desc.is_empty()).then(|| DnsTransportInfo {
            server: server_desc,
            protocol: "dns".into(),
            outbound_tag: None,
            proxy_chain: Vec::new(),
        }),
        response: None,
        evidence: vec![line.to_owned()],
        children: Vec::new(),
    }
}

fn extract_route_target(line: &str) -> Option<String> {
    let (_, after) = line.split_once("=> route(")?;
    let target = after.split([',', ')']).next()?.trim();
    (!target.is_empty()).then(|| target.to_owned())
}

#[allow(clippy::too_many_arguments)]
fn build_exchange_child(
    domain: &str,
    qtype: &str,
    idx: usize,
    line: &str,
    lower: &str,
    ambiguous: bool,
    dns_cfg: Option<&Value>,
    new_connections: &[Connection],
    fakeip_ranges: &[IpNet],
    flags: &mut LogFlags,
) -> DnsTraceNode {
    let server_tag = extract_server_tag(line, dns_cfg);
    let server_desc = match (dns_cfg, server_tag.as_deref()) {
        (Some(dns), Some(tag)) => format!("{tag} ({})", describe_singbox_server(dns, tag)),
        (_, Some(tag)) => tag.to_owned(),
        _ => "sing-box".into(),
    };
    let is_local = is_domestic_or_local_server(&server_desc, lower);
    if is_local {
        flags.probed_local = true;
    }
    let answers = extract_ips_from_log_line(line, fakeip_ranges);
    let has_fake = answers.iter().any(|a| a.is_fake_ip);
    if lower.contains("fakeip") || server_desc.to_ascii_lowercase().contains("fakeip") || has_fake {
        flags.used_fake_ip = true;
    }
    let proxy_chain = find_dns_egress_chain(&server_desc, new_connections);
    let proto = if lower.contains("https://") {
        "doh"
    } else if lower.contains("tls://") {
        "dot"
    } else {
        "dns"
    };
    DnsTraceNode {
        id: format!("sb-log-{qtype}-ex-{idx}"),
        component: "sing_box",
        title: if is_local {
            format!("请求本地/国内上游 → {server_desc}")
        } else if has_fake || lower.contains("fakeip") {
            "生成 FakeIP 虚拟地址响应".into()
        } else {
            format!("DNS 响应结果 ({server_desc})")
        },
        status: "passed",
        provenance: Provenance::LogCorrelated,
        ambiguous,
        detail: compact_dns_payload(line),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: Some(DnsTransportInfo {
            server: server_desc,
            protocol: proto.into(),
            outbound_tag: proxy_chain.last().cloned(),
            proxy_chain,
        }),
        response: (!answers.is_empty()).then(|| DnsResponseInfo {
            rcode: "NOERROR".into(),
            answers,
            elapsed_ms: 0,
        }),
        evidence: vec![line.to_owned()],
        children: Vec::new(),
    }
}

fn extract_singbox_ctx_id(line: &str) -> Option<String> {
    let start = line.find('[')?;
    let rest = &line[start + 1..];
    let end = rest.find([' ', ']'])?;
    let token = &rest[..end];
    (token.len() >= 4 && token.chars().all(|c| c.is_ascii_digit())).then(|| token.to_owned())
}

fn compact_dns_payload(line: &str) -> String {
    line.split_once("dns: ").map_or_else(
        || line.trim().to_owned(),
        |(_, after)| after.trim().to_owned(),
    )
}

fn extract_server_tag(line: &str, dns_cfg: Option<&Value>) -> Option<String> {
    if let Some(servers) = dns_cfg.and_then(|dns| dns["servers"].as_array()) {
        for srv in servers {
            if let Some(tag) = srv["tag"].as_str()
                && !tag.is_empty()
                && line.contains(tag)
            {
                return Some(tag.to_owned());
            }
        }
    }
    let start = line.find("dns[")?;
    let rest = &line[start + 4..];
    let end = rest.find(']')?;
    Some(rest[..end].to_owned())
}

fn is_domestic_or_local_server(server_desc: &str, lower_line: &str) -> bool {
    let s = server_desc.to_ascii_lowercase();
    [
        "127.0.0.1:53",
        "local",
        "cn",
        "direct",
        "223.5.5.5",
        "223.6.6.6",
        "119.29.29.29",
        "114.114.114.114",
        "alidns",
        "dnspod",
    ]
    .iter()
    .any(|kw| s.contains(kw) || lower_line.contains(kw))
}

fn extract_ips_from_log_line(line: &str, fakeip_ranges: &[IpNet]) -> Vec<DnsAnswerItem> {
    let mut out = Vec::new();
    for token in line
        .split(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '(' | ')' | ',' | ';' | '"'))
    {
        if let Ok(ip) = token.parse::<std::net::IpAddr>()
            && !ip.is_loopback()
        {
            out.push(DnsAnswerItem {
                record_type: if ip.is_ipv4() { "A" } else { "AAAA" }.into(),
                value: ip.to_string(),
                ttl: None,
                is_fake_ip: is_fake_ip(ip, fakeip_ranges),
            });
        }
    }
    out
}

fn find_dns_egress_chain(server_desc: &str, connections: &[Connection]) -> Vec<String> {
    for conn in connections {
        let host = conn.metadata.host.to_ascii_lowercase();
        let dst_ip = &conn.metadata.destination_ip;
        let dst_port = &conn.metadata.destination_port;
        let matches_doh_or_dot = matches!(dst_port.as_str(), "443" | "853" | "53")
            && ((!host.is_empty() && server_desc.to_ascii_lowercase().contains(&host))
                || (!dst_ip.is_empty() && server_desc.contains(dst_ip)));
        if matches_doh_or_dot && !conn.chains.is_empty() {
            return conn.chains.clone();
        }
    }
    Vec::new()
}
