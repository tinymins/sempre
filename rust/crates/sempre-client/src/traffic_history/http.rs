use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::Utc;
use serde::Deserialize;

use super::{TrafficDimension, TrafficError, TrafficHistory};
use crate::{api, api::AppState, traffic_rotation::TrafficSettings};

pub(crate) fn router() -> Router<Arc<AppState>> {
    Router::new().route(
        "/api/v1/runtime/traffic/history",
        get(history).patch(update_settings).delete(clear),
    )
}

#[derive(Deserialize)]
struct HistoryQuery {
    #[serde(default)]
    since: i64,
    until: Option<i64>,
    #[serde(default = "default_dimension")]
    dimension: TrafficDimension,
}

const fn default_dimension() -> TrafficDimension {
    TrafficDimension::Host
}

async fn history(
    State(state): State<Arc<AppState>>,
    Query(query): Query<HistoryQuery>,
) -> Response {
    let apply_window = query.since == 0 && query.until.is_none();
    let history = state
        .traffic
        .history_merged(query.since, query.until, query.dimension, apply_window)
        .await;
    result(history)
}

async fn update_settings(
    State(state): State<Arc<AppState>>,
    Json(settings): Json<TrafficSettings>,
) -> Response {
    match state
        .traffic
        .blocking(move |store| store.update_settings(settings, Utc::now().timestamp_millis()))
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(TrafficError::Rotation(error)) => api::api_error(
            StatusCode::BAD_REQUEST,
            "INVALID_TRAFFIC_SETTINGS",
            error.to_string(),
        ),
        Err(TrafficError::MountGuard(error)) => api::api_error(
            StatusCode::CONFLICT,
            "STORAGE_UNAVAILABLE",
            error.to_string(),
        ),
        Err(error) => internal_error(&error),
    }
}

async fn clear(State(state): State<Arc<AppState>>) -> Response {
    match state.traffic.clear_all().await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(TrafficError::MountGuard(error)) => api::api_error(
            StatusCode::CONFLICT,
            "STORAGE_UNAVAILABLE",
            error.to_string(),
        ),
        Err(error) => internal_error(&error),
    }
}

fn result(value: Result<TrafficHistory, TrafficError>) -> Response {
    value.map_or_else(
        |error| internal_error(&error),
        |history| Json(history).into_response(),
    )
}

fn internal_error(error: &TrafficError) -> Response {
    let status = match error {
        TrafficError::Initializing | TrafficError::InitializationFailed(_) => {
            StatusCode::SERVICE_UNAVAILABLE
        }
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    api::api_error(status, "TRAFFIC_HISTORY_ERROR", error.to_string())
}
