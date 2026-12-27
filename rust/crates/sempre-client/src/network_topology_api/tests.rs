//! Unit tests covering the 13 cross-platform DNS topology scenarios (Desktop + `OpenWrt`).
use sempre_manager::{DnsFrontendStatus, DnsPort53Status};
use sempre_transparent::{CaptureSettings, DnsListenerState};
use serde_json::json;

use super::{
    desktop::{DesktopTopologyInput, build_desktop_topology},
    openwrt::{OpenwrtTopologyInput, build_openwrt_topology},
};
use crate::capture_api::topology::inspect_dns_topology;

fn sample_singbox_config(with_v6_fakeip: bool) -> serde_json::Value {
    let mut fakeip = json!({
        "tag": "dns-fakeip",
        "type": "fakeip",
        "inet4_range": "198.18.0.0/15"
    });
    if with_v6_fakeip {
        fakeip["inet6_range"] = json!("fc00::/18");
    }
    json!({
        "dns": {
            "servers": [
                { "tag": "dns-local", "address": "127.0.0.1:53", "detour": "direct" },
                { "tag": "dns-remote", "address": "https://1.1.1.1/dns-query", "detour": "proxy" },
                fakeip
            ],
            "rules": [
                { "query_type": ["HTTPS"], "action": "reject" },
                { "rule_set": ["geosite-cn"], "server": "dns-local" }
            ],
            "final": "dns-fakeip"
        },
        "route": {
            "rules": [{ "protocol": "dns", "action": "hijack-dns" }]
        }
    })
}

fn base_desktop_input(os: &'static str, arch: &'static str) -> DesktopTopologyInput {
    let mut frontend_status = DnsFrontendStatus::default();
    frontend_status.enabled = true;
    frontend_status.running = true;
    frontend_status.port_53 = Some(DnsPort53Status {
        listening: true,
        error: String::new(),
    });
    frontend_status.mode = "rules-first".into();
    frontend_status.core_upstream = "127.0.0.1:2053".into();
    frontend_status.original_upstreams = vec!["192.168.1.1".into(), "8.8.8.8".into()];
    frontend_status.direct_upstreams = vec!["223.5.5.5:53".into()];
    frontend_status.domestic_domain_count = 68500;
    DesktopTopologyInput {
        os,
        arch,
        gateway_mode: false,
        ipv6_default_route: true,
        runtime_state: "running".into(),
        core_name: "sing-box".into(),
        core_version: "1.13.21".into(),
        profile_name: "default".into(),
        config_revision: "abc123def456".into(),
        config_source: "runtime_config",
        dns_settings_enabled: true,
        frontend_status,
        system_primary_dns: Some("127.0.0.1:20554".into()),
        core_config: Some(sample_singbox_config(true)),
        verified: None,
    }
}

#[test]
fn desktop_macos_enabled_and_disabled_keep_original_dns_out_of_active_edges() {
    // Scenario 1: macOS frontend enabled
    let topo = build_desktop_topology(&base_desktop_input("macos", "aarch64"));
    assert_eq!(topo.takeover.mechanism, "macos_system_dns");
    assert!(topo.takeover.configured && topo.takeover.component_ready);
    assert_eq!(topo.original_system_dns, vec!["192.168.1.1", "8.8.8.8"]);
    let direct_node = topo
        .nodes
        .iter()
        .find(|n| n.id == "upstream.direct")
        .expect("direct node");
    assert!(direct_node.subtitle.contains("223.5.5.5:53"));
    assert!(!direct_node.subtitle.contains("8.8.8.8"));
    assert!(
        topo.edges
            .iter()
            .any(|e| e.from == "sempre.frontend" && e.to == "core.dns" && e.active)
    );

    // Scenario 2: macOS frontend disabled -> falls back to TUN DNS hijack
    let mut disabled = base_desktop_input("macos", "aarch64");
    disabled.dns_settings_enabled = false;
    disabled.frontend_status.enabled = false;
    disabled.frontend_status.running = false;
    let topo_off = build_desktop_topology(&disabled);
    assert!(topo_off.nodes.iter().all(|n| n.id != "sempre.frontend"));
    assert!(
        topo_off
            .edges
            .iter()
            .any(|e| e.from == "system.resolver" && e.to == "core.dns" && e.active)
    );
}

