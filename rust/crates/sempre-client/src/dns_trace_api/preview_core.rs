//! Static `sing-box` DNS rule-tree evaluation for DNS rule preview.
use std::{collections::HashSet, sync::OnceLock};

use serde_json::Value;

use super::{
    model::{DnsRuleHit, DnsTraceNode, Provenance},
    preview::simple_rule_child,
};

fn cn_domain_set() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| {
        sempre_dns::bundled_domestic_domains()
            .unwrap_or_default()
            .into_iter()
            .map(|line| {
                line.trim()
                    .strip_prefix("full:")
                    .unwrap_or(line.trim())
                    .to_ascii_lowercase()
            })
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect()
    })
}

pub(crate) fn matches_bundled_cn_domain(domain: &str) -> bool {
    let lower = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let set = cn_domain_set();
    let mut rest = lower.as_str();
    loop {
        if set.contains(rest) {
            return true;
        }
        let Some((_, parent)) = rest.split_once('.') else {
            return false;
        };
        rest = parent;
    }
}

pub(crate) fn preview_singbox_dns(
    domain: &str,
    qtype: &str,
    config: &Value,
) -> (DnsTraceNode, bool) {
    let dns = &config["dns"];
    let rules = dns["rules"].as_array().cloned().unwrap_or_default();
    let final_server = dns["final"].as_str().unwrap_or("default");
    let mut children = Vec::new();
    let mut touches_local = false;
    let mut terminal = false;

    for (idx, rule) in rules.iter().enumerate() {
        let eval = eval_singbox_dns_rule(domain, qtype, rule, dns);
        if eval.touches_local {
            touches_local = true;
        }
        children.push(DnsTraceNode {
            id: format!("preview-sb-rule-{qtype}-{idx}"),
            component: "sing_box",
            title: format!("#{:02} {}", idx + 1, eval.expression),
            status: match eval.matched {
                Some(true) => "passed",
                Some(false) => "skipped",
                None => "info",
            },
            provenance: Provenance::RuleInferred,
            ambiguous: false,
            detail: eval.detail,
            query_name: Some(domain.into()),
            query_type: Some(qtype.into()),
            rule: Some(DnsRuleHit {
                source: format!("sing-box dns.rules[{idx}]"),
                expression: eval.expression,
                matched: eval.matched,
                action: eval.action,
            }),
            transport: None,
            response: None,
            evidence: Vec::new(),
            children: Vec::new(),
        });
        if eval.matched == Some(true) {
            terminal = true;
            break;
        }
    }
    if !terminal {
        let final_desc = describe_singbox_server(dns, final_server);
        if final_desc.contains("127.0.0.1:53") || final_desc.contains("local") {
            touches_local = true;
        }
        children.push(simple_rule_child(
            &format!("preview-sb-final-{qtype}"),
            "sing_box",
            "兜底服务器 (dns.final)",
            "passed",
            &format!("final = {final_server}"),
            Some(true),
            &final_desc,
        ));
    }
    let node = DnsTraceNode {
        id: format!("preview-sb-{qtype}"),
        component: "sing_box",
        title: "sing-box DNS 路由规则".into(),
        status: "passed",
        provenance: Provenance::RuleInferred,
        ambiguous: false,
        detail: format!(
            "共配置 {} 条 DNS 规则，兜底上游 `{final_server}`",
            rules.len()
        ),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: None,
        response: None,
        evidence: Vec::new(),
        children,
    };
    (node, touches_local)
}

struct SbRuleEval {
    expression: String,
    matched: Option<bool>,
    action: String,
    detail: String,
    touches_local: bool,
}

