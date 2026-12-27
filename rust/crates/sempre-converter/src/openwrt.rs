//! `OpenWrt` exports consume the router's listener and dashboard settings.
use crate::{CompileError, Profile};
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    dns_listen_port: Option<u16>,
    tproxy_port: Option<u16>,
    clash_api_port: Option<u16>,
    clash_api_secret: Option<String>,
    clash_api_ui_path: Option<String>,
}

fn explicit_settings(input: &Profile) -> Result<Settings, CompileError> {
    if input
        .extra
        .get("use_system_dns")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        return Ok(Settings::default());
    }
    let shared = crate::editor::apply(input)?
        .dns
        .get("shared")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    serde_json::from_value(shared).map_err(|error| CompileError::InvalidEditor {
        field: "dns_config",
        detail: error.to_string(),
    })
}

fn merge_defaults(profile: &mut Profile) -> Result<Settings, CompileError> {
    if !profile.dns.is_object() {
        profile.dns = serde_json::json!({});
    }
    let shared = profile
        .dns
        .as_object_mut()
        .expect("DNS object")
        .entry("shared")
        .or_insert_with(|| serde_json::json!({}));
    if !shared.is_object() {
        *shared = serde_json::json!({});
    }
    let shared = shared.as_object_mut().expect("shared DNS object");
    for (key, value) in crate::defaults::openwrt_dns_defaults() {
        shared.entry(key).or_insert(value);
    }
    serde_json::from_value(
        profile
            .dns
            .get("shared")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({})),
    )
    .map_err(|error| CompileError::InvalidEditor {
        field: "dns_config",
        detail: error.to_string(),
    })
}

pub(crate) fn apply(input: &Profile, profile: &mut Profile) -> Result<(), CompileError> {
    let explicit = explicit_settings(input)?;
    let defaults = merge_defaults(profile)?;
    if [
        explicit.dns_listen_port,
        explicit.tproxy_port,
        explicit.clash_api_port,
        defaults.dns_listen_port,
        defaults.tproxy_port,
        defaults.clash_api_port,
    ]
    .contains(&Some(0))
    {
        return Err(CompileError::InvalidEditor {
            field: "dns_config",
            detail: "OpenWrt listener ports must be between 1 and 65535".into(),
        });
    }
    profile.transparent_proxy.mode = "tproxy".into();
    profile.transparent_proxy.tproxy.dns_listen_port = explicit.dns_listen_port.unwrap_or(
        // The desktop defaults mean nothing was chosen, and routers use their own ports.
        if matches!(
            input.transparent_proxy.tproxy.dns_listen_port,
            0 | crate::DEFAULT_CORE_DNS_PORT
        ) {
            defaults.dns_listen_port.unwrap_or(1053)
        } else {
            input.transparent_proxy.tproxy.dns_listen_port
        },
    );
    profile.transparent_proxy.tproxy.listen_port = explicit.tproxy_port.unwrap_or(
        if matches!(
            input.transparent_proxy.tproxy.listen_port,
            0 | crate::DEFAULT_TPROXY_PORT
        ) {
            defaults.tproxy_port.unwrap_or(7893)
        } else {
            input.transparent_proxy.tproxy.listen_port
        },
    );
    if let Some(secret) = explicit.clash_api_secret {
        profile.management_api.secret = secret;
    } else if profile.management_api.secret.is_empty()
        && let Some(secret) = defaults.clash_api_secret
    {
        profile.management_api.secret = secret;
    }
    if let Some(port) = explicit.clash_api_port {
        profile.management_api.external_controller = format!("0.0.0.0:{port}");
    } else if profile.management_api.external_controller.is_empty() {
        profile.management_api.external_controller =
            format!("0.0.0.0:{}", defaults.clash_api_port.unwrap_or(9999));
    }
    if let Some(path) = explicit.clash_api_ui_path {
        profile.management_api.external_ui = path;
    } else if profile.management_api.external_ui.is_empty() {
        profile.management_api.external_ui = defaults
            .clash_api_ui_path
            .unwrap_or_else(|| "/etc/sb/ui".into());
    }
    Ok(())
}
