//! Cross-platform zero-packet DNS rule-tree preview orchestrator.
use sempre_transparent::CaptureSettings;
use serde_json::Value;

pub(crate) use super::preview_openwrt::preview_dnsmasq;
use super::{
    model::{
        DnsQueryTrace, DnsRuleHit, DnsTraceNode, DnsTraceReport, DnsTransportInfo, Provenance,
    },
    preview_adguard::{AdgPreviewOutcome, preview_adguard_yaml},
    preview_core_other::preview_core_dns,
    preview_openwrt::{OpenwrtNextHop, preview_openwrt_capture},
};

pub(crate) type FrontendPreviewFn<'a> = &'a dyn Fn(&str, &str) -> Vec<sempre_dns::FrontendRuleStep>;

pub(crate) struct PreviewContext<'a> {
    pub openwrt: bool,
    pub entry: &'a str,
    pub custom_dns: &'a str,
    pub system_nameserver: Option<&'a str>,
    pub capture: Option<&'a CaptureSettings>,
    pub dns_fallback: bool,
    pub active_dns_port: u16,
    pub core_dns_port: u16,
    pub client_mac: Option<&'a str>,
    pub adguard_yaml: Option<&'a str>,
    pub dnsmasq_port: u16,
    pub dnsmasq_servers: &'a [String],
    pub resolv_auto_servers: &'a [String],
    pub dhcp_leases: &'a str,
    pub etc_hosts: &'a str,
    pub core_config: Option<&'a Value>,
    pub frontend_steps: Option<FrontendPreviewFn<'a>>,
}

#[cfg(test)]
pub(crate) fn build_preview_report(
    domain: &str,
    is_ip_literal: bool,
    query_types: &[String],
    ctx: &PreviewContext<'_>,
) -> DnsTraceReport {
    build_preview_report_for_core(domain, is_ip_literal, query_types, ctx, None)
}

pub(crate) fn build_preview_report_for_core(
    domain: &str,
    is_ip_literal: bool,
    query_types: &[String],
    ctx: &PreviewContext<'_>,
    core_name: Option<&str>,
) -> DnsTraceReport {
    if is_ip_literal {
        let node = simple_rule_child(
            "preview-ip",
            "client",
            "目标已是 IP 字面量",
            "skipped",
            domain,
            Some(false),
            "目标本身是 IP 地址，不会触发任何 DNS 解析规则；可直接查看下方代理链路。",
        );
        return DnsTraceReport {
            mode: "preview",
            domain: domain.into(),
            is_ip_literal: true,
            entry: "preview".into(),
            query_types: Vec::new(),
            queries: vec![DnsQueryTrace {
                query_name: domain.into(),
                query_type: "IP".into(),
                elapsed_ms: 0,
                client: None,
                observed_at: None,
                final_response: None,
                nodes: vec![node],
            }],
            comparisons: Vec::new(),
            findings: Vec::new(),
        };
    }

    let queries = query_types
        .iter()
        .map(|qtype| DnsQueryTrace {
            query_name: domain.into(),
            query_type: qtype.clone(),
            elapsed_ms: 0,
            client: None,
            observed_at: None,
            final_response: None,
            nodes: build_preview_nodes_for_qtype(domain, qtype, ctx, core_name),
        })
        .collect();

    let resolved_entry = if ctx.entry.trim().is_empty() {
        "preview"
    } else {
        ctx.entry.trim()
    };

    DnsTraceReport {
        mode: "preview",
        domain: domain.into(),
        is_ip_literal: false,
        entry: resolved_entry.into(),
        query_types: query_types.to_vec(),
        queries,
        comparisons: Vec::new(),
        findings: Vec::new(),
    }
}

