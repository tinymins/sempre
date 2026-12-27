//! System `AdGuard Home` HTTP endpoints on `OpenWrt`: setup, lifecycle, password reset, and YAML editing.
use std::{fs, path::Path, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use sempre_manager::parse_dnsmasq_uci;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::time::sleep;

use super::{
    DHCP_CONFIG,
    adguard_runtime::{
        INIT_SCRIPT, command_stdout, enable_uci_and_start, find_binary, is_adguard_running,
        process_running, read_uci, run_cmd, run_init, validate_yaml_with_binary,
        wait_for_adguard_dns, wait_for_process, write_adguard_yaml,
    },
    adguard_yaml::{
        DEFAULT_DNS_PORT, DEFAULT_WEB_PORT, SetupParams, build_or_update_yaml,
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
}

#[derive(Clone, Debug, Default, Serialize)]
#[allow(clippy::struct_excessive_bools)] // Independent system service & auth state flags.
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
    pub web_password_protected: bool,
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
    let web_password_protected = state.web.read().is_ok_and(|cfg| cfg.password_protected());
    if !state.manager.store().layout().openwrt {
        return AdGuardSystemStatus {
            web_password_protected,
            ..AdGuardSystemStatus::default()
        };
    }
    let uci = read_uci();
    let binary = find_binary();
    let init_script = Path::new(INIT_SCRIPT).is_file();
    let version = match binary.as_deref() {
        Some(bin) => command_stdout(bin, &["--version"]).await.map(|out| {
            out.lines()
                .next()
                .unwrap_or("")
                .trim_start_matches("AdGuard Home, version ")
                .trim()
                .to_owned()
        }),
        None => None,
    };
    let yaml_text = fs::read_to_string(&uci.config_file).ok();
    let (usernames, web_port) = yaml_text
        .as_deref()
        .map_or_else(|| (Vec::new(), None), extract_usernames_and_web_port);
    let dns_port = yaml_text
        .as_deref()
        .and_then(|text| serde_yaml::from_str::<serde_json::Value>(text).ok())
        .and_then(|doc| doc["dns"]["port"].as_u64())
        .and_then(|port| u16::try_from(port).ok())
        .filter(|port| *port != 0);
    let initialized = yaml_text.is_some() && (!usernames.is_empty() || dns_port.is_some());
    let running = is_adguard_running(state, dns_port, web_port).await;
    AdGuardSystemStatus {
        installed: binary.is_some() && init_script,
        binary_path: binary,
        version,
        init_script,
        uci_enabled: uci.enabled,
        running,
        initialized,
        config_path: uci.config_file,
        web_port: web_port.or(Some(DEFAULT_WEB_PORT)),
        dns_port,
        usernames,
        web_password_protected,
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
    let password_trimmed = input.admin_password.trim();
    let password_hash = if password_trimmed.is_empty() {
        None
    } else {
        match hash_bcrypt_password(password_trimmed) {
            Ok(hash) => Some(hash),
            Err(msg) => return api_error(StatusCode::BAD_REQUEST, "ADGUARD_INVALID_PASSWORD", msg),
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

    if let Err(msg) = validate_yaml_with_binary(&rendered).await {
        return api_error(StatusCode::BAD_REQUEST, "ADGUARD_CONFIG_CHECK_FAILED", msg);
    }

    let _ = run_init("stop").await;
    if let Err(msg) = write_adguard_yaml(&uci, &rendered).await {
        return api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "ADGUARD_WRITE_FAILED",
            msg,
        );
    }
    if let Err(msg) = enable_uci_and_start(&uci, &rendered).await {
        return api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "ADGUARD_START_FAILED",
            msg,
        );
    }
    if !wait_for_adguard_dns(input.dns_port).await {
        return api_error(
            StatusCode::BAD_GATEWAY,
            "ADGUARD_DNS_PROBE_FAILED",
            format!(
                "AdGuard Home started, but UDP DNS on port {} did not respond in time; gateway capture was kept on sing-box",
                input.dns_port
            ),
        );
    }

    if let Ok(mut capture_settings) = state.manager.capture_settings() {
        capture_settings.front_dns_port = Some(input.dns_port);
        capture_settings.intercept_all_dns = true;
        if let Err(error) = state
            .manager
            .update_capture_settings(capture_settings)
            .await
        {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CAPTURE_SWITCH_FAILED",
                error.to_string(),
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
        .and_then(|text| serde_yaml::from_str::<serde_json::Value>(&text).ok())
        .and_then(|doc| doc["dns"]["port"].as_u64())
        .and_then(|p| u16::try_from(p).ok());

    match input.action.as_str() {
        "start" | "restart" => {
            let _ = run_cmd("uci", &["set", "adguardhome.config.enabled=1"]).await;
            let _ = run_cmd("uci", &["commit", "adguardhome"]).await;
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
            let _ = run_cmd("uci", &["set", "adguardhome.config.enabled=0"]).await;
            let _ = run_cmd("uci", &["commit", "adguardhome"]).await;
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
    if let Err(msg) = validate_yaml_with_binary(&updated).await {
        return api_error(StatusCode::BAD_REQUEST, "ADGUARD_CONFIG_CHECK_FAILED", msg);
    }
    let was_running = process_running().await;
    if was_running {
        let _ = run_init("stop").await;
    }
    if let Err(msg) = write_adguard_yaml(&uci, &updated).await {
        if was_running {
            let _ = run_init("start").await;
        }
        return api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "ADGUARD_WRITE_FAILED",
            msg,
        );
    }
    if was_running && let Err(msg) = run_init("start").await {
        return api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "ADGUARD_RESTART_FAILED",
            msg,
        );
    }
    sleep(Duration::from_millis(500)).await;
    Json(system_status(&state).await).into_response()
}

async fn get_yaml(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if let Some(resp) = check_yaml_permission(&state, &headers) {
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
    headers: HeaderMap,
    Json(input): Json<YamlUpdateRequest>,
) -> Response {
    if let Some(resp) = check_yaml_permission(&state, &headers) {
        return resp;
    }
    if input.content.trim().is_empty() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "ADGUARD_EMPTY_YAML",
            "AdGuard Home YAML content cannot be empty",
        );
    }
    if let Err(msg) = validate_yaml_with_binary(&input.content).await {
        return api_error(StatusCode::BAD_REQUEST, "ADGUARD_CONFIG_CHECK_FAILED", msg);
    }
    let uci = read_uci();
    let previous = fs::read_to_string(&uci.config_file).ok();
    let was_running = process_running().await;
    if was_running {
        let _ = run_init("stop").await;
    }
    if let Err(msg) = write_adguard_yaml(&uci, &input.content).await {
        if was_running {
            let _ = run_init("start").await;
        }
        return api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "ADGUARD_WRITE_FAILED",
            msg,
        );
    }
    if was_running {
        let started = run_init("start").await.is_ok() && wait_for_process().await;
        if !started {
            let _ = run_init("stop").await;
            if let Some(prev) = previous.as_deref() {
                let _ = write_adguard_yaml(&uci, prev).await;
                let _ = run_init("start").await;
            }
            return api_error(
                StatusCode::BAD_GATEWAY,
                "ADGUARD_YAML_ROLLED_BACK",
                "AdGuard Home failed to start with the new YAML; rolled back to the previous configuration",
            );
        }
    }
    Json(system_status(&state).await).into_response()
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

fn check_yaml_permission(state: &AppState, headers: &HeaderMap) -> Option<Response> {
    if let Some(resp) = check_openwrt_adguard(state) {
        return Some(resp);
    }
    let protected = state.web.read().is_ok_and(|cfg| cfg.password_protected());
    if !protected && !state.has_daemon_token(headers) {
        return Some(api_error(
            StatusCode::FORBIDDEN,
            "ADGUARD_YAML_REQUIRES_WEB_PASSWORD",
            "Set a Sempre Web console password before viewing or editing raw AdGuard Home YAML",
        ));
    }
    None
}
