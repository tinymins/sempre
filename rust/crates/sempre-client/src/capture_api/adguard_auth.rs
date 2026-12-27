//! Local `0600` credential store and HTTP client for `AdGuard Home` `/control/querylog`.
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::adguard::system_status;
use crate::api::{AppState, api_error};

const AUTH_FILENAME: &str = "adguard-auth.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct SavedAdGuardAuth {
    pub username: String,
    pub password: String,
}

#[derive(Deserialize)]
struct BindAuthInput {
    username: String,
    password: String,
}

#[derive(Clone, Debug)]
pub(crate) enum AdGuardQueryLogResult {
    Entries(Vec<Value>),
    Unconfigured,
    Unauthorized,
    Unavailable(String),
}

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new().route("/api/v1/adguard/auth", post(bind_auth).delete(clear_auth))
}

fn auth_path(state: &AppState) -> PathBuf {
    state.manager.store().layout().home.join(AUTH_FILENAME)
}

pub(crate) fn load_credentials(state: &AppState) -> Option<SavedAdGuardAuth> {
    let data = fs::read(auth_path(state)).ok()?;
    let creds: SavedAdGuardAuth = serde_json::from_slice(&data).ok()?;
    (!creds.username.trim().is_empty() && !creds.password.is_empty()).then_some(creds)
}

pub(crate) fn save_credentials(state: &AppState, username: &str, password: &str) {
    let username = username.trim();
    if username.is_empty() || password.is_empty() {
        return;
    }
    let path = auth_path(state);
    let Ok(payload) = serde_json::to_vec(&SavedAdGuardAuth {
        username: username.to_owned(),
        password: password.to_owned(),
    }) else {
        return;
    };
    write_private_file(&path, &payload);
}

pub(crate) fn remove_credentials(state: &AppState) {
    let _ = fs::remove_file(auth_path(state));
}

fn write_private_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::write(path, bytes).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }
}

async fn bind_auth(
    State(state): State<Arc<AppState>>,
    Json(input): Json<BindAuthInput>,
) -> Response {
    let status = system_status(&state).await;
    let Some(web_port) = status.web_port else {
        return api_error(
            StatusCode::BAD_REQUEST,
            "ADGUARD_WEB_PORT_UNKNOWN",
            "AdGuard Home web port is not configured",
        );
    };
    let username = input.username.trim();
    if username.is_empty() || input.password.is_empty() {
        return api_error(
            StatusCode::BAD_REQUEST,
            "ADGUARD_INVALID_CREDENTIALS",
            "username and password are required",
        );
    }
    match verify_control_status(web_port, Some((username, &input.password))).await {
        Ok(()) => {
            save_credentials(&state, username, &input.password);
            Json(json!({ "api_connected": true })).into_response()
        }
        Err(code @ (StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)) => api_error(
            code,
            "ADGUARD_AUTH_REJECTED",
            "AdGuard Home rejected the provided username or password",
        ),
        Err(_) => api_error(
            StatusCode::BAD_GATEWAY,
            "ADGUARD_CONTROL_UNREACHABLE",
            format!("could not reach AdGuard Home HTTP API on 127.0.0.1:{web_port}"),
        ),
    }
}

async fn clear_auth(State(state): State<Arc<AppState>>) -> Response {
    remove_credentials(&state);
    Json(json!({ "api_connected": false })).into_response()
}

async fn verify_control_status(
    web_port: u16,
    creds: Option<(&str, &str)>,
) -> Result<(), StatusCode> {
    let client = sempre_http::client_builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut req = client.get(format!("http://127.0.0.1:{web_port}/control/status"));
    if let Some((user, pass)) = creds {
        req = req.basic_auth(user, Some(pass));
    }
    let resp = req.send().await.map_err(|_| StatusCode::BAD_GATEWAY)?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(resp.status())
    }
}

pub(crate) async fn fetch_querylog(
    state: &AppState,
    web_port: u16,
    requires_auth: bool,
    search: Option<&str>,
    limit: usize,
) -> AdGuardQueryLogResult {
    let creds = load_credentials(state);
    if requires_auth && creds.is_none() {
        return AdGuardQueryLogResult::Unconfigured;
    }
    let Ok(client) = sempre_http::client_builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
    else {
        return AdGuardQueryLogResult::Unavailable("failed to build HTTP client".into());
    };
    let mut url = match url::Url::parse(&format!("http://127.0.0.1:{web_port}/control/querylog")) {
        Ok(url) => url,
        Err(err) => return AdGuardQueryLogResult::Unavailable(err.to_string()),
    };
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("limit", &limit.to_string());
        if let Some(term) = search.map(str::trim).filter(|s| !s.is_empty()) {
            pairs.append_pair("search", term);
        }
    }
    let mut req = client.get(url);
    if let Some(saved) = creds.as_ref() {
        req = req.basic_auth(&saved.username, Some(&saved.password));
    }
    let resp = match req.send().await {
        Ok(resp) => resp,
        Err(err) => return AdGuardQueryLogResult::Unavailable(err.to_string()),
    };
    if matches!(
        resp.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
        return AdGuardQueryLogResult::Unauthorized;
    }
    if !resp.status().is_success() {
        return AdGuardQueryLogResult::Unavailable(format!("HTTP {}", resp.status().as_u16()));
    }
    match resp.json::<Value>().await {
        Ok(body) => AdGuardQueryLogResult::Entries(
            body.get("data")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        ),
        Err(err) => AdGuardQueryLogResult::Unavailable(err.to_string()),
    }
}
