//! Pure `OpenWrt` (`OhMyWrt`, `ImmortalWrt`, vanilla `OpenWrt`) DNS and capture topology builder.
use sempre_transparent::CaptureSettings;
use serde_json::Value;

use super::{
    core_dns::CoreDnsSummary,
    model::{
        NetworkTopology, TakeoverVerificationRecord, TopologyEdge, TopologyIssue, TopologyMetric,
        TopologyNode, TopologyPlatform, TopologyRuntime, TopologyTakeoverHealth,
    },
    openwrt_downstream::{append_openwrt_dnsmasq_and_wan, map_openwrt_report_issues},
};
use crate::capture_api::topology::DnsTopologyReport;

#[allow(clippy::struct_excessive_bools)]
pub(crate) struct OpenwrtTopologyInput {
    pub arch: &'static str,
    pub ipv6_default_route: bool,
    pub runtime_state: String,
    pub core_name: String,
    pub core_version: String,
    pub profile_name: String,
    pub config_revision: String,
    pub config_source: &'static str,
    pub capture: CaptureSettings,
    pub capture_active: bool,
    pub active_dns_port: u16,
    pub core_dns_port: u16,
    pub dns_fallback: bool,
    pub dns_fallback_reason: String,
    pub dns_report: DnsTopologyReport,
    pub adguard_lan_split: bool,
    pub adguard_filter_count: usize,
    pub resolv_auto_servers: Vec<String>,
    pub router_resolv_dns: Option<String>,
    pub core_config: Option<Value>,
    pub verified: Option<TakeoverVerificationRecord>,
}

pub(crate) fn build_openwrt_topology(input: &OpenwrtTopologyInput) -> NetworkTopology {
    let core_dns = CoreDnsSummary::from_config(&input.core_name, input.core_config.as_ref());
    let core_running = input.runtime_state == "running";
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut issues = Vec::new();

    append_openwrt_clients_and_capture(input, &mut nodes, &mut edges);
    append_openwrt_adguard_and_core(
        input,
        core_running,
        &core_dns,
        &mut nodes,
        &mut edges,
        &mut issues,
    );
    append_openwrt_dnsmasq_and_wan(
        input,
        core_running,
        &core_dns,
        &mut nodes,
        &mut edges,
        &mut issues,
    );
    map_openwrt_report_issues(input, &mut issues);

    let ready = input.capture.enabled && input.capture_active && core_running;
    let takeover = TopologyTakeoverHealth {
        mechanism: if input.capture.enabled {
            "openwrt_nftables"
        } else {
            "disabled"
        },
        configured: input.capture.enabled,
        component_ready: ready && !input.dns_fallback,
        verified: input.verified.as_ref().map(|v| v.verified),
        summary: if !input.capture.enabled {
            "OpenWrt 透明接管已关闭".into()
        } else if input.dns_fallback {
            format!(
                "前置 DNS 故障自动降级中（直达 sing-box :{}）",
                input.core_dns_port
            )
        } else if ready {
            format!("nftables 正在接管 LAN DNS → :{}", input.active_dns_port)
        } else {
            "已配置透明接管，等待 nftables 或 sing-box 就绪".into()
        },
        detail: format!(
            "intercept_all_dns={}; active_dns_port={}; fallback={}",
            input.capture.intercept_all_dns, input.active_dns_port, input.dns_fallback
        ),
        verified_at: input.verified.as_ref().map(|v| v.checked_at.clone()),
    };

    NetworkTopology {
        platform: TopologyPlatform {
            os: "openwrt",
            arch: input.arch,
            openwrt: true,
            network_mode: "gateway",
            ipv6_default_route: input.ipv6_default_route,
        },
        runtime: TopologyRuntime {
            state: input.runtime_state.clone(),
            core: input.core_name.clone(),
            core_version: input.core_version.clone(),
            profile_name: input.profile_name.clone(),
            config_revision: input.config_revision.clone(),
            config_source: input.config_source,
        },
        takeover,
        original_system_dns: input.resolv_auto_servers.clone(),
        nodes,
        edges,
        issues,
    }
}

