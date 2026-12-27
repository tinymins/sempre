//! `OpenWrt`-specific `nftables` capture and `dnsmasq` rule-preview nodes.
use super::{
    model::{DnsRuleHit, DnsTraceNode, DnsTransportInfo, Provenance},
    preview::{PreviewContext, simple_rule_child},
};

pub(super) enum OpenwrtNextHop {
    Bypass,
    AdGuard(u16),
    Core,
}

pub(super) fn preview_openwrt_capture(
    domain: &str,
    qtype: &str,
    ctx: &PreviewContext<'_>,
) -> (DnsTraceNode, OpenwrtNextHop) {
    if let Some(early) = check_capture_bypass(qtype, ctx) {
        return (early, OpenwrtNextHop::Bypass);
    }
    let cap = ctx.capture.expect("checked above");
    let target_port = if ctx.active_dns_port != 0 {
        ctx.active_dns_port
    } else {
        cap.front_dns_port.unwrap_or(ctx.core_dns_port)
    };
    let to_adg =
        cap.front_dns_port.is_some() && !ctx.dns_fallback && target_port != ctx.core_dns_port;
    let scope = if cap.intercept_all_dns {
        "拦截全部 53 端口 DNS 请求"
    } else {
        "仅拦截发往路由器本机 IP:53 的请求"
    };
    let detail = if to_adg {
        format!("{scope} → 重定向至 AdGuard Home :{target_port}")
    } else if ctx.dns_fallback {
        format!("{scope} → 前置故障降级中，直接重定向至 sing-box :{target_port}")
    } else {
        format!("{scope} → 直接重定向至 sing-box :{target_port}")
    };
    let node = DnsTraceNode {
        id: format!("preview-cap-{qtype}"),
        component: "openwrt_capture",
        title: "OpenWrt DNS 透明接管 (nftables)".into(),
        status: if ctx.dns_fallback {
            "warning"
        } else {
            "passed"
        },
        provenance: Provenance::RuleInferred,
        ambiguous: false,
        detail,
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: Some(DnsRuleHit {
            source: "table inet sempre_capture".into(),
            expression: if cap.intercept_all_dns {
                "iifname @lan_devices meta l4proto { tcp, udp } th dport 53".into()
            } else {
                "iifname @lan_devices fib daddr type local th dport 53".into()
            },
            matched: Some(true),
            action: format!("redirect to :{target_port}"),
        }),
        transport: Some(DnsTransportInfo {
            server: format!("127.0.0.1:{target_port}"),
            protocol: "udp/tcp".into(),
            outbound_tag: None,
            proxy_chain: Vec::new(),
        }),
        response: None,
        evidence: vec![format!("intercept_all_dns={}", cap.intercept_all_dns)],
        children: Vec::new(),
    };
    let hop = if to_adg {
        OpenwrtNextHop::AdGuard(target_port)
    } else {
        OpenwrtNextHop::Core
    };
    (node, hop)
}

fn check_capture_bypass(qtype: &str, ctx: &PreviewContext<'_>) -> Option<DnsTraceNode> {
    let Some(cap) = ctx.capture else {
        return Some(simple_rule_child(
            &format!("preview-cap-{qtype}"),
            "openwrt_capture",
            "OpenWrt DNS 接管",
            "skipped",
            "capture",
            Some(false),
            "未读取到透明接管配置",
        ));
    };
    if !cap.enabled {
        return Some(simple_rule_child(
            &format!("preview-cap-{qtype}"),
            "openwrt_capture",
            "OpenWrt DNS 接管（已停用）",
            "skipped",
            "capture.enabled",
            Some(false),
            "透明接管关闭，LAN 查询由路由器默认 dnsmasq 处理",
        ));
    }
    if ctx.client_mac.is_some_and(|mac| {
        cap.bypass_macs
            .iter()
            .any(|item| item.eq_ignore_ascii_case(mac))
    }) {
        return Some(simple_rule_child(
            &format!("preview-cap-{qtype}"),
            "openwrt_capture",
            "OpenWrt DNS 接管 · 命中 MAC 绕过",
            "warning",
            "ether saddr @bypass_macs",
            Some(true),
            "客户端 MAC 在绕过列表中，DNS 不重定向至前置/内核",
        ));
    }
    None
}

pub(crate) fn preview_dnsmasq(domain: &str, qtype: &str, ctx: &PreviewContext<'_>) -> DnsTraceNode {
    if let Some(ip) = lookup_local_lease_or_host(domain, ctx.dhcp_leases, ctx.etc_hosts) {
        return simple_rule_child(
            &format!("preview-dnsmasq-{qtype}"),
            "dnsmasq",
            &format!("dnsmasq (:{}) · 命中本地主机/DHCP 租约", ctx.dnsmasq_port),
            "passed",
            domain,
            Some(true),
            &format!("命中 DHCP 租约或 /etc/hosts → {ip}（不向上游转发）"),
        );
    }
    let upstreams: Vec<String> = if ctx.dnsmasq_servers.is_empty() {
        ctx.resolv_auto_servers.to_vec()
    } else {
        ctx.dnsmasq_servers.to_vec()
    };
    let up_desc = if upstreams.is_empty() {
        "WAN 接口上级运营商 DNS".into()
    } else {
        upstreams.join(", ")
    };
    DnsTraceNode {
        id: format!("preview-dnsmasq-{qtype}"),
        component: "dnsmasq",
        title: format!("dnsmasq (:{}) → 国内/WAN 上游", ctx.dnsmasq_port),
        status: "info",
        provenance: Provenance::RuleInferred,
        ambiguous: false,
        detail: format!("未命中本地 DHCP 租约 → 转发至上游 DNS ({up_desc})"),
        query_name: Some(domain.into()),
        query_type: Some(qtype.into()),
        rule: None,
        transport: Some(DnsTransportInfo {
            server: up_desc,
            protocol: "udp".into(),
            outbound_tag: Some("DIRECT (WAN)".into()),
            proxy_chain: Vec::new(),
        }),
        response: None,
        evidence: Vec::new(),
        children: Vec::new(),
    }
}

fn lookup_local_lease_or_host(domain: &str, leases: &str, etc_hosts: &str) -> Option<String> {
    let clean = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let short = clean.strip_suffix(".lan").unwrap_or(&clean);
    for line in leases.lines() {
        let mut fields = line.split_whitespace();
        let (_exp, _mac) = (fields.next(), fields.next());
        let (Some(ip), Some(host)) = (fields.next(), fields.next()) else {
            continue;
        };
        if host != "*" && (host.eq_ignore_ascii_case(&clean) || host.eq_ignore_ascii_case(short)) {
            return Some(ip.to_owned());
        }
    }
    for line in etc_hosts.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        let mut fields = line.split_whitespace();
        let Some(ip) = fields.next() else { continue };
        if fields.any(|alias| alias.eq_ignore_ascii_case(&clean)) {
            return Some(ip.to_owned());
        }
    }
    None
}
