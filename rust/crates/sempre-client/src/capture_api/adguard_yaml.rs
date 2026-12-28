//! Pure `AdGuard Home` YAML and `OpenWrt` UCI transformations, plus `bcrypt` password hashing.
use std::path::Path;

use serde_yaml::{Mapping, Value};

pub(super) const DEFAULT_CONFIG_PATH: &str = "/etc/adguardhome/adguardhome.yaml";
pub(super) const DEFAULT_DNS_PORT: u16 = 5553;
pub(super) const DEFAULT_WEB_PORT: u16 = 3000;
const PROBE_DOMAIN: &str = "sempre-probe.alt";
const LEGACY_PROBE_DOMAINS: [&str; 2] = ["localhost", "sempre-probe.invalid"];
const FORBIDDEN_CONFIG_DIRS: [&str; 14] = [
    "",
    "/",
    "/etc",
    "/usr",
    "/usr/bin",
    "/usr/sbin",
    "/bin",
    "/sbin",
    "/lib",
    "/var",
    "/tmp",
    "/root",
    "/proc",
    "/sys",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct AdGuardUci {
    /// `None` when `/etc/config/adguardhome` omits `option enabled` (vanilla `OpenWrt`).
    pub enabled: Option<bool>,
    pub config_file: String,
    pub user: String,
    pub group: String,
    pub jail_mounts: Vec<String>,
}

impl Default for AdGuardUci {
    fn default() -> Self {
        Self {
            enabled: None,
            config_file: DEFAULT_CONFIG_PATH.into(),
            user: "adguardhome".into(),
            group: "adguardhome".into(),
            jail_mounts: Vec::new(),
        }
    }
}

pub(super) fn validate_safe_config_path(config_file: &str) -> Result<(), String> {
    let trimmed = config_file.trim();
    let path = Path::new(trimmed);
    if !trimmed.starts_with('/') || path.file_name().is_none() {
        return Err(format!(
            "AdGuard Home config path {config_file:?} must be an absolute file path"
        ));
    }
    let parent = path
        .parent()
        .and_then(Path::to_str)
        .map_or("", |dir| dir.trim_end_matches('/'));
    let normalized = if parent.is_empty() { "/" } else { parent };
    if FORBIDDEN_CONFIG_DIRS.contains(&normalized) {
        return Err(format!(
            "AdGuard Home config must reside in its own dedicated directory (for example {DEFAULT_CONFIG_PATH}), not directly in {normalized}"
        ));
    }
    Ok(())
}

pub(super) fn parse_uci(text: &str) -> AdGuardUci {
    let mut out = AdGuardUci::default();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(kind) = parts.next() else { continue };
        if !matches!(kind, "option" | "list") {
            continue;
        }
        let Some(raw_key) = parts.next() else {
            continue;
        };
        let key = unquote(raw_key);
        let rest = line.split_once(raw_key).map_or("", |(_, tail)| tail).trim();
        let value = unquote(rest);
        if value.is_empty() {
            continue;
        }
        match (kind, key) {
            ("option", "enabled") => out.enabled = Some(matches!(value, "1" | "true" | "yes")),
            ("option", "config_file" | "config") => value.clone_into(&mut out.config_file),
            ("option", "user") => value.clone_into(&mut out.user),
            ("option", "group") => value.clone_into(&mut out.group),
            ("list", "jail_mount" | "jail_mount_rw") => out.jail_mounts.push(value.to_owned()),
            _ => {}
        }
    }
    out
}

fn unquote(value: &str) -> &str {
    let trimmed = value.trim();
    trimmed
        .strip_prefix('\'')
        .and_then(|inner| inner.strip_suffix('\''))
        .or_else(|| {
            trimmed
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
        })
        .unwrap_or(trimmed)
}