fn eval_singbox_dns_rule(domain: &str, qtype: &str, rule: &Value, dns: &Value) -> SbRuleEval {
    let action_type = rule["action"].as_str().unwrap_or("route");
    let server = rule["server"].as_str().unwrap_or("");
    let action_desc = if action_type == "reject" || rule["outbound"] == "block" {
        "reject (拦截/返回空响应)".to_owned()
    } else if action_type == "predefined" {
        format!(
            "predefined ({})",
            rule["rcode"].as_str().unwrap_or("NOERROR")
        )
    } else if !server.is_empty() {
        format!(
            "server → {server} ({})",
            describe_singbox_server(dns, server)
        )
    } else {
        action_type.to_owned()
    };
    let touches_local = action_desc.contains("127.0.0.1:53")
        || server.contains("local")
        || server.contains("cn")
        || server.contains("direct");

    if rule.get("outbound").is_some() {
        return SbRuleEval {
            expression: "outbound == any (节点连接自解析)".into(),
            matched: Some(false),
            action: action_desc,
            detail: "仅用于代理节点服务器自身域名解析，客户端查询不命中".into(),
            touches_local: false,
        };
    }
    if let Some(qt) = rule.get("query_type") {
        let types = value_strings(qt);
        let matched = types.iter().any(|t| t.eq_ignore_ascii_case(qtype));
        return SbRuleEval {
            expression: format!("query_type in [{}]", types.join(", ")),
            matched: Some(matched),
            detail: if matched {
                format!("命中 → {action_desc}")
            } else {
                "未命中 → 继续".into()
            },
            action: action_desc,
            touches_local: matched && touches_local,
        };
    }
    if let Some(cm) = rule["clash_mode"].as_str() {
        return SbRuleEval {
            expression: format!("clash_mode == {cm}"),
            matched: Some(false),
            detail: "当前为常规 Rule 模式，未命中全局/直连覆写".into(),
            action: action_desc,
            touches_local: false,
        };
    }
    let has_response_cond = rule.get("ip_cidr").is_some()
        || rule.get("ip_is_private").is_some()
        || value_strings(&rule["rule_set"])
            .iter()
            .any(|rs| rs.contains("geoip"));
    if has_response_cond {
        let expr = summarize_rule_predicates(rule);
        return SbRuleEval {
            expression: expr,
            matched: None,
            detail: format!("依赖向 `{server}` 试探解析后的返回 IP 判断（可能发生上游试探查询）"),
            action: action_desc,
            touches_local,
        };
    }
    let expr = summarize_rule_predicates(rule);
    let matched = evaluate_domain_predicates(domain, rule);
    SbRuleEval {
        expression: expr,
        matched,
        detail: match matched {
            Some(true) => format!("命中 → {action_desc}"),
            Some(false) => "未命中 → 继续".into(),
            None => format!("外部规则集待实测确认 → 候选 {action_desc}"),
        },
        action: action_desc,
        touches_local: matched != Some(false) && touches_local,
    }
}

fn summarize_rule_predicates(rule: &Value) -> String {
    let mut parts = Vec::new();
    for key in [
        "domain",
        "domain_suffix",
        "domain_keyword",
        "rule_set",
        "ip_is_private",
        "ip_cidr",
    ] {
        if let Some(v) = rule.get(key) {
            if let Some(b) = v.as_bool() {
                parts.push(format!("{key}={b}"));
            } else {
                let list = value_strings(v);
                if !list.is_empty() {
                    let preview = list.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                    let extra = if list.len() > 3 {
                        format!(" (+{})", list.len() - 3)
                    } else {
                        String::new()
                    };
                    parts.push(format!("{key}=[{preview}{extra}]"));
                }
            }
        }
    }
    if parts.is_empty() {
        "custom rule".into()
    } else {
        parts.join(" & ")
    }
}

fn evaluate_domain_predicates(domain: &str, rule: &Value) -> Option<bool> {
    let exacts = value_strings(&rule["domain"]);
    if exacts.iter().any(|d| d.eq_ignore_ascii_case(domain)) {
        return Some(true);
    }
    let suffixes = value_strings(&rule["domain_suffix"]);
    if suffixes.iter().any(|s| {
        let clean = s.trim_start_matches('.');
        domain.eq_ignore_ascii_case(clean)
            || domain
                .to_ascii_lowercase()
                .ends_with(&format!(".{}", clean.to_ascii_lowercase()))
    }) {
        return Some(true);
    }
    let keywords = value_strings(&rule["domain_keyword"]);
    if keywords.iter().any(|k| {
        domain
            .to_ascii_lowercase()
            .contains(&k.to_ascii_lowercase())
    }) {
        return Some(true);
    }
    let rule_sets = value_strings(&rule["rule_set"]);
    if !rule_sets.is_empty() {
        if rule_sets
            .iter()
            .all(|rs| rs.contains("geosite-cn") || rs == "cn" || rs.contains("china"))
        {
            return Some(matches_bundled_cn_domain(domain));
        }
        return None;
    }
    if !exacts.is_empty() || !suffixes.is_empty() || !keywords.is_empty() {
        return Some(false);
    }
    None
}

pub(crate) fn describe_singbox_server(dns: &Value, tag: &str) -> String {
    if let Some(srv) = dns["servers"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|s| s["tag"].as_str() == Some(tag))
    {
        if let Some(tp) = srv["type"].as_str() {
            if tp == "fakeip" {
                return "FakeIP 虚拟地址池".into();
            }
            let server = srv["server"].as_str().unwrap_or("");
            let port = srv["server_port"].as_u64();
            return match (server.is_empty(), port) {
                (false, Some(p)) => format!("{tp}://{server}:{p}"),
                (false, None) => format!("{tp}://{server}"),
                _ => tp.to_owned(),
            };
        }
        if let Some(addr) = srv["address"].as_str() {
            let detour = srv["detour"].as_str().unwrap_or("default");
            return format!("{addr} · detour={detour}");
        }
    }
    tag.to_owned()
}

fn value_strings(value: &Value) -> Vec<String> {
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
