//! Pure analyzer extracting DNS servers, `FakeIP` pools, HTTPS policy, and TUN hijack state
//! from effective `sing-box` (JSON) or `mihomo` (YAML-as-JSON) runtime configurations.
use serde_json::Value;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct CoreRemoteDns {
    pub label: String,
    pub detour_proxy: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct CoreDnsSummary {
    pub present: bool,
    pub fakeip_v4: Option<String>,
    pub fakeip_v6: Option<String>,
    pub local_servers: Vec<String>,
    pub remote_servers: Vec<CoreRemoteDns>,
    pub rejects_https: bool,
    pub tun_hijacks_dns: bool,
    pub rule_count: usize,
}

impl CoreDnsSummary {
    pub fn from_config(core_name: &str, cfg: Option<&Value>) -> Self {
        let Some(root) = cfg else {
            return Self::default();
        };
        if core_name.eq_ignore_ascii_case("mihomo") || root.get("proxies").is_some() {
            return parse_mihomo_dns(root);
        }
        parse_singbox_dns(root)
    }

    pub fn fakeip_display(&self) -> Option<String> {
        match (&self.fakeip_v4, &self.fakeip_v6) {
            (Some(v4), Some(v6)) => Some(format!("{v4}, {v6}")),
            (Some(v4), None) => Some(v4.clone()),
            (None, Some(v6)) => Some(v6.clone()),
            (None, None) => None,
        }
    }
}

fn parse_singbox_dns(root: &Value) -> CoreDnsSummary {
    let dns = &root["dns"];
    if dns.is_null() {
        return CoreDnsSummary::default();
    }
    let mut out = CoreDnsSummary {
        present: true,
        fakeip_v4: dns["fakeip"]["inet4_range"].as_str().map(str::to_owned),
        fakeip_v6: dns["fakeip"]["inet6_range"].as_str().map(str::to_owned),
        rule_count: dns["rules"].as_array().map_or(0, Vec::len),
        ..CoreDnsSummary::default()
    };

    for srv in dns["servers"].as_array().into_iter().flatten() {
        inspect_singbox_server(srv, &mut out);
    }
    for rule in dns["rules"].as_array().into_iter().flatten() {
        let hits_https = rule["query_type"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("HTTPS")))
            || rule["query_type"].as_str() == Some("HTTPS");
        let rejects = rule["action"].as_str() == Some("reject")
            || rule["outbound"].as_str() == Some("block")
            || rule.get("rcode").is_some();
        if hits_https && rejects {
            out.rejects_https = true;
        }
    }
    out.tun_hijacks_dns = root["route"]["rules"].as_array().is_some_and(|arr| {
        arr.iter().any(|r| {
            r["action"].as_str() == Some("hijack-dns")
                || r["outbound"].as_str() == Some("dns-out")
                || r["ip_cidr"]
                    .as_array()
                    .is_some_and(|ips| ips.iter().any(|v| v.as_str() == Some("192.0.2.1/32")))
        })
    });
    out
}

fn inspect_singbox_server(srv: &Value, out: &mut CoreDnsSummary) {
    let stype = srv["type"].as_str().unwrap_or("");
    let addr = srv["address"]
        .as_str()
        .or_else(|| srv["server"].as_str())
        .unwrap_or("");
    let port = srv["server_port"].as_u64();
    let tag = srv["tag"].as_str().unwrap_or("dns");
    if stype == "fakeip" || addr.starts_with("fakeip") {
        if out.fakeip_v4.is_none() {
            out.fakeip_v4 = srv["inet4_range"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| Some("198.18.0.0/15".into()));
        }
        if out.fakeip_v6.is_none() {
            out.fakeip_v6 = srv["inet6_range"].as_str().map(str::to_owned);
        }
        return;
    }
    if matches!(addr, "rcode://success" | "rcode://name_error" | "block") {
        return;
    }
    let endpoint = match (!stype.is_empty() && stype != "udp", port) {
        (true, Some(p)) if !addr.contains("://") => format!("{stype}://{addr}:{p}"),
        (_, Some(p)) if !addr.contains(':') => format!("{addr}:{p}"),
        _ if !addr.is_empty() => addr.to_owned(),
        _ => stype.to_owned(),
    };
    let detour = srv["detour"].as_str().unwrap_or("");
    let is_local = stype == "local"
        || detour.eq_ignore_ascii_case("direct")
        || is_domestic_label(tag)
        || is_domestic_label(&endpoint);
    if is_local {
        out.local_servers.push(format!("{tag} ({endpoint})"));
    } else if !endpoint.is_empty() {
        out.remote_servers.push(CoreRemoteDns {
            label: format!("{tag} ({endpoint})"),
            detour_proxy: !detour.eq_ignore_ascii_case("direct"),
        });
    }
}

fn parse_mihomo_dns(root: &Value) -> CoreDnsSummary {
    let dns = &root["dns"];
    if dns.is_null() {
        return CoreDnsSummary::default();
    }
    let enhanced = dns["enhanced-mode"].as_str().unwrap_or("");
    let fakeip_v4 = (enhanced.eq_ignore_ascii_case("fake-ip")).then(|| {
        dns["fake-ip-range"]
            .as_str()
            .unwrap_or("198.18.0.1/16")
            .to_owned()
    });
    let fakeip_v6 = (enhanced.eq_ignore_ascii_case("fake-ip"))
        .then(|| dns["fake-ip-range6"].as_str().map(str::to_owned))
        .flatten();
    let mut local_servers = Vec::new();
    for key in ["default-nameserver", "direct-nameserver"] {
        for v in dns[key].as_array().into_iter().flatten() {
            if let Some(s) = v.as_str() {
                local_servers.push(s.to_owned());
            }
        }
    }
    let mut remote_servers = Vec::new();
    for key in ["nameserver", "fallback"] {
        for v in dns[key].as_array().into_iter().flatten() {
            if let Some(s) = v.as_str() {
                if is_domestic_label(s) {
                    if !local_servers.contains(&s.to_owned()) {
                        local_servers.push(s.to_owned());
                    }
                } else {
                    remote_servers.push(CoreRemoteDns {
                        label: s.to_owned(),
                        detour_proxy: dns["respect-rules"].as_bool() == Some(true)
                            || s.contains("https://")
                            || s.contains("tls://"),
                    });
                }
            }
        }
    }
    let rule_count = dns["nameserver-policy"]
        .as_object()
        .map_or(0, serde_json::Map::len);
    let tun_hijacks_dns = root["tun"]["enable"].as_bool() == Some(true)
        && root["tun"]["dns-hijack"]
            .as_array()
            .is_some_and(|a| !a.is_empty());
    CoreDnsSummary {
        present: true,
        fakeip_v4,
        fakeip_v6,
        local_servers,
        remote_servers,
        rejects_https: false,
        tun_hijacks_dns,
        rule_count,
    }
}

fn is_domestic_label(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    [
        "127.0.0.1",
        "local",
        "direct",
        "cn",
        "223.5.5.5",
        "223.6.6.6",
        "119.29.29.29",
        "114.114.114.114",
        "alidns",
        "doh.pub",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}
