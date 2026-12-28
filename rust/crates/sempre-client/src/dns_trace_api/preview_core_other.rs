//! Core-aware DNS static rule preview for non-`sing-box` cores (`Mihomo`, `clash-rs`, `Xray`, `V2Ray`, `dae`).
use serde_json::Value;

use super::{
    model::{DnsRuleHit, DnsTraceNode, Provenance},
    preview::simple_rule_child,
    preview_core::{matches_bundled_cn_domain, preview_singbox_dns},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CorePreviewKind {
    SingBox,
    Clash,
    V2Ray,
    Unsupported,
}

pub(crate) fn preview_core_dns(
    domain: &str,
    qtype: &str,
    core_name: Option<&str>,
    core_config: Option<&Value>,
) -> Option<(DnsTraceNode, bool)> {
    let kind = classify_core(core_name, core_config);
    match (kind, core_config) {
        (CorePreviewKind::SingBox, Some(cfg)) => Some(preview_singbox_dns(domain, qtype, cfg)),
        (CorePreviewKind::Clash, Some(cfg)) => {
            Some(preview_clash_dns(domain, qtype, core_name, cfg))
        }
        (CorePreviewKind::V2Ray, Some(cfg)) => {
            Some(preview_v2ray_dns(domain, qtype, core_name, cfg))
        }
        (CorePreviewKind::Unsupported, _) => {
            let label = core_name.filter(|s| !s.is_empty())?;
            Some((build_unsupported_core_node(domain, qtype, label), false))
        }
        (_, None) => None,
    }
}

fn classify_core(core_name: Option<&str>, core_config: Option<&Value>) -> CorePreviewKind {
    if let Some(name) = core_name.map(str::trim).filter(|s| !s.is_empty()) {
        return match name {
            "sing-box" => CorePreviewKind::SingBox,
            "mihomo" | "clash" | "clash-meta" | "clash-rs" => CorePreviewKind::Clash,
            "xray" | "v2ray" => CorePreviewKind::V2Ray,
            _ => CorePreviewKind::Unsupported,
        };
    }
    let Some(cfg) = core_config else {
        return CorePreviewKind::SingBox;
    };
    let dns = &cfg["dns"];
    if dns.get("nameserver").is_some()
        || dns.get("enhanced-mode").is_some()
        || cfg.get("proxies").is_some()
        || cfg.get("proxy-groups").is_some()
    {
        return CorePreviewKind::Clash;
    }
    if dns.get("queryStrategy").is_some() || cfg.get("routing").is_some() {
        return CorePreviewKind::V2Ray;
    }
    if dns.get("servers").is_some() || dns.get("rules").is_some() || dns.get("final").is_some() {
        return CorePreviewKind::SingBox;
    }
    CorePreviewKind::Unsupported
}

fn preview_clash_dns(
    domain: &str,
    qtype: &str,
    core_name: Option<&str>,
    config: &Value,
) -> (DnsTraceNode, bool) {
    let label = match core_name {
        Some("clash-rs") => "clash-rs",
        Some("clash") => "Clash",
        _ => "Mihomo",
    };
    let dns = &config["dns"];
    if !dns.is_object() || dns["enable"].as_bool() == Some(false) {
        return (
            simple_rule_child(
                &format!("preview-clash-off-{qtype}"),
                "core_dns",
                &format!("{label} 内置 DNS 未启用"),
                "skipped",
                "dns.enable = false",
                Some(false),
                "当前核心配置未启用内置 DNS 模块",
            ),
            false,
        );
    }

    let mode = dns["enhanced-mode"].as_str().unwrap_or("normal");
    let nameservers = string_list(&dns["nameserver"]);
    let mut children = Vec::new();
    let mut terminal = false;
    let mut touches_local = false;

    if qtype.eq_ignore_ascii_case("HTTPS")
        && nameservers
            .iter()
            .any(|ns| ns.contains("disable-qtype-65=true"))
    {
        children.push(simple_rule_child(
            &format!("preview-clash-q65-{qtype}"),
            "core_dns",
            "屏蔽 HTTPS (Type 65) 查询",
            "passed",
            "disable-qtype-65=true",
            Some(true),
            "上游配置已开启 Type 65 过滤，返回空响应以防绕过分流",
        ));
        terminal = true;
    }

    if !terminal && let Some(policy) = dns["nameserver-policy"].as_object() {
        let (hit, local) = evaluate_clash_policies(domain, qtype, label, policy, &mut children);
        terminal = hit;
        touches_local |= local;
    }

    if !terminal {
        let fallback = string_list(&dns["fallback"]);
        let target_desc = if nameservers.is_empty() {
            "default nameserver".to_owned()
        } else if fallback.is_empty() {
            nameservers.join(", ")
        } else {
            format!(
                "{} (fallback: {})",
                nameservers.join(", "),
                fallback.join(", ")
            )
        };
        if target_desc.contains("127.0.0.1:53") {
            touches_local = true;
        }
        let detail = if mode == "fake-ip" && matches!(qtype, "A" | "AAAA") {
            format!("FakeIP 模式应答虚拟地址，实际建连时由上游 `{target_desc}` 解析")
        } else {
            format!("默认上游 `{target_desc}`")
        };
        children.push(simple_rule_child(
            &format!("preview-clash-ns-{qtype}"),
            "core_dns",
            "默认上游 (dns.nameserver)",
            "passed",
            &format!("enhanced-mode = {mode}"),
            Some(true),
            &detail,
        ));
    }

    (
        DnsTraceNode {
            id: format!("preview-clash-{qtype}"),
            component: "core_dns",
            title: format!("{label} DNS 路由策略"),
            status: "passed",
            provenance: Provenance::RuleInferred,
            ambiguous: false,
            detail: format!("模式 `{mode}`，主上游 {} 个", nameservers.len()),
            query_name: Some(domain.into()),
            query_type: Some(qtype.into()),
            rule: None,
            transport: None,
            response: None,
            evidence: Vec::new(),
            children,
        },
        touches_local,
    )
}

fn evaluate_clash_policies(
    domain: &str,
    qtype: &str,
    label: &str,
    policy: &serde_json::Map<String, Value>,
    children: &mut Vec<DnsTraceNode>,
) -> (bool, bool) {
    let mut touches_local = false;
    for (idx, (pattern, target)) in policy.iter().enumerate() {
        let upstreams = string_list(target).join(", ");
        let matched = eval_clash_pattern(domain, pattern);
        if matched != Some(false) && upstreams.contains("127.0.0.1") {
            touches_local = true;
        }
        children.push(DnsTraceNode {
            id: format!("preview-clash-pol-{qtype}-{idx}"),
            component: "core_dns",
            title: format!("nameserver-policy `{pattern}`"),
            status: match matched {
                Some(true) => "passed",
                Some(false) => "skipped",
                None => "info",
            },
            provenance: Provenance::RuleInferred,
            ambiguous: matched.is_none(),
            detail: match matched {
                Some(true) => format!("命中分流策略 → {upstreams}"),
                Some(false) => "未命中 → 继续".into(),
                None => format!("外部 GeoSite 规则集待实测确认 → 候选 {upstreams}"),
            },
            query_name: Some(domain.into()),
            query_type: Some(qtype.into()),
            rule: Some(DnsRuleHit {
                source: format!("{label} dns.nameserver-policy"),
                expression: pattern.clone(),
                matched,
                action: upstreams,
            }),
            transport: None,
            response: None,
            evidence: Vec::new(),
            children: Vec::new(),
        });
        if matched == Some(true) {
            return (true, touches_local);
        }
    }
    (false, touches_local)
}

fn eval_clash_pattern(domain: &str, pattern: &str) -> Option<bool> {
    let lower_dom = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let lower_pat = pattern.trim().to_ascii_lowercase();
    if let Some(geo) = lower_pat.strip_prefix("geosite:") {
        if geo == "cn" || geo == "china" {
            return Some(matches_bundled_cn_domain(&lower_dom));
        }
        return None;
    }
    if let Some(suffix) = lower_pat
        .strip_prefix("+.")
        .or_else(|| lower_pat.strip_prefix('.'))
    {
        return Some(lower_dom == suffix || lower_dom.ends_with(&format!(".{suffix}")));
    }
    if let Some(suffix) = lower_pat.strip_prefix("*.") {
        return Some(lower_dom.ends_with(&format!(".{suffix}")));
    }
    if lower_pat.contains(['*', '+', ',']) {
        return None;
    }
    Some(lower_dom == lower_pat)
}

fn preview_v2ray_dns(
    domain: &str,
    qtype: &str,
    core_name: Option<&str>,
    config: &Value,
) -> (DnsTraceNode, bool) {
    let label = if core_name == Some("v2ray") {
        "V2Ray"
    } else {
        "Xray"
    };
    let dns = &config["dns"];
    let servers = dns["servers"].as_array().cloned().unwrap_or_default();
    let mut children = Vec::new();
    let mut matched_any = false;

    if let Some(host_val) = dns["hosts"].get(domain) {
        let target = string_list(host_val).join(", ");
        children.push(simple_rule_child(
            &format!("preview-v2-hosts-{qtype}"),
            "core_dns",
            "静态映射 (dns.hosts)",
            "passed",
            domain,
            Some(true),
            &format!("命中静态映射 → {target}"),
        ));
        matched_any = true;
    }

    if !matched_any {
        for (idx, srv) in servers.iter().enumerate() {
            if let Some(addr) = srv.as_str() {
                children.push(simple_rule_child(
                    &format!("preview-v2-srv-{qtype}-{idx}"),
                    "core_dns",
                    &format!("#{:02} 默认服务器", idx + 1),
                    "passed",
                    "fallback",
                    Some(true),
                    addr,
                ));
                break;
            }
            let addr = srv["address"].as_str().unwrap_or("unknown");
            let domains = string_list(&srv["domains"]);
            if domains.is_empty() {
                children.push(simple_rule_child(
                    &format!("preview-v2-srv-{qtype}-{idx}"),
                    "core_dns",
                    &format!("#{:02} 兜底服务器", idx + 1),
                    "passed",
                    "unconditional",
                    Some(true),
                    addr,
                ));
                break;
            }
            let matched = eval_v2ray_domains(domain, &domains);
            children.push(simple_rule_child(
                &format!("preview-v2-srv-{qtype}-{idx}"),
                "core_dns",
                &format!("#{:02} 域名规则服务器 ({addr})", idx + 1),
                match matched {
                    Some(true) => "passed",
                    Some(false) => "skipped",
                    None => "info",
                },
                &domains
                    .iter()
                    .take(2)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", "),
                matched,
                addr,
            ));
            if matched == Some(true) {
                break;
            }
        }
    }

    (
        DnsTraceNode {
            id: format!("preview-v2-{qtype}"),
            component: "core_dns",
            title: format!("{label} DNS 路由配置"),
            status: "passed",
            provenance: Provenance::RuleInferred,
            ambiguous: false,
            detail: format!("共配置 {} 个 DNS 上游节点", servers.len()),
            query_name: Some(domain.into()),
            query_type: Some(qtype.into()),
            rule: None,
            transport: None,
            response: None,
            evidence: Vec::new(),
            children,
        },
        false,
    )
}