fn build_preview_nodes_for_qtype(
    domain: &str,
    qtype: &str,
    ctx: &PreviewContext<'_>,
    core_name: Option<&str>,
) -> Vec<DnsTraceNode> {
    match ctx.entry.trim() {
        "custom" => return vec![build_custom_preview_node(domain, qtype, ctx.custom_dns)],
        "dnsmasq" => return vec![preview_dnsmasq(domain, qtype, ctx)],
        "core" => {
            let mut out = Vec::new();
            append_core_preview(domain, qtype, ctx, core_name, &mut out);
            return out;
        }
        "adguard" => return preview_from_adguard(domain, qtype, ctx, core_name),
        "system" => return preview_from_system(domain, qtype, ctx, core_name),
        _ => {}
    }

    let mut nodes = Vec::new();
    if ctx.openwrt {
        let (capture_node, next_hop) = preview_openwrt_capture(domain, qtype, ctx);
        nodes.push(capture_node);
        match next_hop {
            OpenwrtNextHop::Bypass => return nodes,
            OpenwrtNextHop::AdGuard(port) => {
                let (adg_node, adg_outcome) =
                    preview_adguard_yaml(domain, qtype, port, ctx.adguard_yaml, ctx.core_dns_port);
                nodes.push(adg_node);
                match adg_outcome {
                    AdgPreviewOutcome::Terminated => return nodes,
                    AdgPreviewOutcome::Dnsmasq => {
                        nodes.push(preview_dnsmasq(domain, qtype, ctx));
                        return nodes;
                    }
                    AdgPreviewOutcome::Core => {}
                }
            }
            OpenwrtNextHop::Core => {}
        }
        append_core_preview(domain, qtype, ctx, core_name, &mut nodes);
        return nodes;
    }

    if let Some(frontend_fn) = ctx.frontend_steps {
        let (fe_node, forwards_to_core) = build_frontend_preview_node(domain, qtype, frontend_fn);
        nodes.push(fe_node);
        if !forwards_to_core {
            return nodes;
        }
    }
    append_core_preview(domain, qtype, ctx, core_name, &mut nodes);
    nodes
}

fn append_core_preview(
    domain: &str,
    qtype: &str,
    ctx: &PreviewContext<'_>,
    core_name: Option<&str>,
    nodes: &mut Vec<DnsTraceNode>,
) {
    if let Some((core_node, touches_local_dnsmasq)) =
        preview_core_dns(domain, qtype, core_name, ctx.core_config)
    {
        nodes.push(core_node);
        if ctx.openwrt && touches_local_dnsmasq {
            nodes.push(preview_dnsmasq(domain, qtype, ctx));
        }
    }
}

fn preview_from_adguard(
    domain: &str,
    qtype: &str,
    ctx: &PreviewContext<'_>,
    core_name: Option<&str>,
) -> Vec<DnsTraceNode> {
    let adg_port = ctx.capture.and_then(|c| c.front_dns_port).unwrap_or(5553);
    let (adg_node, outcome) =
        preview_adguard_yaml(domain, qtype, adg_port, ctx.adguard_yaml, ctx.core_dns_port);
    let mut nodes = vec![adg_node];
    match outcome {
        AdgPreviewOutcome::Terminated => {}
        AdgPreviewOutcome::Dnsmasq => nodes.push(preview_dnsmasq(domain, qtype, ctx)),
        AdgPreviewOutcome::Core => append_core_preview(domain, qtype, ctx, core_name, &mut nodes),
    }
    nodes
}

fn preview_from_system(
    domain: &str,
    qtype: &str,
    ctx: &PreviewContext<'_>,
    core_name: Option<&str>,
) -> Vec<DnsTraceNode> {
    let ns = ctx.system_nameserver.unwrap_or(if ctx.openwrt {
        "/etc/resolv.conf"
    } else {
        "OS resolver"
    });
    let mut nodes = vec![DnsTraceNode {
        id: format!("preview-sys-{qtype}"),
        component: "system_resolver",
        title: format!("系统默认 DNS ({ns})"),
        status: "info",
        provenance: Provenance::RuleInferred,
        ambiguous: false,
        detail: if ctx.openwrt {
            format!("路由器本机进程通过 `{ns}` 解析，不经过 nftables LAN prerouting 劫持")
        } else {
            format!("操作系统当前主 DNS 指向 `{ns}`")
        },
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: Some(DnsTransportInfo {
            server: ns.into(),
            protocol: "dns".into(),
            outbound_tag: None,
            proxy_chain: Vec::new(),
        }),
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }];
    if ctx.openwrt
        && (ns.starts_with("127.0.0.1") || ns == "/etc/resolv.conf")
        && ctx.dnsmasq_port == 53
    {
        nodes.push(preview_dnsmasq(domain, qtype, ctx));
    } else if !ctx.openwrt
        && let Some(frontend_fn) = ctx.frontend_steps
        && (ns.starts_with("127.0.0.1")
            || ns.starts_with("[::1]")
            || ns.starts_with("192.0.2.1")
            || ns == "OS resolver")
    {
        let (fe_node, forwards_to_core) = build_frontend_preview_node(domain, qtype, frontend_fn);
        nodes.push(fe_node);
        if forwards_to_core {
            append_core_preview(domain, qtype, ctx, core_name, &mut nodes);
        }
    }
    nodes
}