fn append_openwrt_clients_and_capture(
    input: &OpenwrtTopologyInput,
    nodes: &mut Vec<TopologyNode>,
    edges: &mut Vec<TopologyEdge>,
) {
    nodes.push(TopologyNode {
        id: "client.lan",
        tier: 0,
        kind: "client",
        title: "局域网终端设备".into(),
        title_en: "LAN Client Devices".into(),
        subtitle: if input.capture.lan_interfaces.is_empty() {
            "br-lan".into()
        } else {
            input.capture.lan_interfaces.join(", ")
        },
        status: "healthy",
        simple_visible: true,
        scenarios: vec!["all", "cn", "foreign", "adblock", "lan", "fallback"],
        metrics: vec![TopologyMetric::new(
            "绕过设备",
            "Bypass MACs",
            input.capture.bypass_macs.len().to_string(),
        )],
        rules_summary: vec!["手机、电脑、电视等局域网设备发出的 53 端口 DNS 请求".into()],
        config_route: Some("/routing-rules"),
        debug_entry: Some("lan_chain"),
    });
    let r_dns = input
        .router_resolv_dns
        .as_deref()
        .unwrap_or("127.0.0.1:53")
        .to_owned();
    nodes.push(TopologyNode {
        id: "client.router",
        tier: 0,
        kind: "client",
        title: "路由器本机进程".into(),
        title_en: "Router Local Processes".into(),
        subtitle: format!("/etc/resolv.conf ({r_dns})"),
        status: "healthy",
        simple_visible: false,
        scenarios: vec!["all", "lan", "cn"],
        metrics: Vec::new(),
        rules_summary: vec!["路由器自身进程不经过 nftables LAN prerouting 劫持".into()],
        config_route: None,
        debug_entry: Some("system"),
    });

    let cap_status = if !input.capture.enabled {
        "bypassed"
    } else if input.dns_fallback {
        "degraded"
    } else if input.capture_active {
        "healthy"
    } else {
        "inactive"
    };
    nodes.push(TopologyNode {
        id: "openwrt.capture",
        tier: 1,
        kind: "takeover",
        title: "nftables DNS 透明接管".into(),
        title_en: "nftables DNS Redirect".into(),
        subtitle: format!("TCP/UDP :53 → :{}", input.active_dns_port),
        status: cap_status,
        simple_visible: true,
        scenarios: vec!["all", "cn", "foreign", "adblock", "lan", "fallback"],
        metrics: vec![TopologyMetric::new(
            "全端口 53 劫持",
            "Intercept All :53",
            if input.capture.intercept_all_dns {
                "开启"
            } else {
                "仅本机 IP"
            },
        )],
        rules_summary: vec![
            "table inet sempre_capture · prerouting redirect".into(),
            format!("当前活动目标端口：:{}", input.active_dns_port),
        ],
        config_route: Some("/routing-rules"),
        debug_entry: Some("lan_chain"),
    });
    edges.push(TopologyEdge {
        id: "e-lan-capture".into(),
        from: "client.lan",
        to: "openwrt.capture",
        semantic: if input.capture.enabled {
            "primary"
        } else {
            "bypass"
        },
        active: input.capture.enabled,
        simple_visible: true,
        label: "LAN 53 端口劫持".into(),
        label_en: "Port 53 redirect".into(),
        scenarios: vec!["all", "cn", "foreign", "adblock", "lan", "fallback"],
        detail: "拦截局域网设备发往任意（或网关）53 端口的明文 DNS 查询".into(),
    });
}

