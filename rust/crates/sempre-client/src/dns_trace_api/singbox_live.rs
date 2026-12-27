//! Shared `sing-box` debug log token extractors and direct client query parser
//! for `OpenWrt` deployments without `AdGuard Home` (or during `dns_fallback`).
use std::{collections::HashMap, net::SocketAddr};

use ipnet::IpNet;

use super::{
    model::{DnsAnswerItem, is_fake_ip},
    singbox_log::strip_ansi,
};

#[derive(Clone, Debug)]
pub(crate) struct DirectSingBoxQuery {
    pub ctx_id: String,
    pub client: String,
    pub qname: String,
    pub qtype: String,
    pub rcode: String,
    pub elapsed_ms: u64,
    pub answers: Vec<DnsAnswerItem>,
}

pub(crate) fn extract_singbox_ctx_id(line: &str) -> Option<String> {
    parse_singbox_ctx_and_ms(line).map(|(id, _)| id)
}

pub(crate) fn parse_singbox_ctx_and_ms(line: &str) -> Option<(String, u64)> {
    let mut rest = line;
    while let Some(start) = rest.find('[') {
        let after = &rest[start + 1..];
        let Some(end) = after.find(']') else {
            break;
        };
        let inside = &after[..end];
        let mut parts = inside.split_whitespace();
        if let Some(id) = parts.next()
            && id.len() >= 4
            && id.chars().all(|c| c.is_ascii_digit())
        {
            let ms = parts
                .next()
                .and_then(|t| t.strip_suffix("ms"))
                .and_then(|t| t.parse::<u64>().ok())
                .unwrap_or(0);
            return Some((id.to_owned(), ms));
        }
        rest = &after[end + 1..];
    }
    None
}

pub(crate) fn extract_ips_from_log_line(line: &str, fakeip_ranges: &[IpNet]) -> Vec<DnsAnswerItem> {
    let mut out = Vec::new();
    for token in line
        .split(|c: char| c.is_whitespace() || matches!(c, '[' | ']' | '(' | ')' | ',' | ';' | '"'))
    {
        if let Ok(ip) = token.parse::<std::net::IpAddr>()
            && !ip.is_loopback()
        {
            out.push(DnsAnswerItem {
                record_type: if ip.is_ipv4() { "A" } else { "AAAA" }.into(),
                value: ip.to_string(),
                ttl: None,
                is_fake_ip: is_fake_ip(ip, fakeip_ranges),
            });
        }
    }
    out
}

pub(crate) fn extract_direct_singbox_queries(
    raw_lines: &[String],
    fakeip_ranges: &[IpNet],
) -> Vec<DirectSingBoxQuery> {
    let mut order: Vec<String> = Vec::new();
    let mut states: HashMap<String, PartialSbQuery> = HashMap::new();

    for raw in raw_lines {
        let line = strip_ansi(raw);
        let Some((ctx_id, ms)) = parse_singbox_ctx_and_ms(&line) else {
            continue;
        };
        let entry = states.entry(ctx_id.clone()).or_insert_with(|| {
            order.push(ctx_id);
            PartialSbQuery::default()
        });
        entry.elapsed_ms = entry.elapsed_ms.max(ms);
        update_partial_query(entry, &line, fakeip_ranges);
    }

    let mut out = Vec::new();
    for ctx_id in order {
        let Some(st) = states.remove(&ctx_id) else {
            continue;
        };
        let Some((qname, qtype)) = st.question else {
            continue;
        };
        if !st.completed || qname.ends_with("sempre-probe.alt") {
            continue;
        }
        out.push(DirectSingBoxQuery {
            ctx_id,
            client: st.client.unwrap_or_else(|| "LAN".into()),
            qname,
            qtype,
            rcode: if st.rcode.is_empty() {
                "NOERROR".into()
            } else {
                st.rcode
            },
            elapsed_ms: st.elapsed_ms,
            answers: st.answers,
        });
    }
    out
}

#[derive(Default)]
struct PartialSbQuery {
    client: Option<String>,
    question: Option<(String, String)>,
    rcode: String,
    elapsed_ms: u64,
    answers: Vec<DnsAnswerItem>,
    completed: bool,
}

fn update_partial_query(st: &mut PartialSbQuery, line: &str, fakeip_ranges: &[IpNet]) {
    if st.client.is_none()
        && line.contains("inbound/")
        && let Some((_, after_from)) = line.split_once(" from ")
    {
        let token = after_from.split_whitespace().next().unwrap_or("");
        if let Some(ip) = parse_host_from_addr(token) {
            st.client = Some(ip);
        }
    }
    if st.question.is_none()
        && let Some((_, after)) = line.split_once("dns: exchange ")
        && let Some((qname_raw, rest)) = after.split_once(" IN ")
    {
        let qname = qname_raw.trim().trim_end_matches('.').to_ascii_lowercase();
        let qtype = rest
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        if !qname.is_empty() && !qtype.is_empty() {
            st.question = Some((qname, qtype));
        }
    }
    if let Some((_, after)) = line.split_once("dns: exchanged ") {
        st.completed = true;
        for tok in after.split_whitespace() {
            if matches!(
                tok,
                "NOERROR" | "NXDOMAIN" | "SERVFAIL" | "REFUSED" | "FORMERR" | "NOTIMP"
            ) {
                tok.clone_into(&mut st.rcode);
                break;
            }
        }
        for ans in extract_ips_from_log_line(after, fakeip_ranges) {
            if !st
                .answers
                .iter()
                .any(|existing| existing.value == ans.value)
            {
                st.answers.push(ans);
            }
        }
    } else if line.contains("dns: exchange failed") {
        st.completed = true;
        if st.rcode.is_empty() {
            st.rcode = "SERVFAIL".into();
        }
    }
}

fn parse_host_from_addr(token: &str) -> Option<String> {
    if let Ok(sock) = token.parse::<SocketAddr>() {
        return Some(sock.ip().to_string());
    }
    let (host, _) = token.rsplit_once(':')?;
    let clean = host.trim_matches(['[', ']']);
    (!clean.is_empty()).then(|| clean.to_owned())
}

pub(crate) fn is_known_encrypted_dns_destination(host: &str, ip: &str, port: &str) -> bool {
    if port == "853" {
        return true;
    }
    if port != "443" {
        return false;
    }
    let h = host.to_ascii_lowercase();
    [
        "dns.google",
        "cloudflare-dns.com",
        "one.one.one.one",
        "dns.quad9.net",
        "doh.pub",
        "dns.alidns.com",
        "doh.360.cn",
        "mask.icloud.com",
    ]
    .iter()
    .any(|d| h == *d || h.ends_with(&format!(".{d}")))
        || matches!(
            ip,
            "8.8.8.8" | "8.8.4.4" | "1.1.1.1" | "1.0.0.1" | "9.9.9.9" | "223.5.5.5"
        )
}
