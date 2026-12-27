//! Desktop core DNS, `FakeIP` pool, and direct/tunnel upstream topology tiers.
use sempre_manager::DnsFrontendStatus;

use super::{
    core_dns::CoreDnsSummary,
    desktop::DesktopTopologyInput,
    model::{TopologyEdge, TopologyIssue, TopologyMetric, TopologyNode},
};

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn append_desktop_core_and_egress(
    input: &DesktopTopologyInput,
    takeover_id: &'static str,
    fe_active: bool,
    core_running: bool,
    core_dns: &CoreDnsSummary,
    nodes: &mut Vec<TopologyNode>,
    edges: &mut Vec<TopologyEdge>,
    issues: &mut Vec<TopologyIssue>,
) {
    let fe = &input.frontend_status;
    let core_label = if input.core_name.is_empty() {
        "受管核心 DNS".into()
    } else {
        format!("{} DNS", input.core_name)
    };
    nodes.push(TopologyNode {
        id: "core.dns",
        tier: 3,
        kind: "core",
        title: core_label,
        title_en: "Managed Core DNS".into(),
        subtitle: if fe.core_upstream.is_empty() {
            input.runtime_state.clone()
        } else {
            fe.core_upstream.clone()
        },
        status: if core_running && core_dns.present {
            "healthy"
        } else {
            "inactive"
        },
        simple_visible: true,
        scenarios: vec!["all", "foreign", "cn"],
        metrics: vec![TopologyMetric::new(
            "DNS 规则数",
            "DNS Rules",
            core_dns.rule_count.to_string(),
        )],
        rules_summary: vec![
            format!("配置来源：{}", input.config_source),
            format!("远程上游：{}", remote_labels(core_dns)),
        ],
        config_route: Some("/subscriptions"),
        debug_entry: Some("core"),
    });

    if input.dns_settings_enabled {
        edges.push(TopologyEdge {
            id: "e-fe-core".into(),
            from: "sempre.frontend",
            to: "core.dns",
            semantic: "primary",
            active: fe_active && core_running,
            simple_visible: true,
            label: "非国内 / 默认转发".into(),
            label_en: "Foreign / default".into(),
            scenarios: vec!["all", "foreign"],
            detail: "未命中国内直连或本地重写规则的域名，转发至受管核心处理 FakeIP 与远程解析"
                .into(),
        });
    } else {
        edges.push(TopologyEdge {
            id: "e-takeover-core".into(),
            from: takeover_id,
            to: "core.dns",
            semantic: if core_dns.tun_hijacks_dns {
                "primary"
            } else {
                "bypass"
            },
            active: core_running && core_dns.tun_hijacks_dns,
            simple_visible: true,
            label: "TUN DNS 捕获".into(),
            label_en: "TUN DNS hijack".into(),
            scenarios: vec!["all", "cn", "foreign"],
            detail: "前置 DNS 关闭时，仅在核心开启 TUN DNS 劫持时由核心直接接管".into(),
        });
    }

    if let Some(fake_cidr) = core_dns.fakeip_display() {
        if input.os == "windows" && !input.ipv6_default_route && core_dns.fakeip_v6.is_none() {
            issues.push(TopologyIssue {
                code: "windows_ipv6_fakeip_stripped",
                severity: "info",
                title: "当前主机无 IPv6 默认路由，已自动停用 IPv6 FakeIP 避免连接超时".into(),
                title_en: "IPv6 FakeIP disabled automatically (no IPv6 default route)".into(),
                detail: format!("运行时生效配置仅保留 IPv4 FakeIP ({fake_cidr})。"),
                node_id: Some("core.dns.fakeip"),
                fix_route: None,
            });
        }
        nodes.push(TopologyNode {
            id: "core.dns.fakeip",
            tier: 4,
            kind: "core",
            title: "FakeIP 虚拟地址池".into(),
            title_en: "FakeIP Address Pool".into(),
            subtitle: fake_cidr.clone(),
            status: if core_running { "healthy" } else { "inactive" },
            simple_visible: true,
            scenarios: vec!["all", "foreign"],
            metrics: vec![TopologyMetric::new("地址段", "CIDR", fake_cidr)],
            rules_summary: vec!["立即合成虚拟 IP 返回应用，后续连接在核心内按域名分流".into()],
            config_route: None,
            debug_entry: None,
        });
        edges.push(TopologyEdge {
            id: "e-core-fakeip".into(),
            from: "core.dns",
            to: "core.dns.fakeip",
            semantic: "fakeip",
            active: core_running,
            simple_visible: true,
            label: "A/AAAA 合成 FakeIP".into(),
            label_en: "Synthesize FakeIP".into(),
            scenarios: vec!["all", "foreign"],
            detail: "代理域名直接返回 FakeIP，避免本地等待远端 DNS 往返".into(),
        });
    }

    append_desktop_upstreams(fe, fe_active, core_running, core_dns, nodes, edges);
}

