use std::collections::HashMap;

use chrono::Utc;
use sempre_transparent::CaptureSettings;
use serde_json::json;

use super::{
    adguard_log::{AdgCorrelateSpec, correlate_adguard_node},
    desktop_live::build_measured_frontend_children,
    findings::{FindingInputs, analyze_dns_findings},
    model::{
        DnsAnswerItem, DnsEntryComparisonRow, DnsQueryTrace, DnsResponseInfo, Provenance,
        extract_target_domain, normalize_query_types,
    },
    preview::{PreviewContext, build_preview_report},
    singbox_live::extract_direct_singbox_queries,
    singbox_log::correlate_singbox_logs,
    system_resolver::{parse_macos_scutil_primary_ns, parse_resolv_conf_primary_ns},
};
use crate::capture_api::adguard_auth::AdGuardQueryLogResult;

#[test]
fn parses_domains_and_urls_and_normalizes_query_types() {
    assert_eq!(
        extract_target_domain("https://WWW.Google.com:8443/generate_204?x=1").expect("url"),
        ("www.google.com".into(), false)
    );
    assert_eq!(
        extract_target_domain("nas.lan").expect("domain"),
        ("nas.lan".into(), false)
    );
    assert_eq!(
        extract_target_domain("198.18.0.12:443").expect("ip:port"),
        ("198.18.0.12".into(), true)
    );
    assert_eq!(
        normalize_query_types(&["all".into()]),
        vec!["A", "AAAA", "HTTPS"]
    );
}

#[test]
fn openwrt_preview_evaluates_lan_split_and_dhcp_lease_hit() {
    let cap = CaptureSettings {
        enabled: true,
        front_dns_port: Some(5553),
        intercept_all_dns: true,
        ..CaptureSettings::default()
    };
    let adg_yaml = r"
dns:
  port: 5553
  upstream_dns:
    - 127.0.0.1:1053
    - '[/lan/local/]127.0.0.1:53'
";
    let leases = "1700000000 aa:bb:cc:dd:ee:11 10.19.89.20 nas *\n";
    let ctx = PreviewContext {
        openwrt: true,
        entry: "lan_chain",
        custom_dns: "223.5.5.5:53",
        system_nameserver: None,
        capture: Some(&cap),
        dns_fallback: false,
        active_dns_port: 5553,
        core_dns_port: 1053,
        client_mac: None,
        adguard_yaml: Some(adg_yaml),
        dnsmasq_port: 53,
        dnsmasq_servers: &[],
        resolv_auto_servers: &["223.5.5.5".into()],
        dhcp_leases: leases,
        etc_hosts: "",
        core_config: None,
        frontend_steps: None,
    };
    let report = build_preview_report("nas.lan", false, &["A".into()], &ctx);
    let nodes = &report.queries[0].nodes;
    assert_eq!(nodes.len(), 3);
    assert_eq!(nodes[0].component, "openwrt_capture");
    assert_eq!(nodes[1].component, "adguard");
    assert_eq!(nodes[2].component, "dnsmasq");
    assert!(nodes[2].detail.contains("10.19.89.20"));
    assert!(
        nodes
            .iter()
            .all(|n| n.provenance == Provenance::RuleInferred)
    );
}

