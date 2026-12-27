//! `OpenWrt` downstream `dnsmasq`, WAN/tunnel upstreams, and topology diagnostic issue mapper.
use super::{
    core_dns::CoreDnsSummary,
    model::{TopologyEdge, TopologyIssue, TopologyMetric, TopologyNode},
    openwrt::OpenwrtTopologyInput,
};

#[allow(clippy::too_many_lines)]
pub(super) fn append_openwrt_dnsmasq_and_wan(
    input: &OpenwrtTopologyInput,
    core_running: bool,
    core_dns: &CoreDnsSummary,
    nodes: &mut Vec<TopologyNode>,
    edges: &mut Vec<TopologyEdge>,
    issues: &mut Vec<TopologyIssue>,
) {
    let dm = &input.dns_report.dnsmasq;
    let dm_status = if dm.loop_detected {
        "error"
    } else if dm.listening {
        "healthy"
    } else {
        "inactive"
    };
    nodes.push(TopologyNode {
        id: "dnsmasq",
        tier: 3,
        kind: "local_resolver",
        title: "dnsmasq (本地 / 国内出口)".into(),
        title_en: "dnsmasq (LAN & Domestic)".into(),
        subtitle: format!("127.0.0.1:{}", dm.port),
        status: dm_status,
        simple_visible: true,
        scenarios: vec!["all", "cn", "lan"],
        metrics: vec![TopologyMetric::new("监听端口", "Port", dm.port.to_string())],
        rules_summary: vec![
            "负责本地 DHCP 主机名 (.lan) 与国内上游转发".into(),
            format!(
                "上游: {}",
                if dm.servers.is_empty() {
                    input.resolv_auto_servers.join(", ")
                } else {
                    dm.servers.join(", ")
                }
            ),
        ],
        config_route: Some("/routing-rules"),
        debug_entry: (dm.port != 0).then_some("dnsmasq"),
    });

    edges.push(TopologyEdge {
        id: "e-router-dnsmasq".into(),
        from: "client.router",
        to: "dnsmasq",
        semantic: "domestic",
        active: dm.listening,
        simple_visible: false,
        label: "/etc/resolv.conf".into(),
        label_en: "/etc/resolv.conf".into(),
        scenarios: vec!["all", "lan", "cn"],
        detail: "路由器本机系统解析默认直连本机 dnsmasq".into(),
    });

    if input.adguard_lan_split && input.dns_report.adguard.detected {
        edges.push(TopologyEdge {
            id: "e-adg-dnsmasq".into(),
            from: "adguard",
            to: "dnsmasq",
            semantic: "domestic",
            active: !input.dns_fallback && dm.listening,
            simple_visible: true,
            label: "[/lan/local/] 局域网分流".into(),
            label_en: "[/lan/] split".into(),
            scenarios: vec!["all", "lan"],
            detail: "局域网后缀域名由 AdGuard Home 直接分流给 dnsmasq 读取 DHCP 租约".into(),
        });
    }

    let core_points_53 = core_dns
        .local_servers
        .iter()
        .any(|s| s.contains("127.0.0.1:53)") || s.ends_with("127.0.0.1:53"));
    if dm.port != 53 && core_points_53 {
        issues.push(TopologyIssue {
            code: "core_local_dns_port_mismatch",
            severity: "warning",
            title: format!(
                "dnsmasq 端口为 :{}，但 sing-box 本地服务器仍指向 127.0.0.1:53",
                dm.port
            ),
            title_en: "dnsmasq port differs from sing-box 127.0.0.1:53 local upstream".into(),
            detail: "请检查 dnsmasq 监听端口或订阅模板中的 localDnsPort 配置，避免国内解析回环到错误组件。".into(),
            node_id: Some("dnsmasq"),
            fix_route: Some("/routing-rules"),
        });
    }

    if !core_dns.local_servers.is_empty() {
        edges.push(TopologyEdge {
            id: "e-core-dnsmasq".into(),
            from: "core.dns",
            to: "dnsmasq",
            semantic: "domestic",
            active: core_running && dm.listening,
            simple_visible: true,
            label: "geosite-cn / geoip-cn".into(),
            label_en: "Domestic CN rules".into(),
            scenarios: vec!["all", "cn"],
            detail: "国内域名或试探查询由 sing-box 转发至本机 dnsmasq 走 WAN 直连".into(),
        });
    }

    let wan_desc = if !dm.servers.is_empty() {
        dm.servers.join(", ")
    } else if !input.resolv_auto_servers.is_empty() {
        input.resolv_auto_servers.join(", ")
    } else {
        "WAN ISP DNS".into()
    };
    nodes.push(TopologyNode {
        id: "upstream.wan",
        tier: 4,
        kind: "upstream",
        title: "运营商 / 国内上游 DNS".into(),
        title_en: "WAN / Domestic Upstream DNS".into(),
        subtitle: wan_desc.clone(),
        status: "healthy",
        simple_visible: true,
        scenarios: vec!["all", "cn"],
        metrics: Vec::new(),
        rules_summary: vec![format!("WAN 直连上游：{wan_desc}")],
        config_route: None,
        debug_entry: None,
    });
    edges.push(TopologyEdge {
        id: "e-dnsmasq-wan".into(),
        from: "dnsmasq",
        to: "upstream.wan",
        semantic: if dm.loop_detected {
            "reject"
        } else {
            "domestic"
        },
        active: dm.listening && !dm.loop_detected,
        simple_visible: true,
        label: "WAN 直连查询".into(),
        label_en: "WAN direct".into(),
        scenarios: vec!["all", "cn"],
        detail: "未命中本地 DHCP 租约的国内域名通过物理 WAN 口发往运营商或国内公共 DNS".into(),
    });

    if !core_dns.remote_servers.is_empty() {
        let rem_sub = core_dns
            .remote_servers
            .iter()
            .take(2)
            .map(|r| r.label.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        nodes.push(TopologyNode {
            id: "upstream.tunnel",
            tier: 4,
            kind: "upstream",
            title: "远程加密 DNS (经代理隧道)".into(),
            title_en: "Remote Encrypted DNS (Proxy)".into(),
            subtitle: rem_sub,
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
            label: "非 FakeIP 记录经代理查询".into(),
            label_en: "Non-FakeIP via proxy".into(),
            scenarios: vec!["all", "foreign"],
            detail: "TXT/CNAME 或真实远程解析请求由 sing-box 通过代理出站请求加密 DoH/DoT".into(),
        });
    }
}

pub(super) fn map_openwrt_report_issues(
    input: &OpenwrtTopologyInput,
    issues: &mut Vec<TopologyIssue>,
) {
    if input.dns_fallback {
        let reason = if input.dns_fallback_reason.is_empty() {
            "probe-failed"
        } else {
            input.dns_fallback_reason.as_str()
        };
        issues.push(TopologyIssue {
            code: "adguard_fallback_active",
            severity: "warning",
            title: "前置 AdGuard Home 异常，已自动降级直达 sing-box".into(),
            title_en: "AdGuard Home degraded; watchdog bypassed directly to sing-box".into(),
            detail: format!(
                "健康探针原因：`{reason}`。待 AdGuard Home 恢复响应后将自动切回前置链路。"
            ),
            node_id: Some("adguard"),
            fix_route: Some("/routing-rules"),
        });
    }
    for item in &input.dns_report.issues {
        let (title, title_en, detail, node_id) = match item.code {
            "dnsmasq_loop" => (
                "检测到 dnsmasq 上游指回前置/内核端口，存在 DNS 死循环",
                "DNS loop detected: dnsmasq forwards back to AdGuard/sing-box",
                "dnsmasq 作为链路末端的国内/局域网解析器，其 server 列表严禁指回 AdGuard Home 或 sing-box 端口。",
                Some("dnsmasq"),
            ),
            "adguard_port_53_conflict" => (
                "AdGuard Home 与 dnsmasq 均占用 53 端口冲突",
                "Port 53 conflict between AdGuard Home and dnsmasq",
                "建议让 dnsmasq 保持 53 端口，将 AdGuard Home 设为独立端口（如 5553）并由 Sempre 透明重定向接管。",
                Some("adguard"),
            ),
            "adguard_upstream_file_missing" => (
                "AdGuard Home 引用的外部 upstream_dns_file 文件不存在",
                "AdGuard Home external upstream_dns_file is missing",
                "请检查 adguardhome.yaml 中的 upstream_dns_file 路径，或使用「一键修正上游」恢复。",
                Some("adguard"),
            ),
            "adguard_missing_core_upstream" => (
                "AdGuard Home 上游尚未指向 sing-box DNS 端口",
                "AdGuard Home upstream does not point to sing-box DNS",
                "前置过滤放行后的查询需转发至 sing-box 才能获得国内外分流与 FakeIP 能力。",
                Some("adguard"),
            ),
            "adguard_loopback_only" | "front_dns_loopback_only" => (
                "前置 DNS 仅监听 127.0.0.1，LAN 设备重定向报文将被丢弃",
                "Front DNS listens on loopback only; LAN redirected packets cannot reach it",
                "nftables prerouting redirect 保留原始内网目标地址，请将 AdGuard Home bind_hosts 设为 0.0.0.0。",
                Some("adguard"),
            ),
            "front_dns_not_listening" => (
                "配置的前置 DNS 端口当前未在监听",
                "Configured front DNS port is not listening",
                "请确认 AdGuard Home 服务已启动且端口一致。",
                Some("adguard"),
            ),
            "adguard_cache_optimistic" => (
                "AdGuard Home 开启了乐观缓存 (cache_optimistic)，可能返回过期 FakeIP",
                "AdGuard Home optimistic cache is enabled alongside FakeIP",
                "建议配合 FakeIP 使用时关闭 cache_optimistic。",
                Some("adguard"),
            ),
            "adguard_foreign_upstream" => (
                "AdGuard Home 配置了境外加密上游，可能绕过 sing-box 分流",
                "AdGuard Home has direct foreign encrypted upstreams",
                "建议由 sing-box 统一管理远程加密 DNS，AdGuard Home 仅指向本机 sing-box 与 [/lan/] dnsmasq。",
                Some("adguard"),
            ),
            _ => (
                "检测到 DNS 拓扑配置告警",
                "DNS topology warning",
                item.code,
                None,
            ),
        };
        issues.push(TopologyIssue {
            code: item.code,
            severity: item.severity,
            title: title.into(),
            title_en: title_en.into(),
            detail: detail.into(),
            node_id,
            fix_route: Some("/routing-rules"),
        });
    }
}
