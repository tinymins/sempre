//! Pure LAN device discovery and `dnsmasq` / `AdGuard Home` DNS topology analysis.
use std::collections::BTreeMap;

use sempre_manager::{DnsmasqUciConfig, parse_dnsmasq_uci};
use sempre_transparent::{CaptureSettings, DnsListenerState};
use serde::Serialize;
use serde_json::Value;

const MAX_UPSTREAM_PREVIEW: usize = 120;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct LanDevice {
    pub mac: String,
    pub ip: String,
    pub hostname: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsmasqInspection {
    pub port: u16,
    pub listening: bool,
    pub servers: Vec<String>,
    pub loop_detected: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[allow(clippy::struct_excessive_bools)] // Independent AdGuard diagnostic flags.
pub(crate) struct AdGuardInspection {
    pub detected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub listening: bool,
    pub loopback_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_dns_file: Option<String>,
    pub upstream_file_missing: bool,
    pub upstreams: Vec<String>,
    pub points_to_core: bool,
    pub foreign_encrypted_upstreams: Vec<String>,
    pub cache_optimistic: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsTopologyIssue {
    pub code: &'static str,
    pub severity: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct DnsTopologyReport {
    pub core_dns_port: u16,
    pub dnsmasq: DnsmasqInspection,
    pub adguard: AdGuardInspection,
    pub issues: Vec<DnsTopologyIssue>,
}

pub(crate) fn parse_lan_devices(leases: &str, arp: &str) -> Vec<LanDevice> {
    let mut by_mac: BTreeMap<String, LanDevice> = BTreeMap::new();
    for line in leases.lines() {
        let mut fields = line.split_whitespace();
        let _expiry = fields.next();
        let Some(mac) = fields.next().filter(|mac| valid_mac(mac)) else {
            continue;
        };
        let Some(ip) = fields.next() else { continue };
        let hostname = fields
            .next()
            .filter(|name| *name != "*")
            .unwrap_or("")
            .to_owned();
        let key = mac.to_ascii_lowercase();
        by_mac.insert(
            key.clone(),
            LanDevice {
                mac: key,
                ip: ip.to_owned(),
                hostname,
            },
        );
    }
    for line in arp.lines().skip(1) {
        let mut fields = line.split_whitespace();
        let Some(ip) = fields.next() else { continue };
        let _hw_type = fields.next();
        let flags = fields.next().unwrap_or("");
        let Some(mac) = fields.next().filter(|mac| valid_mac(mac)) else {
            continue;
        };
        if flags == "0x0" || mac == "00:00:00:00:00:00" {
            continue;
        }
        let key = mac.to_ascii_lowercase();
        by_mac.entry(key.clone()).or_insert_with(|| LanDevice {
            mac: key,
            ip: ip.to_owned(),
            hostname: String::new(),
        });
    }
    by_mac.into_values().collect()
}

fn valid_mac(value: &str) -> bool {
    let parts = value.split(':').collect::<Vec<_>>();
    parts.len() == 6
        && parts
            .iter()
            .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(crate) fn inspect_dns_topology(
    settings: &CaptureSettings,
    core_dns_port: u16,
    dhcp_uci: &str,
    adguard_yaml: Option<(&str, &str)>,
    read_external_file: impl Fn(&str) -> Option<String>,
    mut listener_state: impl FnMut(u16) -> DnsListenerState,
) -> DnsTopologyReport {
    let DnsmasqUciConfig { port, servers } = parse_dnsmasq_uci(dhcp_uci);
    let dnsmasq_listening = port != 0 && listener_state(port) != DnsListenerState::Unavailable;
    let loop_detected = servers.iter().any(|server| {
        targets_loopback_port(server, core_dns_port)
            || settings
                .front_dns_port
                .is_some_and(|front| targets_loopback_port(server, front))
    });
    let dnsmasq = DnsmasqInspection {
        port,
        listening: dnsmasq_listening,
        servers,
        loop_detected,
    };

    let adguard = adguard_yaml.map_or_else(AdGuardInspection::default, |(path, yaml)| {
        parse_adguard_yaml(
            path,
            yaml,
            core_dns_port,
            &read_external_file,
            &mut listener_state,
        )
    });

    let mut issues = Vec::new();
    if dnsmasq.loop_detected {
        issues.push(DnsTopologyIssue {
            code: "dnsmasq_loop",
            severity: "error",
        });
    }
    if adguard.port == Some(53) && (dnsmasq.port == 53 || settings.front_dns_port.is_none()) {
        issues.push(DnsTopologyIssue {
            code: "adguard_port_53_conflict",
            severity: "error",
        });
    }
    if let Some(front) = settings.front_dns_port
        && front != core_dns_port
    {
        match listener_state(front) {
            DnsListenerState::Unavailable => issues.push(DnsTopologyIssue {
                code: "front_dns_not_listening",
                severity: "warning",
            }),
            DnsListenerState::LoopbackOnly => issues.push(DnsTopologyIssue {
                code: "front_dns_loopback_only",
                severity: "error",
            }),
            DnsListenerState::Ready => {}
        }
    }
    if adguard.detected && settings.front_dns_port == adguard.port && adguard.port.is_some() {
        if adguard.loopback_only {
            issues.push(DnsTopologyIssue {
                code: "adguard_loopback_only",
                severity: "error",
            });
        }
        if adguard.upstream_file_missing {
            issues.push(DnsTopologyIssue {
                code: "adguard_upstream_file_missing",
                severity: "error",
            });
        } else if !adguard.points_to_core {
            issues.push(DnsTopologyIssue {
                code: "adguard_missing_core_upstream",
                severity: "warning",
            });
        }
        if adguard.points_to_core && adguard.cache_optimistic {
            issues.push(DnsTopologyIssue {
                code: "adguard_cache_optimistic",
                severity: "warning",
            });
        }
        if !adguard.foreign_encrypted_upstreams.is_empty() {
            issues.push(DnsTopologyIssue {
                code: "adguard_foreign_upstream",
                severity: "warning",
            });
        }
    }

    DnsTopologyReport {
        core_dns_port,
        dnsmasq,
        adguard,
        issues,
    }
}

fn parse_adguard_yaml(
    path: &str,
    yaml: &str,
    core_dns_port: u16,
    read_external_file: &impl Fn(&str) -> Option<String>,
    listener_state: &mut impl FnMut(u16) -> DnsListenerState,
) -> AdGuardInspection {
    let parsed: Value = serde_yaml::from_str(yaml).unwrap_or(Value::Null);
    let dns = &parsed["dns"];
    let port = dns["port"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0);
    let bind_hosts = dns["bind_hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|host| !host.is_empty())
        .collect::<Vec<_>>();
    let configured_loopback = !bind_hosts.is_empty()
        && bind_hosts
            .iter()
            .all(|host| *host == "127.0.0.1" || *host == "::1" || host.starts_with("127."));

    let upstream_dns_file = dns["upstream_dns_file"]
        .as_str()
        .map(str::trim)
        .filter(|file| !file.is_empty())
        .map(str::to_owned);

    let mut upstream_file_missing = false;
    let raw_lines: Vec<String> = if let Some(ext_path) = upstream_dns_file.as_deref() {
        if let Some(content) = read_external_file(ext_path) {
            content
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .map(str::to_owned)
                .collect()
        } else {
            upstream_file_missing = true;
            Vec::new()
        }
    } else {
        dns["upstream_dns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    };

    let points_to_core = raw_lines
        .iter()
        .any(|entry| targets_loopback_port(entry, core_dns_port));
    let foreign_encrypted_upstreams = raw_lines
        .iter()
        .filter(|entry| is_foreign_encrypted_upstream(entry))
        .map(|entry| truncate_preview(entry))
        .collect();
    let upstreams = raw_lines
        .iter()
        .take(12)
        .map(|entry| truncate_preview(entry))
        .collect();
    let cache_optimistic = dns["cache_optimistic"].as_bool() == Some(true);
    let state = port.map_or(DnsListenerState::Unavailable, listener_state);
    let listening = state == DnsListenerState::Ready;
    let loopback_only = configured_loopback || state == DnsListenerState::LoopbackOnly;
    AdGuardInspection {
        detected: true,
        config_path: Some(path.to_owned()),
        port,
        listening,
        loopback_only,
        upstream_dns_file,
        upstream_file_missing,
        upstreams,
        points_to_core,
        foreign_encrypted_upstreams,
        cache_optimistic,
    }
}

fn truncate_preview(line: &str) -> String {
    if line.chars().count() <= MAX_UPSTREAM_PREVIEW {
        return line.to_owned();
    }
    let head: String = line.chars().take(64).collect();
    let tail = line.rsplit_once(']').map_or("", |(_, suffix)| suffix);
    format!("{head}...]{tail}")
}

fn targets_loopback_port(entry: &str, wanted_port: u16) -> bool {
    let after_bracket = entry
        .rsplit_once(']')
        .map_or(entry, |(_, tail)| tail)
        .trim();
    let target = if after_bracket.starts_with('/') {
        after_bracket
            .rsplit_once('/')
            .map_or(after_bracket, |(_, tail)| tail)
            .trim()
    } else {
        after_bracket
    };
    for prefix in [
        "127.0.0.1:",
        "127.0.0.1#",
        "localhost:",
        "localhost#",
        "[::1]:",
        "::1#",
        "udp://127.0.0.1:",
        "tcp://127.0.0.1:",
    ] {
        if let Some(port_text) = target.strip_prefix(prefix) {
            let digits = port_text
                .split(['/', ' '])
                .next()
                .unwrap_or("")
                .parse::<u16>();
            if digits == Ok(wanted_port) {
                return true;
            }
        }
    }
    false
}

fn is_foreign_encrypted_upstream(entry: &str) -> bool {
    let lower = entry.to_ascii_lowercase();
    if !(lower.starts_with("https://")
        || lower.starts_with("tls://")
        || lower.starts_with("quic://"))
    {
        return false;
    }
    [
        "dns.google",
        "8.8.8.8",
        "8.8.4.4",
        "cloudflare-dns.com",
        "1.1.1.1",
        "1.0.0.1",
        "dns.quad9.net",
        "9.9.9.9",
        "opendns.com",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}