#[allow(clippy::too_many_lines)]
fn append_openwrt_adguard_and_core(
    input: &OpenwrtTopologyInput,
    core_running: bool,
    core_dns: &CoreDnsSummary,
    nodes: &mut Vec<TopologyNode>,
    edges: &mut Vec<TopologyEdge>,
    issues: &mut Vec<TopologyIssue>,
) {
    let adg = &input.dns_report.adguard;
    let front_linked = input
        .capture
        .front_dns_port
        .is_some_and(|p| p != input.core_dns_port);
    if adg.detected || front_linked {
        let port = input.capture.front_dns_port.or(adg.port).unwrap_or(5553);
        let status = if !front_linked {
            "bypassed"
        } else if input.dns_fallback || !adg.listening {
            "degraded"
        } else {
            "healthy"
        };
        let mut summary = adg.upstreams.clone();
        if let Some(ext) = adg.upstream_dns_file.as_ref() {
            summary.insert(0, format!("外部上游文件: {ext}"));
        }
        nodes.push(TopologyNode {
            id: "adguard",
            tier: 2,
            kind: "frontend",
            title: "AdGuard Home".into(),
            title_en: "AdGuard Home".into(),
            subtitle: format!(":{port}"),
            status,
            simple_visible: front_linked || adg.detected,
            scenarios: vec!["all", "cn", "foreign", "adblock", "lan", "rewrite"],
            metrics: vec![TopologyMetric::new(
                "过滤清单",
                "Filter Lists",
                input.adguard_filter_count.to_string(),
            )],
            rules_summary: summary,
            config_route: Some("/routing-rules"),
            debug_entry: Some("adguard"),
        });
        if front_linked {
            edges.push(TopologyEdge {
                id: "e-cap-adg".into(),
                from: "openwrt.capture",
                to: "adguard",
                semantic: "primary",
                active: input.capture.enabled && !input.dns_fallback,
                simple_visible: true,
                label: format!("前置过滤 :{port}"),
                label_en: format!("Front DNS :{port}"),
                scenarios: vec!["all", "cn", "foreign", "adblock", "lan", "rewrite"],
                detail: "优先进入 AdGuard Home 执行去广告、重写及局域网域名分流".into(),
            });
            edges.push(TopologyEdge {
                id: "e-cap-core-fallback".into(),
                from: "openwrt.capture",
                to: "core.dns",
                semantic: "fallback",
                active: input.capture.enabled && input.dns_fallback,
                simple_visible: input.dns_fallback,
                label: if input.dns_fallback {
                    "故障降级直达 (生效中)".into()
                } else {
                    "守护探针故障降级备选".into()
                },
                label_en: "Watchdog fallback".into(),
                scenarios: vec!["all", "fallback"],
                detail: "当前置 AdGuard Home 连续无响应时，Sempre 自动改写 nftables 直达 sing-box"
                    .into(),
            });
            edges.push(TopologyEdge {
                id: "e-adg-core".into(),
                from: "adguard",
                to: "core.dns",
                semantic: "primary",
                active: adg.points_to_core && !input.dns_fallback,
                simple_visible: true,
                label: format!("默认上游 127.0.0.1:{}", input.core_dns_port),
                label_en: format!("Upstream :{}", input.core_dns_port),
                scenarios: vec!["all", "cn", "foreign"],
                detail: "放行后的常规域名转发至 sing-box DNS 执行国内外与 FakeIP 分流".into(),
            });
        }
    } else {
        edges.push(TopologyEdge {
            id: "e-cap-core".into(),
            from: "openwrt.capture",
            to: "core.dns",
            semantic: "primary",
            active: input.capture.enabled,
            simple_visible: true,
            label: format!("直达 sing-box :{}", input.core_dns_port),
            label_en: format!("Direct :{}", input.core_dns_port),
            scenarios: vec!["all", "cn", "foreign", "lan"],
            detail: "未配置前置 AdGuard Home，LAN DNS 直接重定向至 sing-box".into(),
        });
    }

    let bad_core = !input.core_name.is_empty() && input.core_name != "sing-box";
    if bad_core {
        issues.push(TopologyIssue {
            code: "openwrt_unsupported_core",
            severity: "error",
            title: format!(
                "OpenWrt 仅支持 sing-box 内核（当前为 `{}`）",
                input.core_name
            ),
            title_en: "OpenWrt supports sing-box only".into(),
            detail: "请切换回 sing-box 内核以匹配 OpenWrt TProxy 与 DNS 透明接管契约。".into(),
            node_id: Some("core.dns"),
            fix_route: Some("/management"),
        });
    }
    nodes.push(TopologyNode {
        id: "core.dns",
        tier: 3,
        kind: "core",
        title: "sing-box DNS".into(),
        title_en: "sing-box DNS".into(),
        subtitle: format!("127.0.0.1:{}", input.core_dns_port),
        status: if bad_core {
            "error"
        } else if core_running {
            "healthy"
        } else {
            "inactive"
        },
        simple_visible: true,
        scenarios: vec!["all", "cn", "foreign", "fallback"],
        metrics: vec![TopologyMetric::new(
            "DNS 规则数",
            "DNS Rules",
            core_dns.rule_count.to_string(),
        )],
        rules_summary: vec![
            format!(
                "HTTPS 记录拒绝：{}",
                if core_dns.rejects_https { "是" } else { "否" }
            ),
            format!("配置来源：{}", input.config_source),
        ],
        config_route: Some("/subscriptions"),
        debug_entry: Some("core"),
    });

    if let Some(fake_cidr) = core_dns.fakeip_display() {
        nodes.push(TopologyNode {
            id: "core.dns.fakeip",
            tier: 4,
            kind: "core",
            title: "FakeIP 地址池".into(),
            title_en: "FakeIP Pool".into(),
            subtitle: fake_cidr.clone(),
            status: if core_running { "healthy" } else { "inactive" },
            simple_visible: true,
            scenarios: vec!["all", "foreign"],
            metrics: Vec::new(),
            rules_summary: vec![format!(
                "国外/代理域名合成 {fake_cidr} → 后续经 TProxy 分流"
            )],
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
            label: "国外域名 → FakeIP".into(),
            label_en: "Foreign → FakeIP".into(),
            scenarios: vec!["all", "foreign"],
            detail: "非国内域名直接分配 FakeIP 返回客户端，业务流量进入 TProxy 按域名代理出站"
                .into(),
        });
    }
}