#[test]
fn openwrt_preview_evaluates_singbox_dns_rules_for_foreign_and_https_queries() {
    let cap = CaptureSettings {
        enabled: true,
        front_dns_port: None,
        intercept_all_dns: true,
        ..CaptureSettings::default()
    };
    let core_cfg = json!({
        "dns": {
            "servers": [
                { "tag": "dns-local", "address": "127.0.0.1:53", "detour": "direct" },
                { "tag": "dns-fakeip", "type": "fakeip" }
            ],
            "rules": [
                { "query_type": ["HTTPS"], "action": "reject" },
                { "rule_set": ["geosite-cn"], "server": "dns-local" },
                { "rule_set": ["geoip-cn"], "server": "dns-local" }
            ],
            "final": "dns-fakeip"
        }
    });
    let ctx = PreviewContext {
        openwrt: true,
        entry: "lan_chain",
        custom_dns: "223.5.5.5:53",
        system_nameserver: None,
        capture: Some(&cap),
        dns_fallback: false,
        active_dns_port: 1053,
        core_dns_port: 1053,
        client_mac: None,
        adguard_yaml: None,
        dnsmasq_port: 53,
        dnsmasq_servers: &[],
        resolv_auto_servers: &["223.5.5.5".into()],
        dhcp_leases: "",
        etc_hosts: "",
        core_config: Some(&core_cfg),
        frontend_steps: None,
    };
    let report = build_preview_report("www.google.com", false, &["A".into(), "HTTPS".into()], &ctx);
    // HTTPS query stops at rule #01 reject
    let https_sb = &report.queries[1].nodes[1];
    assert_eq!(https_sb.children.len(), 1);
    assert_eq!(
        https_sb.children[0].rule.as_ref().and_then(|r| r.matched),
        Some(true)
    );
    // A query evaluates geosite-cn=false, geoip-cn=None (response-dependent), and candidate final=FakeIP
    let a_sb = &report.queries[0].nodes[1];
    assert_eq!(
        a_sb.children[1].rule.as_ref().and_then(|r| r.matched),
        Some(false)
    );
    assert_eq!(a_sb.children[2].rule.as_ref().and_then(|r| r.matched), None);
    assert!(a_sb.children[3].detail.contains("FakeIP"));
}

#[test]
fn adguard_querylog_correlation_extracts_filter_block_rule_and_list_name() {
    let now = Utc::now();
    let log = AdGuardQueryLogResult::Entries(vec![json!({
        "time": now.to_rfc3339(),
        "client": "10.19.89.244",
        "question": { "name": "ads.example.com", "type": "A" },
        "reason": "FilteredBlackList",
        "cached": false,
        "upstream": "",
        "elapsedMs": "1.2",
        "status": "NOERROR",
        "rules": [{ "text": "||ads.example.com^", "filter_list_id": 1 }],
        "answer": [{ "type": "A", "value": "0.0.0.0", "ttl": 10 }]
    })]);
    let mut lists = HashMap::new();
    lists.insert(1, "AdGuard DNS filter".into());
    let spec = AdgCorrelateSpec {
        domain: "ads.example.com",
        qtype: "A",
        port: 5553,
        started_at: now,
        client_filter: None,
    };
    let (node, matched) = correlate_adguard_node(&spec, &log, &lists, &[]);
    assert!(matched.is_some());
    assert_eq!(node.provenance, Provenance::LogCorrelated);
    assert!(node.children.iter().any(|c| {
        c.detail.contains("AdGuard DNS filter") && c.detail.contains("||ads.example.com^")
    }));
}