fn append_desktop_upstreams(
    fe: &DnsFrontendStatus,
    fe_active: bool,
    core_running: bool,
    core_dns: &CoreDnsSummary,
    nodes: &mut Vec<TopologyNode>,
    edges: &mut Vec<TopologyEdge>,
) {
    let direct_list = if fe.direct_upstreams.is_empty() {
        core_dns.local_servers.clone()
    } else {
        fe.direct_upstreams.clone()
    };
    if !direct_list.is_empty() {
        nodes.push(TopologyNode {
            id: "upstream.direct",
            tier: 4,
            kind: "upstream",
            title: "国内 / 直连上游 DNS".into(),
            title_en: "Domestic / Direct DNS".into(),
            subtitle: join_or_dash(&direct_list),
            status: "healthy",
            simple_visible: true,
            scenarios: vec!["all", "cn", "lan"],
            metrics: Vec::new(),
            rules_summary: direct_list,
            config_route: Some("/dns"),
            debug_entry: None,
        });
        if fe.direct_upstreams.is_empty() {
            edges.push(TopologyEdge {
                id: "e-core-direct".into(),
                from: "core.dns",
                to: "upstream.direct",
                semantic: "domestic",
                active: core_running,
                simple_visible: true,
                label: "国内规则直连".into(),
                label_en: "Domestic rule".into(),
                scenarios: vec!["all", "cn"],
                detail: "核心内置国内 DNS 规则转发至直连上游".into(),
            });
        } else {
            edges.push(TopologyEdge {
                id: "e-fe-direct".into(),
                from: "sempre.frontend",
                to: "upstream.direct",
                semantic: "domestic",
                active: fe_active,
                simple_visible: true,
                label: "国内域名直连解析".into(),
                label_en: "Domestic direct".into(),
                scenarios: vec!["all", "cn"],
                detail: "命中国内域名规则集时直接请求直连 DNS 获取真实国内 CDN IP".into(),
            });
        }
    }

    if !core_dns.remote_servers.is_empty() {
        nodes.push(TopologyNode {
            id: "upstream.tunnel",
            tier: 4,
            kind: "upstream",
            title: "远程加密 DNS (经代理)".into(),
            title_en: "Remote Encrypted DNS".into(),
            subtitle: remote_labels(core_dns),
            status: if core_running { "healthy" } else { "inactive" },
            simple_visible: false,
            scenarios: vec!["all", "foreign"],
            metrics: Vec::new(),
            rules_summary: core_dns
                .remote_servers
                .iter()
                .map(|r| r.label.clone())
                .collect(),
            config_route: Some("/proxies"),
            debug_entry: None,
        });
        edges.push(TopologyEdge {
            id: "e-core-tunnel".into(),
            from: "core.dns",
            to: "upstream.tunnel",
            semantic: "tunnel",
            active: core_running,
            simple_visible: false,
            label: "代理隧道解析".into(),
            label_en: "Via proxy outbound".into(),
            scenarios: vec!["all", "foreign"],
            detail: "核心在需要真实远端记录时通过代理节点请求加密 DoH/DoT 上游".into(),
        });
    }
}

pub(super) fn remote_labels(core_dns: &CoreDnsSummary) -> String {
    let items: Vec<&str> = core_dns
        .remote_servers
        .iter()
        .take(2)
        .map(|r| r.label.as_str())
        .collect();
    if items.is_empty() {
        "—".into()
    } else {
        items.join(", ")
    }
}

pub(super) fn join_or_dash(items: &[String]) -> String {
    if items.is_empty() {
        "—".into()
    } else {
        items.iter().take(2).cloned().collect::<Vec<_>>().join(", ")
    }
}