pub(super) fn hash_bcrypt_password(password: &str) -> Result<String, String> {
    let bytes = password.as_bytes();
    if bytes.len() < 6 {
        return Err("AdGuard Home password must be at least 6 characters".into());
    }
    if bytes.len() > 72 {
        return Err("AdGuard Home bcrypt password must be at most 72 bytes".into());
    }
    bcrypt::hash_with_result(password, 10)
        .map(|parts| parts.format_for_version(bcrypt::Version::TwoA))
        .map_err(|error| format!("hash AdGuard Home password: {error}"))
}

pub(super) struct SetupParams<'a> {
    pub dns_port: u16,
    pub web_port: u16,
    pub core_dns_port: u16,
    pub dnsmasq_port: u16,
    pub keep_upstream_file: bool,
    pub admin_username: Option<&'a str>,
    pub admin_password_hash: Option<&'a str>,
}

pub(super) fn build_or_update_yaml(
    existing: Option<&str>,
    params: &SetupParams<'_>,
) -> Result<String, String> {
    let mut root = match existing.filter(|text| !text.trim().is_empty()) {
        Some(text) => {
            let parsed: Value = serde_yaml::from_str(text)
                .map_err(|error| format!("parse existing AdGuard Home YAML: {error}"))?;
            parsed
                .as_mapping()
                .cloned()
                .ok_or_else(|| "AdGuard Home YAML root must be a mapping".to_owned())?
        }
        None => Mapping::new(),
    };

    let http = ensure_mapping(&mut root, "http");
    let host_part = http
        .get(key("address"))
        .and_then(Value::as_str)
        .and_then(|addr| addr.rsplit_once(':').map(|(host, _)| host.trim()))
        .filter(|host| !host.is_empty())
        .unwrap_or("0.0.0.0")
        .to_owned();
    http.insert(
        key("address"),
        Value::String(format!("{host_part}:{}", params.web_port)),
    );

    if !has_any_user(&root) {
        let Some((username, hash)) = params
            .admin_username
            .filter(|name| !name.trim().is_empty())
            .zip(params.admin_password_hash)
        else {
            return Err(
                "AdGuard Home is not initialized yet; provide an admin username and password"
                    .into(),
            );
        };
        let mut entry = Mapping::new();
        entry.insert(key("name"), Value::String(username.trim().to_owned()));
        entry.insert(key("password"), Value::String(hash.to_owned()));
        root.insert(key("users"), Value::Sequence(vec![Value::Mapping(entry)]));
    }

    let local_port = if params.dnsmasq_port == 0 {
        53
    } else {
        params.dnsmasq_port
    };
    let recommended_upstreams = vec![
        Value::String(format!("127.0.0.1:{}", params.core_dns_port)),
        Value::String(format!(
            "[/lan/local/in-addr.arpa/ip6.arpa/]127.0.0.1:{local_port}"
        )),
    ];

    let dns = ensure_mapping(&mut root, "dns");
    dns.insert(
        key("bind_hosts"),
        Value::Sequence(vec![Value::String("0.0.0.0".into())]),
    );
    dns.insert(key("port"), Value::Number(params.dns_port.into()));
    dns.insert(key("cache_optimistic"), Value::Bool(false));

    let existing_file = dns
        .get(key("upstream_dns_file"))
        .and_then(Value::as_str)
        .map_or("", str::trim)
        .to_owned();
    if !params.keep_upstream_file || existing_file.is_empty() {
        dns.insert(key("upstream_dns_file"), Value::String(String::new()));
        dns.insert(key("upstream_dns"), Value::Sequence(recommended_upstreams));
    }
    if !dns.contains_key(key("bootstrap_dns")) {
        dns.insert(
            key("bootstrap_dns"),
            Value::Sequence(vec![
                Value::String("223.5.5.5".into()),
                Value::String("119.29.29.29".into()),
            ]),
        );
    }
    dns.insert(key("resolve_clients"), Value::Bool(true));
    dns.insert(key("use_private_ptr_resolvers"), Value::Bool(true));
    dns.insert(
        key("local_ptr_upstreams"),
        Value::Sequence(vec![Value::String(format!("127.0.0.1:{local_port}"))]),
    );

    ensure_ignored_domain(&mut root, "querylog", PROBE_DOMAIN);
    ensure_ignored_domain(&mut root, "statistics", PROBE_DOMAIN);

    if !root.contains_key(key("schema_version")) {
        root.insert(key("schema_version"), Value::Number(20.into()));
    }

    serde_yaml::to_string(&Value::Mapping(root))
        .map_err(|error| format!("encode AdGuard Home YAML: {error}"))
}

