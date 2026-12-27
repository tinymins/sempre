//! System `AdGuard Home` HTTP endpoints on `OpenWrt`: setup, lifecycle, password reset, and YAML editing.
use std::{fs, path::Path, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use sempre_manager::parse_dnsmasq_uci;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::time::sleep;

use super::{
    DHCP_CONFIG,
    adguard_auth::{load_credentials, save_credentials},
    adguard_runtime::{
        INIT_SCRIPT, apply_yaml_transaction, cached_binary_version, find_binary,
        is_adguard_running, is_autostart_enabled, read_uci, rollback_snapshot, run_init,
        set_uci_enabled_if_present,
    },
    adguard_yaml::{
        DEFAULT_DNS_PORT, DEFAULT_WEB_PORT, SetupParams, build_or_update_yaml, extract_dns_port,
        extract_usernames_and_web_port, hash_bcrypt_password, reset_password_in_yaml,
    },
    resolve_core_dns_port,
};
use crate::api::{AppState, api_error};

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/adguard", get(get_adguard))
        .route("/api/v1/adguard/setup", post(setup_adguard))
        .route("/api/v1/adguard/service", post(control_service))
        .route("/api/v1/adguard/password", post(reset_password))
        .route("/api/v1/adguard/yaml", get(get_yaml).put(put_yaml))
        .merge(super::adguard_auth::router())
}

#[derive(Clone, Debug, Default, Serialize)]
#[allow(clippy::struct_excessive_bools)] // Independent system service state flags.
pub(super) struct AdGuardSystemStatus {
    pub installed: bool,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    pub init_script: bool,
    pub uci_enabled: bool,
    pub running: bool,
    pub initialized: bool,
    pub config_path: String,
    pub web_port: Option<u16>,
    pub dns_port: Option<u16>,
    pub usernames: Vec<String>,
    pub api_connected: bool,
}

#[derive(Deserialize)]
#[serde(default)]
struct SetupRequest {
    dns_port: u16,
    web_port: u16,
    keep_upstream_file: bool,
    admin_username: String,
    admin_password: String,
}

impl Default for SetupRequest {
    fn default() -> Self {
        Self {
            dns_port: DEFAULT_DNS_PORT,
            web_port: DEFAULT_WEB_PORT,
            keep_upstream_file: false,
            admin_username: "admin".into(),
            admin_password: String::new(),
        }
    }
}

#[derive(Deserialize)]
struct ServiceRequest {
    action: String,
}

#[derive(Deserialize)]
struct PasswordResetRequest {
    username: String,
    password: String,
}

#[derive(Deserialize)]
struct YamlUpdateRequest {
    content: String,
}

async fn get_adguard(State(state): State<Arc<AppState>>) -> Response {
    Json(system_status(&state).await).into_response()
}

pub(super) async fn system_status(state: &AppState) -> AdGuardSystemStatus {
    if !state.manager.store().layout().openwrt {
        return AdGuardSystemStatus::default();
    }
    let uci = read_uci();
    let binary = find_binary();
    let init_script = Path::new(INIT_SCRIPT).is_file();
    let version = match binary.as_deref() {
        Some(bin) => cached_binary_version(bin).await,
        None => None,
    };
    let yaml_text = fs::read_to_string(&uci.config_file).ok();
    let (usernames, web_port) = yaml_text
        .as_deref()
        .map_or_else(|| (Vec::new(), None), extract_usernames_and_web_port);
    let dns_port = yaml_text.as_deref().and_then(extract_dns_port);
    let initialized = yaml_text.is_some() && (!usernames.is_empty() || dns_port.is_some());
    let running = is_adguard_running(state, dns_port, web_port).await;
    let autostart = is_autostart_enabled(&uci).await;
    let api_connected = initialized && (usernames.is_empty() || load_credentials(state).is_some());
    AdGuardSystemStatus {
        installed: binary.is_some() && init_script,
        binary_path: binary,
        version,
        init_script,
        uci_enabled: autostart,
        running,
        initialized,
        config_path: uci.config_file,
        web_port: web_port.or(Some(DEFAULT_WEB_PORT)),
        dns_port,
        usernames,
        api_connected,
    }
}

