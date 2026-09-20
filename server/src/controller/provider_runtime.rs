use std::sync::Arc;

use axum::{
    extract::{Query, State},
    routing::get,
};
use chrono::Utc;
use cyder_database::query_v2::ProviderRuntimeV2;
use serde::{Deserialize, Serialize};

use crate::{
    controller::ManagerApiError,
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        metrics::types::ProviderRuntimeWindow,
    },
    utils::HttpResult,
};

#[derive(Debug, Default, Deserialize)]
struct ProviderRuntimeParams {
    window: Option<ProviderRuntimeWindow>,
}

#[derive(Debug, Serialize)]
struct ProviderRuntimeSnapshotResponse {
    items: Vec<ProviderRuntimeV2>,
    window: ProviderRuntimeWindow,
    generated_at: i64,
}

async fn provider_runtime_snapshot(
    State(app_state): State<Arc<AppState>>,
    Query(params): Query<ProviderRuntimeParams>,
) -> Result<HttpResult<ProviderRuntimeSnapshotResponse>, ManagerApiError> {
    let generated_at = Utc::now().timestamp_millis();
    let window = params.window.unwrap_or_default();
    let from_ms = generated_at.saturating_sub(
        i64::try_from(window.duration_seconds())
            .unwrap_or(i64::MAX)
            .saturating_mul(1_000),
    );
    let items = app_state
        .metrics()
        .provider_runtime(from_ms, generated_at)
        .await?;
    Ok(HttpResult::new(ProviderRuntimeSnapshotResponse {
        items,
        window,
        generated_at,
    }))
}

pub(super) fn create_provider_runtime_router() -> StateRouter {
    create_state_router().nest(
        "/provider/runtime",
        create_state_router().route("/snapshot", get(provider_runtime_snapshot)),
    )
}