#[test]
fn singbox_log_correlation_and_findings_detect_foreign_domain_sent_to_domestic_dns() {
    let core_cfg = json!({
        "dns": {
            "servers": [
                { "tag": "local", "address": "127.0.0.1:53", "detour": "direct" },
                { "tag": "fakeip", "type": "fakeip" }
            ]
        }
    });
    let raw_logs = vec![
        "[1093162983 0ms] dns: exchange www.google.com. IN A".into(),
        "[1093162983 0ms] dns: match[3] ip_cidr=[0.0.0.0/8 127.0.0.0/8] => route(local)".into(),
        "[1093162983 4ms] dns: rejected A www.google.com. 124 IN A 185.45.5.35".into(),
        "[1093162983 4ms] dns: response rejected for www.google.com. IN A: response rejected"
            .into(),
        "[1093162983 8ms] dns: match[9] query_type=[A AAAA] => route(fakeip,rewrite-ttl=300)"
            .into(),
        "[1093162983 8ms] dns: exchanged www.google.com NOERROR 300".into(),
        "[1093162983 8ms] dns: exchanged A www.google.com. 300 IN A 198.18.0.55".into(),
    ];
    let corr = correlate_singbox_logs("www.google.com", "A", &raw_logs, Some(&core_cfg), &[], &[]);
    assert!(corr.probed_local_upstream);
    assert!(corr.local_rejected_by_filter);
    assert!(corr.used_fake_ip);

    let queries = vec![DnsQueryTrace {
        query_name: "www.google.com".into(),
        query_type: "A".into(),
        elapsed_ms: 28,
        client: None,
        observed_at: None,
        final_response: Some(DnsResponseInfo {
            rcode: "NOERROR".into(),
            answers: vec![DnsAnswerItem {
                record_type: "A".into(),
                value: "198.18.0.55".into(),
                ttl: Some(60),
                is_fake_ip: true,
            }],
            elapsed_ms: 28,
        }),
        nodes: Vec::new(),
    }];
    let comparisons = vec![
        DnsEntryComparisonRow {
            entry_id: "adguard".into(),
            label: "AdGuard Home".into(),
            endpoint: "127.0.0.1:5553".into(),
            query_type: "A".into(),
            status: "failed",
            rcode: "SERVFAIL".into(),
            answers: Vec::new(),
            elapsed_ms: 5000,
            error: None,
        },
        DnsEntryComparisonRow {
            entry_id: "core".into(),
            label: "sing-box".into(),
            endpoint: "127.0.0.1:1053".into(),
            query_type: "A".into(),
            status: "passed",
            rcode: "NOERROR".into(),
            answers: Vec::new(),
            elapsed_ms: 3,
            error: None,
        },
    ];
    let findings = analyze_dns_findings(&FindingInputs {
        openwrt: true,
        domain: "www.google.com",
        entry: "lan_chain",
        dns_fallback: false,
        dns_fallback_reason: "",
        front_dns_port: Some(5553),
        router_resolv_uses_dnsmasq: true,
        queries: &queries,
        comparisons: &comparisons,
        singbox_correlations: &[("A".into(), corr)],
    });
    let codes: Vec<&str> = findings.iter().map(|f| f.code).collect();
    assert!(codes.contains(&"cn_upstream_probed_for_foreign_domain"));
    assert!(codes.contains(&"adguard_layer_broken_while_core_healthy"));
}

#[test]
fn system_nameserver_parsers_handle_macos_scutil_port_and_resolv_conf() {
    let scutil = r"
DNS configuration

resolver #1
  nameserver[0] : 127.0.0.1
  port : 20554
  flags    : Request A records

DNS configuration (for scoped queries)

resolver #1
  nameserver[0] : 192.168.1.1
";
    assert_eq!(
        parse_macos_scutil_primary_ns(scutil).as_deref(),
        Some("127.0.0.1:20554")
    );
    assert_eq!(
        parse_resolv_conf_primary_ns("# comment\nnameserver 127.0.0.1\n").as_deref(),
        Some("127.0.0.1:53")
    );
}

#[test]
fn desktop_preview_stops_when_frontend_terminates_and_respects_selected_entry() {
    let core_cfg = json!({
        "dns": {
            "servers": [{ "tag": "dns-fakeip", "type": "fakeip" }],
            "rules": [],
            "final": "dns-fakeip"
        }
    });
    let terminate_fn = |_: &str, _: &str| {
        vec![sempre_dns::FrontendRuleStep {
            kind: "rule_set",
            expression: "rule-set:cn".into(),
            matched: Some(true),
            action: "upstream -> local".into(),
            forwards_to_core: false,
        }]
    };
    let ctx_term = PreviewContext {
        openwrt: false,
        entry: "sempre_frontend",
        custom_dns: "1.1.1.1:53",
        system_nameserver: None,
        capture: None,
        dns_fallback: false,
        active_dns_port: 0,
        core_dns_port: 2053,
        client_mac: None,
        adguard_yaml: None,
        dnsmasq_port: 0,
        dnsmasq_servers: &[],
        resolv_auto_servers: &[],
        dhcp_leases: "",
        etc_hosts: "",
        core_config: Some(&core_cfg),
        frontend_steps: Some(&terminate_fn),
    };
    let term_report = build_preview_report("baidu.com", false, &["A".into()], &ctx_term);
    assert_eq!(term_report.queries[0].nodes.len(), 1);
    assert_eq!(term_report.queries[0].nodes[0].component, "sempre_frontend");

    let custom_ctx = PreviewContext {
        entry: "custom",
        ..ctx_term
    };
    let custom_report = build_preview_report("baidu.com", false, &["A".into()], &custom_ctx);
    assert_eq!(custom_report.entry, "custom");
    assert_eq!(custom_report.queries[0].nodes.len(), 1);
    assert_eq!(custom_report.queries[0].nodes[0].component, "custom_dns");
}