fn build_custom_preview_node(domain: &str, qtype: &str, custom_dns: &str) -> DnsTraceNode {
    DnsTraceNode {
        id: format!("preview-custom-{qtype}"),
        component: "custom_dns",
        title: format!("直连自定义 DNS ({custom_dns})"),
        status: "info",
        provenance: Provenance::RuleInferred,
        ambiguous: false,
        detail: format!("直接向 `{custom_dns}` 发送查询，绕过本机/路由器本地 DNS 分流规则"),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: Some(DnsTransportInfo {
            server: custom_dns.into(),
            protocol: if custom_dns.starts_with("https://") {
                "doh".into()
            } else if custom_dns.starts_with("tls://") {
                "dot".into()
            } else {
                "dns".into()
            },
            outbound_tag: None,
            proxy_chain: Vec::new(),
        }),
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }
}

fn build_frontend_preview_node(
    domain: &str,
    qtype: &str,
    frontend_fn: FrontendPreviewFn<'_>,
) -> (DnsTraceNode, bool) {
    let raw_steps = frontend_fn(domain, qtype);
    let forwards_to_core = raw_steps.last().is_some_and(|step| step.forwards_to_core);
    let children = raw_steps
        .iter()
        .enumerate()
        .map(|(idx, step)| {
            let detail = match step.matched {
                Some(true) => format!("命中 → {}", step.action),
                Some(false) => "未命中 → 继续下一条".into(),
                None => format!("等待真实本地响应判断 → {}", step.action),
            };
            simple_rule_child(
                &format!("preview-fe-{qtype}-{idx}"),
                "sempre_frontend",
                &format!("#{:02} {}", idx + 1, step.expression),
                match step.matched {
                    Some(true) => "passed",
                    Some(false) => "skipped",
                    None => "info",
                },
                &step.expression,
                step.matched,
                &detail,
            )
        })
        .collect();
    let node = DnsTraceNode {
        id: format!("preview-fe-{qtype}"),
        component: "sempre_frontend",
        title: "Sempre 前置 DNS · 规则推演".into(),
        status: "info",
        provenance: Provenance::RuleInferred,
        ambiguous: false,
        detail: if forwards_to_core {
            "前置未直接终结或需回退至受管核心，继续进入核心 DNS 规则推演".into()
        } else {
            "查询已在 Sempre 前置 DNS 终结（重写/拒绝/直连上游），不再转发至核心 DNS".into()
        },
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: None,
        response: None,
        evidence: Vec::new(),
        children,
    };
    (node, forwards_to_core)
}

pub(super) fn simple_rule_child(
    id: &str,
    component: &'static str,
    title: &str,
    status: &'static str,
    expression: &str,
    matched: Option<bool>,
    action: &str,
) -> DnsTraceNode {
    DnsTraceNode {
        id: id.into(),
        component,
        title: title.into(),
        status,
        provenance: Provenance::RuleInferred,
        ambiguous: false,
        detail: action.into(),
        query_name: None,
        query_type: None,
        rule: Some(DnsRuleHit {
            source: component.into(),
            expression: expression.into(),
            matched,
            action: action.into(),
        }),
        transport: None,
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }
}
