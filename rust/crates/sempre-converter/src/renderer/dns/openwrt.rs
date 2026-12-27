use serde_json::{Value, json};

use crate::Target;

use super::{SharedDns, modern_local};

const PRIVATE_CIDRS: [&str; 5] = [
    "0.0.0.0/8",
    "127.0.0.0/8",
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
];

pub(super) fn render(target: &Target, shared: &SharedDns, source: &Value) -> Value {
    let modern = target.version != "11";
    let response_matching = target.version == "14";
    let (local_dns, local_system) = shared.local_server();
    let legacy_local = if local_system {
        local_dns.to_owned()
    } else if shared.local_transport == "tls" {
        format!("tls://{local_dns}:{}", shared.local_port)
    } else if shared.local_port != 53 {
        format!("udp://{local_dns}:{}", shared.local_port)
    } else {
        local_dns.to_owned()
    };
    let mut servers = vec![if modern {
        modern_local("local", local_dns, shared)
    } else {
        json!({ "tag": "local", "address": legacy_local, "detour": "direct" })
    }];
    if shared.fakeip_enabled() {
        servers.push(if modern {
            json!({ "type": "fakeip", "tag": "fakeip", "inet4_range": shared.fakeip_ipv4_range, "inet6_range": shared.fakeip_ipv6_range })
        } else {
            json!({ "tag": "fakeip", "address": "fakeip", "strategy": "ipv4_only" })
        });
    }
    if !local_system {
        servers.push(if modern {
            modern_local("local_v4", local_dns, shared)
        } else {
            json!({ "tag": "local_v4", "address": legacy_local, "strategy": "ipv4_only", "detour": "direct" })
        });
    }

    let mut rules = Vec::new();
    if shared.reject_https() {
        rules.push(json!({ "query_type": ["HTTPS"], "action": "reject" }));
    }
    if response_matching {
        rules.push(json!({ "action": "evaluate", "server": "local" }));
    }
    let mut private = json!({ "ip_cidr": PRIVATE_CIDRS, "server": "local" });
    if modern {
        private["action"] = json!("route");
    }
    if response_matching {
        private["match_response"] = json!(true);
    }
    rules.push(private);
    if shared.cn_domain_local_dns() && shared.cn_domain_rule_set.enabled {
        let mut cn = json!({ "rule_set": ["geosite-cn"], "server": "local" });
        if modern {
            cn["action"] = json!("route");
        }
        rules.push(cn);
    }
    if shared.cn_ip_local_dns() && shared.cn_ip_rule_set.enabled {
        let mut conditions = vec![json!({ "rule_set": ["geoip-cn"] })];
        if shared.exclude_hk_from_cn_ip() && shared.hk_ip_rule_set.enabled {
            conditions.push(json!({ "rule_set": ["geoip-hk"], "invert": true }));
        }
        if source
            .pointer("/shared/gfwBlackRuleSetUrl")
            .and_then(Value::as_str)
            .is_some_and(|url| !url.trim().is_empty())
        {
            conditions.push(json!({ "rule_set": ["geoip-gfwblack"], "invert": true }));
        }
        let mut cn =
            json!({ "type": "logical", "mode": "and", "rules": conditions, "server": "local" });
        if modern {
            cn["action"] = json!("route");
        }
        if response_matching {
            for condition in cn["rules"].as_array_mut().expect("logical rules") {
                condition["match_response"] = json!(true);
            }
        }
        rules.push(cn);
    }
    if shared.fakeip_enabled() {
        push_fakeip_rules(&mut rules, shared, modern, response_matching);
    }

    if modern {
        let mut output = json!({ "servers": servers, "rules": rules, "independent_cache": false, "final": "local" });
        if shared.prefer_ipv4() {
            output["strategy"] = json!("prefer_ipv4");
        }
        output
    } else {
        let mut output = json!({
            "disable_cache": false, "servers": servers, "rules": rules,
            "disable_expire": false, "independent_cache": false, "reverse_mapping": false
        });
        if shared.prefer_ipv4() {
            output["strategy"] = json!("prefer_ipv4");
        }
        if shared.fakeip_enabled() {
            output["fakeip"] = json!({ "enabled": true, "inet4_range": shared.fakeip_ipv4_range, "inet6_range": shared.fakeip_ipv6_range });
        }
        output
    }
}

fn push_fakeip_rules(
    rules: &mut Vec<Value>,
    shared: &SharedDns,
    modern: bool,
    response_matching: bool,
) {
    let mut fakeip = json!({
        "disable_cache": false, "rewrite_ttl": shared.fakeip_ttl,
        "query_type": ["A", "AAAA"], "server": "fakeip"
    });
    if response_matching {
        // sing-box 1.14 refuses to start on the rule `strategy` option, so an empty AAAA
        // answer keeps FakeIP IPv4-only.
        rules.push(json!({ "query_type": ["AAAA"], "action": "predefined" }));
        fakeip["query_type"] = json!(["A"]);
        fakeip["action"] = json!("route");
    } else if modern {
        fakeip["action"] = json!("route");
        fakeip["strategy"] = json!("ipv4_only");
    }
    rules.push(fakeip);
}