#[test]
fn desktop_windows_divert_vs_tun_and_missing_ipv6_route_are_distinguished() {
    // Scenario 3: Windows x86_64 WinDivert
    let win_x64 = build_desktop_topology(&base_desktop_input("windows", "x86_64"));
    assert_eq!(win_x64.takeover.mechanism, "windows_windivert");
    assert!(win_x64.nodes.iter().any(|n| n.id == "windows.divert"));

    // Scenario 4 & 5: Windows aarch64 (TUN redirect) + no IPv6 default route (IPv6 FakeIP stripped)
    let mut win_arm = base_desktop_input("windows", "aarch64");
    win_arm.ipv6_default_route = false;
    win_arm.core_config = Some(sample_singbox_config(false));
    let topo_arm = build_desktop_topology(&win_arm);
    assert_eq!(topo_arm.takeover.mechanism, "windows_tun_dns");
    assert!(topo_arm.nodes.iter().any(|n| n.id == "windows.tun_dns"));
    assert!(
        topo_arm
            .issues
            .iter()
            .any(|i| i.code == "windows_ipv6_fakeip_stripped")
    );
}

#[test]
fn desktop_linux_local_vs_gateway_mode_models_lan_clients() {
    // Scenario 6: Linux local
    let linux_local = build_desktop_topology(&base_desktop_input("linux", "x86_64"));
    assert_eq!(linux_local.platform.network_mode, "local");
    assert!(linux_local.nodes.iter().all(|n| n.id != "client.lan"));

    // Scenario 7: Linux gateway
    let mut linux_gw = base_desktop_input("linux", "x86_64");
    linux_gw.gateway_mode = true;
    let topo_gw = build_desktop_topology(&linux_gw);
    assert_eq!(topo_gw.platform.network_mode, "gateway");
    assert!(topo_gw.nodes.iter().any(|n| n.id == "client.lan"));
    assert!(
        topo_gw
            .edges
            .iter()
            .any(|e| e.from == "client.lan" && e.to == "linux.nft_dns")
    );
}

fn build_openwrt_case(
    front_port: Option<u16>,
    dns_fallback: bool,
    dhcp_uci: &str,
    adg_yaml: Option<&str>,
    ext_file: Option<&str>,
    core_name: &str,
) -> super::NetworkTopology {
    let capture = CaptureSettings {
        enabled: true,
        front_dns_port: front_port,
        intercept_all_dns: true,
        ..CaptureSettings::default()
    };
    let dns_report = inspect_dns_topology(
        &capture,
        1053,
        dhcp_uci,
        adg_yaml.map(|y| ("/etc/adguardhome.yaml", y)),
        |_| ext_file.map(str::to_owned),
        |_| DnsListenerState::Ready,
    );
    let lan_split = dns_report
        .adguard
        .upstreams
        .iter()
        .any(|u| u.contains("/lan/"));
    let active_dns_port = if dns_fallback {
        1053
    } else {
        front_port.unwrap_or(1053)
    };
    build_openwrt_topology(&OpenwrtTopologyInput {
        arch: "x86_64",
        ipv6_default_route: true,
        runtime_state: "running".into(),
        core_name: core_name.into(),
        core_version: "1.13.21".into(),
        profile_name: "router".into(),
        config_revision: "deadbeef1234".into(),
        config_source: "runtime_config",
        capture,
        capture_active: true,
        active_dns_port,
        core_dns_port: 1053,
        dns_fallback,
        dns_fallback_reason: if dns_fallback {
            "timeout".into()
        } else {
            String::new()
        },
        dns_report,
        adguard_lan_split: lan_split,
        adguard_filter_count: 3,
        resolv_auto_servers: vec!["223.5.5.5".into()],
        router_resolv_dns: Some("127.0.0.1:53".into()),
        core_config: Some(sample_singbox_config(true)),
        verified: None,
    })
}