pub(super) fn reset_password_in_yaml(
    existing: &str,
    username: &str,
    password_hash: &str,
) -> Result<String, String> {
    let username = username.trim();
    if username.is_empty() {
        return Err("AdGuard Home username cannot be empty".into());
    }
    let parsed: Value = serde_yaml::from_str(existing)
        .map_err(|error| format!("parse AdGuard Home YAML: {error}"))?;
    let mut root = parsed
        .as_mapping()
        .cloned()
        .ok_or_else(|| "AdGuard Home YAML root must be a mapping".to_owned())?;
    let Some(users) = root
        .get_mut(key("users"))
        .and_then(Value::as_sequence_mut)
        .filter(|list| !list.is_empty())
    else {
        return Err("AdGuard Home has no configured admin users; run One-Click Setup first".into());
    };
    let existing_names = users
        .iter()
        .filter_map(|item| item.get("name").and_then(Value::as_str))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let Some(slot) = users.iter_mut().find(|item| {
        item.get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| name == username)
    }) else {
        return Err(format!(
            "AdGuard Home user {username:?} does not exist (configured users: {})",
            existing_names.join(", ")
        ));
    };
    if let Some(map) = slot.as_mapping_mut() {
        map.insert(key("password"), Value::String(password_hash.to_owned()));
    }
    serde_yaml::to_string(&Value::Mapping(root))
        .map_err(|error| format!("encode AdGuard Home YAML: {error}"))
}

pub(super) fn extract_usernames_and_web_port(yaml: &str) -> (Vec<String>, Option<u16>) {
    let Ok(parsed) = serde_yaml::from_str::<Value>(yaml) else {
        return (Vec::new(), None);
    };
    let usernames = parsed
        .get("users")
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("name").and_then(Value::as_str))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let web_port = parsed
        .get("http")
        .and_then(|http| http.get("address"))
        .and_then(Value::as_str)
        .or_else(|| parsed.get("bind_port").and_then(Value::as_str))
        .and_then(|addr| addr.rsplit(':').next())
        .and_then(|port| port.trim().parse::<u16>().ok())
        .or_else(|| {
            parsed
                .get("bind_port")
                .and_then(Value::as_u64)
                .and_then(|port| u16::try_from(port).ok())
        })
        .filter(|port| *port != 0);
    (usernames, web_port)
}

pub(super) fn extract_dns_port(yaml: &str) -> Option<u16> {
    serde_yaml::from_str::<serde_json::Value>(yaml)
        .ok()
        .and_then(|doc| doc["dns"]["port"].as_u64())
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0)
}

fn has_any_user(root: &Mapping) -> bool {
    root.get(key("users"))
        .and_then(Value::as_sequence)
        .is_some_and(|users| !users.is_empty())
}

fn ensure_ignored_domain(root: &mut Mapping, section_name: &str, domain: &str) {
    let section = ensure_mapping(root, section_name);
    section.insert(key("ignored_enabled"), Value::Bool(true));
    let k = key("ignored");
    if !section.get(&k).is_some_and(Value::is_sequence) {
        section.insert(k.clone(), Value::Sequence(Vec::new()));
    }
    if let Some(seq) = section.get_mut(&k).and_then(Value::as_sequence_mut) {
        seq.retain(|item| {
            !item
                .as_str()
                .is_some_and(|existing| LEGACY_PROBE_DOMAINS.contains(&existing))
        });
        if !seq.iter().any(|item| {
            item.as_str()
                .is_some_and(|d| d.eq_ignore_ascii_case(domain))
        }) {
            seq.push(Value::String(domain.to_owned()));
        }
    }
}

