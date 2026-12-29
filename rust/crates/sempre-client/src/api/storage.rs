use std::sync::Arc;

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use sempre_manager::{CoreStorageStatus, ManagerError};
use sempre_state::{MountGuardError, StorageConfig, StorageConfigError, StorageInspection};
use serde::{Deserialize, Serialize};

use super::{AppState, api_error};
use crate::traffic_history::{TrafficError, TrafficPersistenceView};

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/api/v1/storage", get(get_storage).put(put_storage))
        .route("/api/v1/storage/flush", post(flush_storage))
}

#[derive(Deserialize)]
struct UpdateStorageRequest {
    #[serde(flatten)]
    config: StorageConfig,
    #[serde(default)]
    rebind: bool,
}

#[derive(Serialize)]
struct StorageApiResponse {
    openwrt: bool,
    active_core: String,
    config: StorageConfig,
    inspection: StorageInspection,
    core_degraded: bool,
    core_degraded_reason: Option<String>,
    effective_core_workdir: String,
    core_cache_enabled: Option<bool>,
    effective_core_cache_path: Option<String>,
    core_cache_bytes: u64,
    remote_cache_path_override: Option<String>,
    traffic_persistence: Option<TrafficPersistenceView>,
    flushed: Option<bool>,
}

fn build_response(
    state: &AppState,
    core: CoreStorageStatus,
    flushed: Option<bool>,
) -> StorageApiResponse {
    StorageApiResponse {
        openwrt: state.manager.store().layout().openwrt,
        active_core: core.active_core,
        config: core.config,
        inspection: core.inspection,
        core_degraded: core.core_degraded,
        core_degraded_reason: core.core_degraded_reason,
        effective_core_workdir: core.effective_core_workdir.display().to_string(),
        core_cache_enabled: core.core_cache_enabled,
        effective_core_cache_path: core
            .effective_core_cache_path
            .map(|path| path.display().to_string()),
        core_cache_bytes: core.core_cache_bytes,
        remote_cache_path_override: core.remote_cache_path_override,
        traffic_persistence: state.traffic.persistence_info(),
        flushed,
    }
}

async fn get_storage(State(state): State<Arc<AppState>>) -> Response {
    match state.manager.storage_status() {
        Ok(status) => Json(build_response(&state, status, None)).into_response(),
        Err(error) => map_manager_error(error),
    }
}

async fn put_storage(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<UpdateStorageRequest>,
) -> Response {
    let _update_guard = state.traffic.lock_storage_update().await;
    let prepared = match state
        .manager
        .prepare_storage_config(payload.config, payload.rebind)
    {
        Ok(prepared) => prepared,
        Err(error) => return map_manager_error(error),
    };
    let staged = match state
        .traffic
        .prepare_storage_switch_locked(prepared.config.clone())
        .await
    {
        Ok(staged) => staged,
        Err(TrafficError::MountGuard(error)) => return map_mount_error(&error),
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "STORAGE_ERROR",
                error.to_string(),
            );
        }
    };
    let status = match state.manager.commit_storage_config(&prepared) {
        Ok(status) => status,
        Err(error) => return map_manager_error(error),
    };
    state
        .traffic
        .commit_storage_switch_locked(prepared.config, staged)
        .await;
    Json(build_response(&state, status, None)).into_response()
}

async fn flush_storage(State(state): State<Arc<AppState>>) -> Response {
    let flushed = match state.traffic.flush_managed_to_disk().await {
        Ok(wrote) => wrote,
        Err(TrafficError::MountGuard(error)) => return map_mount_error(&error),
        Err(error) => {
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "STORAGE_FLUSH_FAILED",
                error.to_string(),
            );
        }
    };

    match state.manager.storage_status() {
        Ok(status) => Json(build_response(&state, status, Some(flushed))).into_response(),
        Err(error) => map_manager_error(error),
    }
}

fn map_manager_error(error: ManagerError) -> Response {
    match error {
        ManagerError::StorageConfig(StorageConfigError::Invalid(msg)) => {
            api_error(StatusCode::BAD_REQUEST, "INVALID_STORAGE_CONFIG", msg)
        }
        ManagerError::StorageConfig(other) => api_error(
            StatusCode::BAD_REQUEST,
            "INVALID_STORAGE_CONFIG",
            other.to_string(),
        ),
        ManagerError::MountGuard(ref guard) => map_mount_error(guard),
        other => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "STORAGE_ERROR",
            other.to_string(),
        ),
    }
}

fn map_mount_error(error: &MountGuardError) -> Response {
    match error {
        MountGuardError::Unmounted(_) => {
            api_error(StatusCode::CONFLICT, "STORAGE_UNMOUNTED", error.to_string())
        }
        MountGuardError::StoreIdMismatch { .. } => api_error(
            StatusCode::CONFLICT,
            "STORAGE_ID_MISMATCH",
            error.to_string(),
        ),
        MountGuardError::DirectoryMissing(_) => api_error(
            StatusCode::CONFLICT,
            "STORAGE_DIRECTORY_MISSING",
            error.to_string(),
        ),
        MountGuardError::ProtectedDirectory(_) => api_error(
            StatusCode::BAD_REQUEST,
            "STORAGE_PROTECTED_DIRECTORY",
            error.to_string(),
        ),
        MountGuardError::DirectoryNotEmpty(_) => api_error(
            StatusCode::CONFLICT,
            "STORAGE_DIRECTORY_NOT_EMPTY",
            error.to_string(),
        ),
        MountGuardError::Io { .. } => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "STORAGE_IO_ERROR",
            error.to_string(),
        ),
    }
}