#[test]
fn openwrt_scenarios_cover_direct_adguard_and_external_upstream_file() {
    let dhcp_53 = "config dnsmasq\n\toption port '53'\n";
    let adg_normal =
        "dns:\n  port: 5553\n  upstream_dns:\n    - 127.0.0.1:1053\n    - '[/lan/]127.0.0.1:53'\n";

    // Scenario 8: OpenWrt without AdGuard Home
    let no_adg = build_openwrt_case(None, false, dhcp_53, None, None, "sing-box");
    assert!(no_adg.nodes.iter().all(|n| n.id != "adguard"));
    assert!(
        no_adg
            .edges
            .iter()
            .any(|e| e.from == "openwrt.capture" && e.to == "core.dns" && e.active)
    );

    // Scenario 9: OpenWrt with AdGuard Home normal + [/lan/] split
    let with_adg = build_openwrt_case(
        Some(5553),
        false,
        dhcp_53,
        Some(adg_normal),
        None,
        "sing-box",
    );
    assert!(
        with_adg
            .edges
            .iter()
            .any(|e| e.from == "openwrt.capture" && e.to == "adguard" && e.active)
    );
    assert!(
        with_adg
            .edges
            .iter()
            .any(|e| e.from == "adguard" && e.to == "dnsmasq" && e.active)
    );
    assert!(
        with_adg
            .edges
            .iter()
            .any(|e| e.id == "e-cap-core-fallback" && !e.active)
    );

    // Scenario 10: OpenWrt with external upstream_dns_file
    let adg_ext = "dns:\n  port: 5553\n  upstream_dns_file: /etc/adg-upstreams.txt\n";
    let ext_topo = build_openwrt_case(
        Some(5553),
        false,
        dhcp_53,
        Some(adg_ext),
        Some("127.0.0.1:1053\n[/lan/]127.0.0.1:53\n"),
        "sing-box",
    );
    assert!(ext_topo.issues.is_empty());
    assert!(
        ext_topo
            .edges
            .iter()
            .any(|e| e.from == "adguard" && e.to == "core.dns" && e.active)
    );
}

#[test]
fn openwrt_scenarios_cover_fallback_non53_dnsmasq_loop_and_unsupported_core() {
    let dhcp_53 = "config dnsmasq\n\toption port '53'\n";
    let adg_normal =
        "dns:\n  port: 5553\n  upstream_dns:\n    - 127.0.0.1:1053\n    - '[/lan/]127.0.0.1:53'\n";

    // Scenario 11: OpenWrt with ADG in dns_fallback = true
    let fb_topo = build_openwrt_case(
        Some(5553),
        true,
        dhcp_53,
        Some(adg_normal),
        None,
        "sing-box",
    );
    assert!(!fb_topo.takeover.component_ready);
    assert!(
        fb_topo
            .edges
            .iter()
            .any(|e| e.id == "e-cap-core-fallback" && e.active)
    );
    assert!(
        fb_topo
            .issues
            .iter()
            .any(|i| i.code == "adguard_fallback_active")
    );

    // Scenario 12: OpenWrt non-53 dnsmasq (5353) while sing-box local still points to 127.0.0.1:53
    let dhcp_5353 = "config dnsmasq\n\toption port '5353'\n";
    let non53 = build_openwrt_case(
        Some(5553),
        false,
        dhcp_5353,
        Some(adg_normal),
        None,
        "sing-box",
    );
    assert!(
        non53
            .issues
            .iter()
            .any(|i| i.code == "core_local_dns_port_mismatch")
    );

    // Scenario 13: OpenWrt dnsmasq loop + unsupported non-sing-box core
    let dhcp_loop = "config dnsmasq\n\toption port '53'\n\tlist server '127.0.0.1#5553'\n";
    let loop_topo = build_openwrt_case(
        Some(5553),
        false,
        dhcp_loop,
        Some(adg_normal),
        None,
        "mihomo",
    );
    let codes: Vec<&str> = loop_topo.issues.iter().map(|i| i.code).collect();
    assert!(codes.contains(&"dnsmasq_loop"));
    assert!(codes.contains(&"openwrt_unsupported_core"));
}
