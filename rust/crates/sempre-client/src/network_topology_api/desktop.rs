//! Pure desktop (`macOS`, `Windows`, `Linux`) DNS and takeover topology builder.
use sempre_manager::DnsFrontendStatus;
use serde_json::Value;

use super::{
    core_dns::CoreDnsSummary,
    desktop_core::{append_desktop_core_and_egress, join_or_dash},
    model::{
        NetworkTopology, TakeoverVerificationRecord, TopologyEdge, TopologyIssue, TopologyMetric,
        TopologyNode, TopologyPlatform, TopologyRuntime, TopologyTakeoverHealth,
    },
};

#[allow(clippy::struct_excessive_bools)]
pub(crate) struct DesktopTopologyInput {
    pub os: &'static str,
    pub arch: &'static str,
    pub gateway_mode: bool,
    pub ipv6_default_route: bool,
    pub runtime_state: String,
    pub core_name: String,
    pub core_version: String,
    pub profile_name: String,
    pub config_revision: String,
    pub config_source: &'static str,
    pub dns_settings_enabled: bool,
    pub frontend_status: DnsFrontendStatus,
    pub system_primary_dns: Option<String>,
    pub core_config: Option<Value>,
    pub verified: Option<TakeoverVerificationRecord>,
}

pub(crate) fn build_desktop_topology(input: &DesktopTopologyInput) -> NetworkTopology {
    let core_dns = CoreDnsSummary::from_config(&input.core_name, input.core_config.as_ref());
    let core_running = input.runtime_state == "running";
    let fe_active = input.dns_settings_enabled && input.frontend_status.running;

    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut issues = Vec::new();

    append_desktop_clients(input, &mut nodes);
    let (takeover_node, takeover_health) =
        build_desktop_takeover_tier(input, fe_active, core_running, &core_dns, &mut issues);
    let takeover_id = takeover_node.id;
    nodes.push(takeover_node);
    connect_desktop_clients_to_takeover(input.gateway_mode, takeover_id, &mut edges);

    append_frontend_and_core_tiers(
        input,
        takeover_id,
        fe_active,
        core_running,
        &core_dns,
        &mut nodes,
        &mut edges,
        &mut issues,
    );

    NetworkTopology {
        platform: TopologyPlatform {
            os: input.os,
            arch: input.arch,
            openwrt: false,
            network_mode: if input.gateway_mode {
                "gateway"
            } else {
                "local"
            },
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
        takeover: takeover_health,
        original_system_dns: input.frontend_status.original_upstreams.clone(),
        nodes,
        edges,
        issues,
    }
}

fn append_desktop_clients(input: &DesktopTopologyInput, nodes: &mut Vec<TopologyNode>) {
    nodes.push(TopologyNode {
        id: "client.app",
        tier: 0,
        kind: "client",
        title: "本机应用与浏览器".into(),
        title_en: "Local Apps & Browsers".into(),
        subtitle: format!("{} ({})", input.os, input.arch),
        status: "healthy",
        simple_visible: true,
        scenarios: vec!["all", "cn", "foreign", "lan", "rewrite"],
        metrics: Vec::new(),
        rules_summary: vec!["本机所有进程发起的域名解析请求起点".into()],
        config_route: None,
        debug_entry: Some("system"),
    });
    if input.gateway_mode {
        nodes.push(TopologyNode {
            id: "client.lan",
            tier: 0,
            kind: "client",
            title: "局域网接入设备".into(),
            title_en: "LAN Gateway Clients".into(),
            subtitle: "Gateway mode".into(),
            status: "healthy",
            simple_visible: true,
            scenarios: vec!["all", "cn", "foreign", "lan"],
            metrics: Vec::new(),
            rules_summary: vec!["将网关/DNS 指向此 Linux 主机的局域网设备".into()],
            config_route: Some("/gateway"),
            debug_entry: None,
        });
    }
}

fn connect_desktop_clients_to_takeover(
    gateway_mode: bool,
    takeover_id: &'static str,
    edges: &mut Vec<TopologyEdge>,
) {
    edges.push(TopologyEdge {
        id: "e-app-takeover".into(),
        from: "client.app",
        to: takeover_id,
        semantic: "primary",
        active: true,
        simple_visible: true,
        label: "系统 DNS 请求".into(),
        label_en: "OS DNS query".into(),
        scenarios: vec!["all", "cn", "foreign", "lan", "rewrite"],
        detail: "应用程序调用系统解析器或直接发送 53 端口 DNS 报文".into(),
    });
    if gateway_mode {
        edges.push(TopologyEdge {
            id: "e-lan-takeover".into(),
            from: "client.lan",
            to: takeover_id,
            semantic: "primary",
            active: true,
            simple_visible: true,
            label: "LAN 53 端口转发".into(),
            label_en: "LAN port 53".into(),
            scenarios: vec!["all", "cn", "foreign", "lan"],
            detail: "局域网客户端 DNS 流量经网关透明捕获".into(),
        });
    }
}

fn describe_desktop_mechanism(
    input: &DesktopTopologyInput,
    sys_ns: &str,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    String,
) {
    match input.os {
        "windows" if input.arch == "x86_64" && input.dns_settings_enabled => (
            "windows.divert",
            "windows_windivert",
            "WinDivert 内核 DNS 拦截",
            "WinDivert Port 53 Capture",
            "UDP/TCP :53 -> Sempre 前置".into(),
        ),
        "windows" => (
            "windows.tun_dns",
            "windows_tun_dns",
            "Windows TUN DNS 劫持",
            "Windows TUN DNS Redirect",
            format!("系统 DNS ({sys_ns}) · 192.0.2.1"),
        ),
        "linux" => (
            "linux.nft_dns",
            "linux_nftables",
            if input.gateway_mode {
                "Linux 网关 nftables DNS 捕获"
            } else {
                "Linux 系统 DNS / nftables 接管"
            },
            "Linux System / nftables DNS",
            sys_ns.to_owned(),
        ),
        _ => {
            let p53 = match input.frontend_status.port_53.as_ref() {
                Some(s) if s.listening => " · 含 :53 兜底",
                Some(_) => " · 仅系统端口",
                None => "",
            };
            (
                "system.resolver",
                "macos_system_dns",
                "macOS 系统 DNS 接管",
                "macOS System DNS (scutil)",
                format!("{sys_ns}{p53}"),
            )
        }
    }
}

fn build_desktop_takeover_tier(
    input: &DesktopTopologyInput,
    fe_active: bool,
    core_running: bool,
    core_dns: &CoreDnsSummary,
    issues: &mut Vec<TopologyIssue>,
) -> (TopologyNode, TopologyTakeoverHealth) {
    let sys_ns = input
        .system_primary_dns
        .as_deref()
        .unwrap_or("OS resolver")
        .to_owned();
    let (id, mechanism, title, title_en, subtitle) = describe_desktop_mechanism(input, &sys_ns);

    if input.os == "macos"
        && fe_active
        && let Some(p53) = input.frontend_status.port_53.as_ref()
        && !p53.listening
    {
        issues.push(TopologyIssue {
            code: "macos_port53_unavailable",
            severity: "info",
            title: "本机 53 端口已被其他服务占用（系统 scutil 端口接管正常）".into(),
            title_en: "Local port 53 busy (primary scutil port takeover is active)".into(),
            detail: format!(
                "macOS 主系统解析器已通过高端口接管，但回环 127.0.0.1:53 未能监听（{}），硬编码直连 127.0.0.1:53 的个别工具不会经过前置 DNS。",
                p53.error
            ),
            node_id: Some(id),
            fix_route: Some("/dns"),
        });
    }

    let configured = input.dns_settings_enabled || core_dns.tun_hijacks_dns;
    let ready = fe_active || (core_running && core_dns.tun_hijacks_dns);
    let status = if ready {
        "healthy"
    } else if configured {
        "degraded"
    } else {
        "bypassed"
    };
    let node = TopologyNode {
        id,
        tier: 1,
        kind: "takeover",
        title: title.into(),
        title_en: title_en.into(),
        subtitle,
        status,
        simple_visible: true,
        scenarios: vec!["all", "cn", "foreign", "lan", "rewrite"],
        metrics: vec![TopologyMetric::new("当前主 DNS", "Primary NS", &sys_ns)],
        rules_summary: vec![format!("接管机制：{mechanism}")],
        config_route: Some("/dns"),
        debug_entry: Some("system"),
    };
    let health = TopologyTakeoverHealth {
        mechanism: if configured { mechanism } else { "disabled" },
        configured,
        component_ready: ready,
        verified: input.verified.as_ref().map(|v| v.verified),
        summary: if ready {
            "系统 DNS 接管组件已就绪".into()
        } else if configured {
            "已配置 DNS 接管，等待核心或前置启动".into()
        } else {
            "未启用 Sempre 前置 DNS 接管".into()
        },
        detail: input
            .verified
            .as_ref()
            .map_or_else(|| format!("primary={sys_ns}"), |v| v.detail.clone()),
        verified_at: input.verified.as_ref().map(|v| v.checked_at.clone()),
    };
    (node, health)
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn append_frontend_and_core_tiers(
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
    if input.dns_settings_enabled {
        let mode_label = if fe.mode.is_empty() {
            "rules-first"
        } else {
            fe.mode.as_str()
        };
        nodes.push(TopologyNode {
            id: "sempre.frontend",
            tier: 2,
            kind: "frontend",
            title: "Sempre 前置 DNS".into(),
            title_en: "Sempre Frontend DNS".into(),
            subtitle: format!("策略: {mode_label}"),
            status: if fe_active { "healthy" } else { "inactive" },
            simple_visible: true,
            scenarios: vec!["all", "cn", "foreign", "rewrite"],
            metrics: vec![
                TopologyMetric::new(
                    "国内域名规则",
                    "CN Rules",
                    fe.domestic_domain_count.to_string(),
                ),
                TopologyMetric::new("核心入口", "Core Upstream", &fe.core_upstream),
            ],
            rules_summary: vec![
                "顺序：自定义重写 → HTTPS 记录策略 → 域名规则集 → 国内直连 / 核心转发".into(),
                format!("直连上游：{}", join_or_dash(&fe.direct_upstreams)),
            ],
            config_route: Some("/dns"),
            debug_entry: Some("sempre_frontend"),
        });
        edges.push(TopologyEdge {
            id: "e-takeover-fe".into(),
            from: takeover_id,
            to: "sempre.frontend",
            semantic: "primary",
            active: fe_active,
            simple_visible: true,
            label: "本地接管转发".into(),
            label_en: "Intercepted DNS".into(),
            scenarios: vec!["all", "cn", "foreign", "rewrite"],
            detail: "所有被系统接管的 DNS 请求先进入 Sempre 前置解析器按规则分流".into(),
        });
        if !fe.last_error.is_empty() {
            issues.push(TopologyIssue {
                code: "frontend_dns_error",
                severity: "error",
                title: "Sempre 前置 DNS 最近报告了运行错误".into(),
                title_en: "Sempre Frontend DNS reported an error".into(),
                detail: fe.last_error.clone(),
                node_id: Some("sempre.frontend"),
                fix_route: Some("/dns"),
            });
        }
    }

    append_desktop_core_and_egress(
        input,
        takeover_id,
        fe_active,
        core_running,
        core_dns,
        nodes,
        edges,
        issues,
    );
}
