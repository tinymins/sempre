//! Evidence-based DNS leak, fallback, mismatch, and failure diagnostics.
use super::{
    model::{DnsEntryComparisonRow, DnsQueryTrace, DnsTraceFinding},
    preview_core::matches_bundled_cn_domain,
    singbox_log::CorrelatedSingBoxDns,
};

pub(crate) struct FindingInputs<'a> {
    pub openwrt: bool,
    pub domain: &'a str,
    pub entry: &'a str,
    pub dns_fallback: bool,
    pub dns_fallback_reason: &'a str,
    pub front_dns_port: Option<u16>,
    pub router_resolv_uses_dnsmasq: bool,
    pub queries: &'a [DnsQueryTrace],
    pub comparisons: &'a [DnsEntryComparisonRow],
    pub singbox_correlations: &'a [(String, CorrelatedSingBoxDns)],
}

pub(crate) fn analyze_dns_findings(input: &FindingInputs<'_>) -> Vec<DnsTraceFinding> {
    let mut findings = Vec::new();
    let lower_tld = input
        .domain
        .trim_end_matches('.')
        .rsplit('.')
        .next()
        .unwrap_or("");
    let is_cn_or_local = matches_bundled_cn_domain(input.domain)
        || lower_tld.eq_ignore_ascii_case("lan")
        || lower_tld.eq_ignore_ascii_case("local");

    for (qtype, corr) in input.singbox_correlations {
        let final_is_fake = input
            .queries
            .iter()
            .find(|q| q.query_type == *qtype)
            .and_then(|q| q.final_response.as_ref())
            .is_some_and(|resp| resp.answers.iter().any(|a| a.is_fake_ip));
        if !is_cn_or_local && corr.probed_local_upstream && (final_is_fake || corr.used_fake_ip) {
            let target_note = if corr.local_server_endpoint.contains("127.0.0.1:53") {
                format!(
                    "sing-box 已向本机 `{}` 发起真实试探查询并收到非国内响应（若未命中 dnsmasq 本地缓存，则已由 dnsmasq 继续转发至 WAN 上游 DNS）",
                    corr.local_server_endpoint
                )
            } else if !corr.local_server_endpoint.is_empty() {
                format!(
                    "sing-box 已向本地/国内上游 `{}` 发起真实试探查询",
                    corr.local_server_endpoint
                )
            } else {
                "sing-box 日志证实已向本地/国内 DNS 上游发起过试探查询".into()
            };
            findings.push(DnsTraceFinding {
                code: "cn_upstream_probed_for_foreign_domain",
                severity: "warning",
                title: "国外域名曾被发送至本地/国内 DNS 试探".into(),
                detail: format!(
                    "`{}` ({qtype}) 最终虽然返回了 FakeIP，但在此之前{target_note}（随后因未命中 geoip-cn 而丢弃响应）。若需彻底避免国内 DNS 知晓访问域名，建议在 DNS 规则中让已知国外规则集优先直达 FakeIP/远程上游。",
                    input.domain
                ),
                evidence: corr.matched_lines.clone(),
            });
            break;
        }
    }

    if input.openwrt && input.dns_fallback {
        let reason = if input.dns_fallback_reason.is_empty() {
            "probe-failed"
        } else {
            input.dns_fallback_reason
        };
        findings.push(DnsTraceFinding {
            code: "adguard_fallback_active",
            severity: "warning",
            title: "前置 DNS 处于故障自动降级状态".into(),
            detail: format!(
                "Sempre 守护探针检测到前置 DNS 异常（原因：`{reason}`），当前 nftables 已临时跳过 AdGuard Home 直接转发至 sing-box 内核。"
            ),
            evidence: vec![format!("dns_fallback=true; reason={reason}")],
        });
    }

    if input.openwrt
        && input.entry == "system"
        && input.front_dns_port.is_some()
        && input.router_resolv_uses_dnsmasq
    {
        findings.push(DnsTraceFinding {
            code: "router_vs_lan_dns_mismatch",
            severity: "info",
            title: "路由器本机系统 DNS 与局域网设备解析路径不同".into(),
            detail: "路由器本机 `/etc/resolv.conf` 直接请求本机 `dnsmasq (:53)`，不经过 `nftables prerouting` 的 LAN 劫持与 AdGuard Home；排查手机/电脑上网问题请优先选择「LAN 接管链路」或使用「实时客户端追踪」。".into(),
            evidence: vec!["entry=system; /etc/resolv.conf -> 127.0.0.1:53".into()],
        });
    }

    check_ipv6_and_comparison_findings(input, &mut findings);
    findings
}

fn check_ipv6_and_comparison_findings(
    input: &FindingInputs<'_>,
    findings: &mut Vec<DnsTraceFinding>,
) {
    let a_query = input.queries.iter().find(|q| q.query_type == "A");
    let aaaa_query = input.queries.iter().find(|q| q.query_type == "AAAA");
    if let (Some(qa), Some(qaaaa)) = (a_query, aaaa_query)
        && let (Some(ra), Some(raaaa)) = (&qa.final_response, &qaaaa.final_response)
    {
        let a_fake = ra.answers.iter().any(|x| x.is_fake_ip);
        let aaaa_real = raaaa
            .answers
            .iter()
            .any(|x| x.record_type == "AAAA" && !x.is_fake_ip);
        if a_fake && aaaa_real {
            findings.push(DnsTraceFinding {
                code: "ipv6_path_mismatch",
                severity: "warning",
                title: "IPv4 与 IPv6 返回了不同类型的地址（FakeIP vs 真实 IPv6）".into(),
                detail: "A 记录返回了 FakeIP，但 AAAA 记录返回了真实 IPv6 地址；客户端若优先连接 IPv6（Happy Eyeballs），流量可能不按 FakeIP 域名嗅探路径分流。".into(),
                evidence: vec![
                    format!("A answers={:?}", ra.answers),
                    format!("AAAA answers={:?}", raaaa.answers),
                ],
            });
        }
    }

    let adg_failed = input
        .comparisons
        .iter()
        .find(|r| r.entry_id == "adguard" && r.status == "failed");
    let core_ok = input
        .comparisons
        .iter()
        .find(|r| r.entry_id == "core" && r.status == "passed");
    if let (Some(adg), Some(core)) = (adg_failed, core_ok) {
        findings.push(DnsTraceFinding {
            code: "adguard_layer_broken_while_core_healthy",
            severity: "error",
            title: "故障已定位在 AdGuard Home 层（sing-box 内核解析正常）".into(),
            detail: format!(
                "多入口实测显示：`sing-box` 直接解析正常（{}，{} ms），但 `AdGuard Home` 返回异常（{}）。请检查 AdGuard Home 上游配置是否指向 `{}`。",
                core.rcode,
                core.elapsed_ms,
                adg.error.as_deref().unwrap_or(&adg.rcode),
                core.endpoint
            ),
            evidence: vec![
                format!("adguard={} ({})", adg.rcode, adg.endpoint),
                format!("core={} ({})", core.rcode, core.endpoint),
            ],
        });
    }
}