fn eval_v2ray_domains(domain: &str, patterns: &[String]) -> Option<bool> {
    let lower = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let mut saw_unknown = false;
    for pat in patterns {
        let p = pat.trim().to_ascii_lowercase();
        if let Some(exact) = p.strip_prefix("full:") {
            if lower == exact {
                return Some(true);
            }
        } else if let Some(kw) = p.strip_prefix("keyword:") {
            if lower.contains(kw) {
                return Some(true);
            }
        } else if let Some(geo) = p.strip_prefix("geosite:") {
            if geo == "cn" || geo == "china" {
                if matches_bundled_cn_domain(&lower) {
                    return Some(true);
                }
            } else {
                saw_unknown = true;
            }
        } else {
            let suffix = p
                .strip_prefix("domain:")
                .unwrap_or(&p)
                .trim_start_matches('.');
            if lower == suffix || lower.ends_with(&format!(".{suffix}")) {
                return Some(true);
            }
        }
    }
    if saw_unknown { None } else { Some(false) }
}

fn build_unsupported_core_node(domain: &str, qtype: &str, core_name: &str) -> DnsTraceNode {
    DnsTraceNode {
        id: format!("preview-unsupported-core-{qtype}"),
        component: "core_dns",
        title: format!("{core_name} 核心 DNS（不支持静态规则预览）"),
        status: "info",
        provenance: Provenance::Unobserved,
        ambiguous: true,
        detail: format!(
            "当前核心 `{core_name}` 的配置格式暂不支持静态 DNS 规则树推演；请点击“开始调试”执行真实查询观测实际应答。"
        ),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: None,
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }
}

fn string_list(value: &Value) -> Vec<String> {
    if let Some(s) = value.as_str() {
        vec![s.to_owned()]
    } else if let Some(arr) = value.as_array() {
        arr.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    } else {
        Vec::new()
    }
}