#[test]
fn cached_local_rule_does_not_false_trigger_cn_upstream_probe_and_direct_singbox_live_parses() {
    let core_cfg = json!({
        "dns": {
            "servers": [{ "tag": "local", "address": "127.0.0.1:53" }]
        }
    });
    let cached_logs = vec![
        "+0800 2026-12-28 00:10:00 INFO [20481001 0ms] inbound/direct[dns-in]: inbound packet connection from 10.19.89.244:55112".into(),
        "+0800 2026-12-28 00:10:00 DEBUG [20481001 0ms] dns: exchange www.google.com. IN A".into(),
        "+0800 2026-12-28 00:10:00 DEBUG [20481001 0ms] dns: match[1] => route(local)".into(),
        "+0800 2026-12-28 00:10:00 DEBUG [20481001 1ms] dns: cached www.google.com NOERROR 120".into(),
        "+0800 2026-12-28 00:10:00 INFO [20481001 1ms] dns: exchanged www.google.com NOERROR 120".into(),
        "+0800 2026-12-28 00:10:00 DEBUG [20481001 1ms] dns: exchanged A www.google.com. 120 IN A 198.18.0.88".into(),
    ];
    let corr = correlate_singbox_logs(
        "www.google.com",
        "A",
        &cached_logs,
        Some(&core_cfg),
        &[],
        &["198.18.0.0/15".parse().expect("cidr")],
    );
    assert!(!corr.probed_local_upstream);

    let live_items =
        extract_direct_singbox_queries(&cached_logs, &["198.18.0.0/15".parse().expect("cidr")]);
    assert_eq!(live_items.len(), 1);
    assert_eq!(live_items[0].client, "10.19.89.244");
    assert_eq!(live_items[0].qname, "www.google.com");
    assert_eq!(live_items[0].qtype, "A");
    assert!(live_items[0].answers[0].is_fake_ip);
}

#[test]
fn structured_frontend_events_map_to_measured_trace_children_with_fakeip_flag() {
    let events = vec![
        sempre_dns::FrontendDnsEvent {
            kind: "rewrite_checked".into(),
            expression: "rewrite (A)".into(),
            matched: Some(false),
            action: "continue".into(),
            ..sempre_dns::FrontendDnsEvent::default()
        },
        sempre_dns::FrontendDnsEvent {
            kind: "rule_set_evaluated".into(),
            expression: "rule-set:proxy".into(),
            matched: Some(true),
            action: "upstream -> 127.0.0.1:2053".into(),
            ..sempre_dns::FrontendDnsEvent::default()
        },
        sempre_dns::FrontendDnsEvent {
            kind: "upstream_exchange".into(),
            expression: "exchange -> 127.0.0.1:2053".into(),
            matched: Some(true),
            action: "NOERROR".into(),
            upstream: "127.0.0.1:2053".into(),
            rcode: "NOERROR".into(),
            answers: vec!["A 198.18.0.42".into()],
            elapsed_ms: 4,
        },
    ];
    let nodes = build_measured_frontend_children(
        "A",
        "test",
        &events,
        &["198.18.0.0/15".parse().expect("cidr")],
    );
    assert_eq!(nodes.len(), 3);
    assert!(nodes.iter().all(|n| n.provenance == Provenance::Measured));
    assert_eq!(nodes[0].status, "skipped");
    assert_eq!(nodes[1].status, "passed");
    let resp = nodes[2].response.as_ref().expect("exchange response");
    assert_eq!(resp.rcode, "NOERROR");
    assert_eq!(resp.elapsed_ms, 4);
    assert!(resp.answers[0].is_fake_ip);
}
