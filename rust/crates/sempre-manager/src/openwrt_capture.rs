//! `OpenWrt` gateway capture settings, manual `GeoIP` refresh, and `dnsmasq` port alignment.
use std::{fs, path::Path};

use sempre_state::RuntimeState;
use sempre_transparent::{CaptureIntent, CaptureSettings};
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;

use crate::{Manager, ManagerError, ValidationRunner, VersionRunner};

const DHCP_CONFIG: &str = "/etc/config/dhcp";

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct DnsmasqUciConfig {
    pub port: u16,
    pub servers: Vec<String>,
}

pub fn parse_dnsmasq_uci(text: &str) -> DnsmasqUciConfig {
    let mut sections: Vec<(bool, u16, Vec<String>)> = Vec::new();
    let mut current: Option<(bool, u16, Vec<String>)> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(keyword) = parts.next() else {
            continue;
        };
        if keyword == "config" {
            if let Some(sec) = current.take() {
                sections.push(sec);
            }
            if parts.next().map(unquote) == Some("dnsmasq") {
                current = Some((false, 53_u16, Vec::new()));
            }
            continue;
        }
        let Some(sec) = current.as_mut() else {
            continue;
        };
        if !matches!(keyword, "option" | "list") {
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
        match key {
            "disabled" => sec.0 = matches!(value, "1" | "true" | "yes"),
            "port" => {
                if let Ok(parsed) = value.parse::<u16>() {
                    sec.1 = parsed;
                }
            }
            "server" => sec.2.push(value.to_owned()),
            _ => {}
        }
    }
    if let Some(sec) = current {
        sections.push(sec);
    }
    sections
        .into_iter()
        .find(|(disabled, _, _)| !*disabled)
        .map_or_else(
            || DnsmasqUciConfig {
                port: 53,
                servers: Vec::new(),
            },
            |(_, port, servers)| DnsmasqUciConfig { port, servers },
        )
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

impl<R: VersionRunner> Manager<R> {
    pub fn capture_settings(&self) -> Result<CaptureSettings, ManagerError> {
        Ok(CaptureSettings::load(
            &self.store.layout().capture_settings,
        )?)
    }

    pub fn capture_status(&self) -> Value {
        let Some(capture) = self.transparent.capture() else {
            return json!({ "active": false });
        };
        let mut status = capture.status();
        if let Some(age) = capture.cn_list_age()
            && let Some(object) = status.as_object_mut()
        {
            object.insert("cn_list_age_seconds".into(), json!(age.as_secs()));
        }
        status
    }

    pub async fn capture_live_status(&self) -> Value {
        let Some(capture) = self.transparent.capture() else {
            return json!({ "active": false });
        };
        let mut status = capture.live_status().await;
        if let Some(age) = capture.cn_list_age()
            && let Some(object) = status.as_object_mut()
        {
            object.insert("cn_list_age_seconds".into(), json!(age.as_secs()));
        }
        status
    }

    pub fn capture_dns_listening(&self, port: u16) -> bool {
        self.transparent
            .capture()
            .is_some_and(|capture| capture.dns_listening(port))
    }

    pub fn capture_dns_listener_state(&self, port: u16) -> sempre_transparent::DnsListenerState {
        self.transparent.capture().map_or(
            sempre_transparent::DnsListenerState::Unavailable,
            |capture| capture.dns_listener_state(port),
        )
    }

    fn explicit_local_dns_port_configured(&self) -> bool {
        let Ok(doc) = self.store.read() else {
            return false;
        };
        let Some(active_id) = doc.active_profile_id.as_deref() else {
            return false;
        };
        let Ok(catalog) = self.subscriptions.read() else {
            return false;
        };
        catalog
            .profiles
            .iter()
            .find(|profile| profile.id == active_id)
            .and_then(|profile| profile.dns.pointer("/shared/localDnsPort"))
            .and_then(Value::as_u64)
            .is_some_and(|port| port != 0 && port != 53)
    }

    pub(crate) fn adapt_openwrt_local_dns(&self, runtime_config: &Path) {
        if self.explicit_local_dns_port_configured() {
            return;
        }
        let Ok(dhcp) = fs::read_to_string(DHCP_CONFIG) else {
            return;
        };
        let port = parse_dnsmasq_uci(&dhcp).port;
        if port == 0 || port == 53 {
            return;
        }
        let Ok(data) = fs::read(runtime_config) else {
            return;
        };
        let Ok(mut document) = serde_json::from_slice::<Value>(&data) else {
            return;
        };
        if !rewrite_loopback_dns_port(&mut document, port) {
            return;
        }
        let Ok(mut encoded) = serde_json::to_vec_pretty(&document) else {
            return;
        };
        encoded.push(b'\n');
        if sempre_state::write_atomic(runtime_config, &encoded, 0o600).is_ok() {
            self.log_supervisor(&format!(
                "adapted OpenWrt local DNS upstream to 127.0.0.1:{port}"
            ));
        }
    }
}

impl<R: VersionRunner + ValidationRunner> Manager<R> {
    pub async fn update_capture_settings(
        &self,
        settings: CaptureSettings,
    ) -> Result<(CaptureSettings, Value), ManagerError> {
        if !self.store.layout().openwrt {
            return Err(ManagerError::InvalidOperation(
                "Gateway capture is only available on OpenWrt".into(),
            ));
        }
        let normalized = normalize_settings(settings)?;
        let _gate = self.runtime_rules_gate.lock().await;
        let mut encoded = serde_json::to_vec_pretty(&normalized).map_err(|error| {
            ManagerError::InvalidOperation(format!("encode capture settings: {error}"))
        })?;
        encoded.push(b'\n');

        let document = self.store.read()?;
        if document.runtime.state == RuntimeState::Running {
            if !normalized.enabled {
                self.withdraw_capture().await?;
            } else if let Some(capture) = self.transparent.capture()
                && let Some(runtime_path) = document.runtime.runtime_config.as_deref()
            {
                let data = fs::read(runtime_path)
                    .map_err(|error| ManagerError::io("read runtime configuration", error))?;
                let config = serde_json::from_slice::<Value>(&data).map_err(|error| {
                    ManagerError::InvalidOperation(format!("decode runtime configuration: {error}"))
                })?;
                let intent = CaptureIntent::from_config(normalized.clone(), &config)?;
                let probe_ok = if intent.dns_port != intent.core_dns_port
                    && capture.dns_listening(intent.dns_port)
                {
                    Some(
                        sempre_transparent::probe_udp_dns(
                            intent.dns_port,
                            std::time::Duration::from_millis(1500),
                        )
                        .await,
                    )
                } else {
                    None
                };
                capture.apply_with_dns_health(&intent, probe_ok).await?;
            }
        }
        sempre_state::write_atomic(&self.store.layout().capture_settings, &encoded, 0o600)
            .map_err(|error| ManagerError::io("write capture settings", error))?;
        Ok((normalized, self.capture_live_status().await))
    }

    pub async fn refresh_capture_geoip(&self) -> Result<Value, ManagerError> {
        let Some(capture) = self.transparent.capture() else {
            return Err(ManagerError::InvalidOperation(
                "Gateway capture is only available on OpenWrt".into(),
            ));
        };
        let _gate = self.runtime_rules_gate.lock().await;
        let settings = self.capture_settings()?;
        let text = self.fetch_cn_list(&settings.geoip_update_url).await?;
        let previous = capture.read_cn_list();
        capture.install_cn_list(&text)?;
        let document = self.store.read()?;
        if settings.enabled
            && document.runtime.state == RuntimeState::Running
            && let Some(runtime_path) = document.runtime.runtime_config.as_deref()
            && let Ok(data) = fs::read(runtime_path)
            && let Ok(config) = serde_json::from_slice::<Value>(&data)
        {
            let intent = CaptureIntent::from_config(settings, &config)?;
            if let Err(error) = capture.apply(&intent).await {
                if let Some(previous) = previous {
                    let _ = capture.install_cn_list(&previous);
                }
                return Err(error.into());
            }
        }
        Ok(self.capture_status())
    }
}

pub(crate) fn rewrite_loopback_dns_port(document: &mut Value, port: u16) -> bool {
    let Some(servers) = document
        .get_mut("dns")
        .and_then(|dns| dns.get_mut("servers"))
        .and_then(Value::as_array_mut)
    else {
        return false;
    };
    let mut changed = false;
    for server in servers {
        let tag = server.get("tag").and_then(Value::as_str);
        if !matches!(tag, Some("local" | "local_v4")) {
            continue;
        }
        if server.get("server").and_then(Value::as_str) == Some("127.0.0.1")
            && server
                .get("server_port")
                .and_then(Value::as_u64)
                .unwrap_or(53)
                == 53
        {
            server["server_port"] = json!(port);
            changed = true;
        } else if matches!(
            server.get("address").and_then(Value::as_str),
            Some("127.0.0.1" | "127.0.0.1:53" | "udp://127.0.0.1:53")
        ) {
            server["address"] = json!(format!("127.0.0.1:{port}"));
            changed = true;
        }
    }
    changed
}

fn normalize_settings(mut settings: CaptureSettings) -> Result<CaptureSettings, ManagerError> {
    if settings.front_dns_port == Some(0) {
        return Err(ManagerError::InvalidOperation(
            "front_dns_port must be between 1 and 65535".into(),
        ));
    }
    settings.lan_interfaces = normalize_names(&settings.lan_interfaces)?;
    settings.offload_wan_interfaces = normalize_names(&settings.offload_wan_interfaces)?;
    settings.bypass_macs = normalize_macs(&settings.bypass_macs)?;
    let url = settings.geoip_update_url.trim();
    settings.geoip_update_url = if url.is_empty() {
        CaptureSettings::default().geoip_update_url
    } else {
        let parsed = Url::parse(url).map_err(|error| {
            ManagerError::InvalidOperation(format!("invalid GeoIP update URL: {error}"))
        })?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(ManagerError::InvalidOperation(
                "GeoIP update URL must be an HTTP or HTTPS URL".into(),
            ));
        }
        url.to_owned()
    };
    Ok(settings)
}

fn normalize_names(values: &[String]) -> Result<Vec<String>, ManagerError> {
    let mut out = Vec::new();
    for raw in values {
        let name = raw.trim();
        if name.is_empty() {
            continue;
        }
        if !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-'))
        {
            return Err(ManagerError::InvalidOperation(format!(
                "invalid interface name {name:?}"
            )));
        }
        if !out.iter().any(|existing| existing == name) {
            out.push(name.to_owned());
        }
    }
    Ok(out)
}

fn normalize_macs(values: &[String]) -> Result<Vec<String>, ManagerError> {
    let mut out = Vec::new();
    for raw in values {
        let mac = raw.trim().to_ascii_lowercase();
        if mac.is_empty() {
            continue;
        }
        let valid = {
            let parts = mac.split(':').collect::<Vec<_>>();
            parts.len() == 6
                && parts
                    .iter()
                    .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()))
        };
        if !valid {
            return Err(ManagerError::InvalidOperation(format!(
                "invalid bypass MAC {raw:?}"
            )));
        }
        if !out.iter().any(|existing| existing == &mac) {
            out.push(mac);
        }
    }
    Ok(out)
}
