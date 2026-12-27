//! Static `AdGuard Home` YAML rule evaluation for DNS rule preview.
use serde_json::Value;

use super::{
    model::{DnsTraceNode, Provenance},
    preview::simple_rule_child,
};

pub(super) enum AdgPreviewOutcome {
    Terminated,
    Dnsmasq,
    Core,
}

pub(super) fn preview_adguard_yaml(
    domain: &str,
    qtype: &str,
    port: u16,
    yaml: Option<&str>,
    core_dns_port: u16,
) -> (DnsTraceNode, AdgPreviewOutcome) {
    let parsed: Value = yaml
        .and_then(|text| serde_yaml::from_str(text).ok())
        .unwrap_or(Value::Null);
    let mut children = Vec::new();

    let rewrites = parsed["filtering"]["rewrites"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(rw) = rewrites.iter().find(|entry| {
        entry["enabled"].as_bool() != Some(false)
            && entry["domain"]
                .as_str()
                .is_some_and(|pat| adg_domain_matches(domain, pat))
    }) {
        let ans = rw["answer"].as_str().unwrap_or("");
        children.push(simple_rule_child(
            &format!("preview-adg-rw-{qtype}"),
            "adguard",
            "DNS 重写 (filtering.rewrites)",
            "passed",
            rw["domain"].as_str().unwrap_or(domain),
            Some(true),
            &format!("重写返回 {ans}"),
        ));
        return (
            wrap_adg_node(
                domain,
                qtype,
                port,
                "命中 AdGuard Home DNS 重写，直接返回",
                children,
            ),
            AdgPreviewOutcome::Terminated,
        );
    }
    children.push(simple_rule_child(
        &format!("preview-adg-rw-{qtype}"),
        "adguard",
        "DNS 重写 (filtering.rewrites)",
        "skipped",
        &format!("共 {} 条重写规则", rewrites.len()),
        Some(false),
        "未命中 → 继续",
    ));

    let user_rules = parsed["user_rules"].as_array().cloned().unwrap_or_default();
    if let Some((rule_txt, blocked)) = match_adg_user_rules(domain, &user_rules) {
        children.push(simple_rule_child(
            &format!("preview-adg-ur-{qtype}"),
            "adguard",
            "自定义过滤规则 (user_rules)",
            if blocked { "warning" } else { "passed" },
            &rule_txt,
            Some(true),
            if blocked {
                "BLOCK (拦截)"
            } else {
                "ALLOW (放行)"
            },
        ));
        if blocked {
            return (
                wrap_adg_node(
                    domain,
                    qtype,
                    port,
                    "命中自定义广告拦截规则，直接阻断",
                    children,
                ),
                AdgPreviewOutcome::Terminated,
            );
        }
    } else {
        let filter_count = parsed["filters"].as_array().map_or(0, |arr| {
            arr.iter()
                .filter(|f| f["enabled"].as_bool() == Some(true))
                .count()
        });
        children.push(simple_rule_child(
            &format!("preview-adg-flt-{qtype}"),
            "adguard",
            "广告过滤清单",
            "info",
            &format!("已启用 {filter_count} 个订阅规则集"),
            None,
            "订阅清单需通过主动实测 / QueryLog 确认是否拦截",
        ));
    }

    preview_adg_upstreams(domain, qtype, port, &parsed, core_dns_port, children)
}

fn preview_adg_upstreams(
    domain: &str,
    qtype: &str,
    port: u16,
    parsed: &Value,
    core_dns_port: u16,
    mut children: Vec<DnsTraceNode>,
) -> (DnsTraceNode, AdgPreviewOutcome) {
    let upstreams = parsed["dns"]["upstream_dns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    for entry in &upstreams {
        if let Some((domains_spec, target)) =
            entry.strip_prefix('[').and_then(|s| s.split_once(']'))
        {
            let matched = domains_spec
                .split('/')
                .filter(|s| !s.is_empty())
                .any(|suffix| domain == suffix || domain.ends_with(&format!(".{suffix}")));
            let action = if matched {
                format!("转发至 {target}")
            } else {
                "未命中 → 继续".into()
            };
            children.push(simple_rule_child(
                &format!("preview-adg-up-spec-{qtype}-{}", children.len()),
                "adguard",
                "特定域名上游分流",
                if matched { "passed" } else { "skipped" },
                &format!("[{domains_spec}]"),
                Some(matched),
                &action,
            ));
            if matched {
                let outcome = if target.contains(&format!(":{core_dns_port}")) {
                    AdgPreviewOutcome::Core
                } else {
                    AdgPreviewOutcome::Dnsmasq
                };
                return (
                    wrap_adg_node(
                        domain,
                        qtype,
                        port,
                        &format!("命中本地域分流 → 转发至 {target}"),
                        children,
                    ),
                    outcome,
                );
            }
        }
    }
    let default_up = upstreams
        .iter()
        .copied()
        .find(|line| !line.starts_with('[') && !line.starts_with('#'))
        .unwrap_or("127.0.0.1:1053");
    children.push(simple_rule_child(
        &format!("preview-adg-up-def-{qtype}"),
        "adguard",
        "默认上游 (upstream_dns)",
        "passed",
        "default",
        Some(true),
        &format!("转发至 {default_up}"),
    ));
    let outcome = if default_up.contains(&format!(":{core_dns_port}")) {
        AdgPreviewOutcome::Core
    } else {
        AdgPreviewOutcome::Dnsmasq
    };
    (
        wrap_adg_node(
            domain,
            qtype,
            port,
            &format!("未命中本地阻断/重写 → 转发至默认上游 {default_up}"),
            children,
        ),
        outcome,
    )
}

fn wrap_adg_node(
    domain: &str,
    qtype: &str,
    port: u16,
    detail: &str,
    children: Vec<DnsTraceNode>,
) -> DnsTraceNode {
    DnsTraceNode {
        id: format!("preview-adg-{qtype}"),
        component: "adguard",
        title: format!("AdGuard Home (:{port})"),
        status: "passed",
        provenance: Provenance::RuleInferred,
        ambiguous: false,
        detail: detail.into(),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: None,
        response: None,
        evidence: Vec::new(),
        children,
    }
}

pub(crate) fn adg_domain_matches(domain: &str, pattern: &str) -> bool {
    let pat = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
    if let Some(suffix) = pat.strip_prefix("*.") {
        domain == suffix || domain.ends_with(&format!(".{suffix}"))
    } else {
        domain == pat
    }
}

pub(crate) fn match_adg_user_rules(domain: &str, rules: &[Value]) -> Option<(String, bool)> {
    for item in rules.iter().filter_map(Value::as_str) {
        let rule = item.trim();
        if rule.is_empty() || rule.starts_with('!') || rule.starts_with('#') {
            continue;
        }
        let (allow, body) = if let Some(rest) = rule.strip_prefix("@@||") {
            (true, rest)
        } else if let Some(rest) = rule.strip_prefix("||") {
            (false, rest)
        } else {
            continue;
        };
        let target = body
            .split(['^', '/', '$'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if !target.is_empty() && (domain == target || domain.ends_with(&format!(".{target}"))) {
            return Some((rule.to_owned(), !allow));
        }
    }
    None
}