async fn setup_adguard(
    State(state): State<Arc<AppState>>,
    Json(input): Json<SetupRequest>,
) -> Response {
    if let Some(resp) = check_openwrt_adguard(&state) {
        return resp;
    }
    if input.dns_port == 0 || input.dns_port == 53 || input.web_port == 0 {
        return api_error(
            StatusCode::BAD_REQUEST,
            "ADGUARD_INVALID_PORT",
            "AdGuard Home front DNS port must be a non-53 port (for example 5553)",
        );
    }
    let uci = read_uci();
    let existing = fs::read_to_string(&uci.config_file).ok();
    let already_has_users = existing
        .as_deref()
        .is_some_and(|yaml| !extract_usernames_and_web_port(yaml).0.is_empty());
    let password_hash = if already_has_users {
        None
    } else {
        let password_trimmed = input.admin_password.trim();
        if password_trimmed.is_empty() {
            None
        } else {
            match hash_bcrypt_password(password_trimmed) {
                Ok(hash) => Some(hash),
                Err(msg) => {
                    return api_error(StatusCode::BAD_REQUEST, "ADGUARD_INVALID_PASSWORD", msg);
                }
            }
        }
    };
    let username = input.admin_username.trim();
    let status_val = state.manager.capture_status();
    let core_dns_port = resolve_core_dns_port(&state, &status_val);
    let dhcp_text = fs::read_to_string(DHCP_CONFIG).unwrap_or_default();
    let dnsmasq_port = parse_dnsmasq_uci(&dhcp_text).port;

    let rendered = match build_or_update_yaml(
        existing.as_deref(),
        &SetupParams {
            dns_port: input.dns_port,
            web_port: input.web_port,
            core_dns_port,
            dnsmasq_port,
            keep_upstream_file: input.keep_upstream_file,
            admin_username: (!username.is_empty() && password_hash.is_some()).then_some(username),
            admin_password_hash: password_hash.as_deref(),
        },
    ) {
        Ok(yaml) => yaml,
        Err(msg) => return api_error(StatusCode::BAD_REQUEST, "ADGUARD_SETUP_INVALID", msg),
    };

    let snapshot = match apply_yaml_transaction(&uci, &rendered, true, Some(input.dns_port)).await {
        Ok(snap) => snap,
        Err((code, msg)) => return transaction_error(code, msg),
    };
    if !already_has_users && !username.is_empty() && !input.admin_password.trim().is_empty() {
        save_credentials(&state, username, input.admin_password.trim());
    }

    match state.manager.capture_settings() {
        Ok(mut capture_settings) => {
            capture_settings.front_dns_port = Some(input.dns_port);
            capture_settings.intercept_all_dns = true;
            if let Err(error) = state
                .manager
                .update_capture_settings(capture_settings)
                .await
            {
                let rb = rollback_snapshot(&snapshot).await;
                return api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "CAPTURE_SWITCH_FAILED",
                    format!("{error}.{rb}"),
                );
            }
        }
        Err(error) => {
            let rb = rollback_snapshot(&snapshot).await;
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CAPTURE_SWITCH_FAILED",
                format!("{error}.{rb}"),
            );
        }
    }
    super::get_capture(State(state)).await
}

async fn control_service(
    State(state): State<Arc<AppState>>,
    Json(input): Json<ServiceRequest>,
) -> Response {
    if let Some(resp) = check_openwrt_adguard(&state) {
        return resp;
    }
    let uci = read_uci();
    let adg_port = fs::read_to_string(&uci.config_file)
        .ok()
        .as_deref()
        .and_then(extract_dns_port);

    match input.action.as_str() {
        "start" | "restart" => {
            set_uci_enabled_if_present(true).await;
            let _ = run_init("enable").await;
            if let Err(msg) = run_init(&input.action).await {
                return api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "ADGUARD_SERVICE_FAILED",
                    msg,
                );
            }
        }
        "stop" => {
            if let Err(msg) = run_init("stop").await {
                return api_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "ADGUARD_SERVICE_FAILED",
                    msg,
                );
            }
        }
        "disable" => {
            if let Ok(mut settings) = state.manager.capture_settings()
                && settings.front_dns_port.is_some()
                && (adg_port.is_none() || settings.front_dns_port == adg_port)
            {
                settings.front_dns_port = None;
                let _ = state.manager.update_capture_settings(settings).await;
            }
            let _ = run_init("stop").await;
            let _ = run_init("disable").await;
            set_uci_enabled_if_present(false).await;
        }
        other => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "ADGUARD_UNKNOWN_ACTION",
                format!("unsupported service action {other:?}"),
            );
        }
    }
    sleep(Duration::from_millis(600)).await;
    super::get_capture(State(state)).await
}