fn ensure_mapping<'a>(parent: &'a mut Mapping, field: &str) -> &'a mut Mapping {
    let k = key(field);
    if !parent.get(&k).is_some_and(Value::is_mapping) {
        parent.insert(k.clone(), Value::Mapping(Mapping::new()));
    }
    parent
        .get_mut(&k)
        .and_then(Value::as_mapping_mut)
        .expect("mapping inserted")
}

fn key(name: &str) -> Value {
    Value::String(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adguard_yaml_setup_and_password_reset_preserve_existing_fields_and_verify_bcrypt() {
        assert!(validate_safe_config_path("/etc/adguardhome/adguardhome.yaml").is_ok());
        assert!(validate_safe_config_path("/etc/AdGuardHome.yaml").is_err());

        let vanilla_uci = parse_uci("config adguardhome 'config'\n");
        assert_eq!(vanilla_uci.enabled, None);

        let uci = parse_uci(
            "config adguardhome 'config'\n\toption enabled '1'\n\toption config_file '/etc/adguardhome/adguardhome.yaml'\n\tlist jail_mount '/etc/domains-min.txt'\n",
        );
        assert_eq!(uci.enabled, Some(true));
        assert_eq!(uci.config_file, "/etc/adguardhome/adguardhome.yaml");
        assert_eq!(uci.jail_mounts, vec!["/etc/domains-min.txt"]);

        let hash = hash_bcrypt_password("S3cur3Pass!").expect("hash");
        assert!(hash.starts_with("$2a$10$"));
        assert!(bcrypt::verify("S3cur3Pass!", &hash).expect("verify"));

        let created = build_or_update_yaml(
            None,
            &SetupParams {
                dns_port: 5553,
                web_port: 3000,
                core_dns_port: 1053,
                dnsmasq_port: 53,
                keep_upstream_file: false,
                admin_username: Some("admin"),
                admin_password_hash: Some(&hash),
            },
        )
        .expect("initial yaml");
        let other_hash = hash_bcrypt_password("OtherPass99!").expect("other hash");
        let re_synced = build_or_update_yaml(
            Some(&created),
            &SetupParams {
                dns_port: 5553,
                web_port: 3080,
                core_dns_port: 1053,
                dnsmasq_port: 53,
                keep_upstream_file: false,
                admin_username: Some("other_user"),
                admin_password_hash: Some(&other_hash),
            },
        )
        .expect("resync web port without touching existing admin");
        let (users, web_port) = extract_usernames_and_web_port(&re_synced);
        assert_eq!(users, vec!["admin"]);
        assert_eq!(web_port, Some(3080));

        let with_filter = format!("{re_synced}filters:\n  - enabled: true\n    id: 1\n");
        let new_hash = hash_bcrypt_password("NewPass789!").expect("new hash");
        assert!(reset_password_in_yaml(&with_filter, "unknown", &new_hash).is_err());
        let updated = reset_password_in_yaml(&with_filter, "admin", &new_hash).expect("reset");
        let doc: Value = serde_yaml::from_str(&updated).expect("valid yaml");
        assert_eq!(doc["users"][0]["name"].as_str(), Some("admin"));
        assert_eq!(doc["querylog"]["ignored_enabled"].as_bool(), Some(true));
        assert_eq!(doc["statistics"]["ignored_enabled"].as_bool(), Some(true));
        assert_eq!(
            doc["querylog"]["ignored"][0].as_str(),
            Some("sempre-probe.alt")
        );
        assert!(
            bcrypt::verify(
                "NewPass789!",
                doc["users"][0]["password"].as_str().expect("pw")
            )
            .expect("verify new")
        );
        assert_eq!(doc["filters"][0]["id"].as_i64(), Some(1));
    }
}