async fn reset_password(
    State(state): State<Arc<AppState>>,
    Json(input): Json<PasswordResetRequest>,
) -> Response {
    if let Some(resp) = check_openwrt_adguard(&state) {
        return resp;
    }
    let uci = read_uci();
    let Ok(existing) = fs::read_to_string(&uci.config_file) else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "ADGUARD_NOT_INITIALIZED",
            "AdGuard Home configuration file does not exist yet; use One-Click Setup first",
        );
    };
    let hash = match hash_bcrypt_password(input.password.trim()) {
        Ok(hash) => hash,
        Err(msg) => return api_error(StatusCode::BAD_REQUEST, "ADGUARD_INVALID_PASSWORD", msg),
    };
    let updated = match reset_password_in_yaml(&existing, &input.username, &hash) {
        Ok(yaml) => yaml,
        Err(msg) => return api_error(StatusCode::BAD_REQUEST, "ADGUARD_YAML_ERROR", msg),
    };
    if let Err((code, msg)) = apply_yaml_transaction(&uci, &updated, false, None).await {
        return transaction_error(code, msg);
    }
    save_credentials(&state, input.username.trim(), input.password.trim());
    sleep(Duration::from_millis(400)).await;
    Json(system_status(&state).await).into_response()
}

async fn get_yaml(State(state): State<Arc<AppState>>) -> Response {
    if let Some(resp) = check_openwrt_adguard(&state) {
        return resp;
    }
    let uci = read_uci();
    let content = fs::read_to_string(&uci.config_file).unwrap_or_default();
    Json(json!({
        "config_path": uci.config_file,
        "exists": Path::new(&uci.config_file).is_file(),
        "content": content,
    }))
    .into_response()
}

async fn put_yaml(
    State(state): State<Arc<AppState>>,
    Json(input): Json<YamlUpdateRequest>,
) -> Response {
    if let Some(resp) = check_openwrt_adguard(&state) {
        return resp;
    }
    if input.content.trim().is_empty() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "ADGUARD_EMPTY_YAML",
            "AdGuard Home YAML content cannot be empty",
        );
    }
    let uci = read_uci();
    let old_dns_port = fs::read_to_string(&uci.config_file)
        .ok()
        .as_deref()
        .and_then(extract_dns_port);
    let new_dns_port = extract_dns_port(&input.content);
    let probe_port = new_dns_port.filter(|port| *port != 53);

    let snapshot = match apply_yaml_transaction(&uci, &input.content, false, probe_port).await {
        Ok(snap) => snap,
        Err((code, msg)) => return transaction_error(code, msg),
    };

    if let Some(new_port) = probe_port
        && let Ok(mut cap) = state.manager.capture_settings()
        && cap.front_dns_port.is_some()
        && cap.front_dns_port == old_dns_port
        && cap.front_dns_port != Some(new_port)
    {
        cap.front_dns_port = Some(new_port);
        if let Err(error) = state.manager.update_capture_settings(cap).await {
            let rb = rollback_snapshot(&snapshot).await;
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CAPTURE_SWITCH_FAILED",
                format!("{error}.{rb}"),
            );
        }
    }
    super::get_capture(State(state)).await
}

fn transaction_error(code: &'static str, msg: String) -> Response {
    let status = match code {
        "ADGUARD_UNSAFE_CONFIG_PATH" | "ADGUARD_CONFIG_CHECK_FAILED" => StatusCode::BAD_REQUEST,
        "ADGUARD_YAML_ROLLED_BACK" | "ADGUARD_DNS_PROBE_FAILED" => StatusCode::BAD_GATEWAY,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    api_error(status, code, msg)
}

fn check_openwrt_adguard(state: &AppState) -> Option<Response> {
    if !state.manager.store().layout().openwrt {
        return Some(api_error(
            StatusCode::BAD_REQUEST,
            "OPENWRT_ONLY",
            "System AdGuard Home management is only available on OpenWrt",
        ));
    }
    if find_binary().is_none() || !Path::new(INIT_SCRIPT).is_file() {
        return Some(api_error(
            StatusCode::NOT_FOUND,
            "ADGUARD_NOT_INSTALLED",
            "AdGuard Home package is not installed on this router",
        ));
    }
    None
}
