use std::sync::Arc;

use axum::{
    Json,
    extract::{Extension, State, rejection::JsonRejection},
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;

use crate::{
    controller::error::ManagerApiError,
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        cost_analysis::{
            CostAnalysisReconciliationResult, CostAnalysisStatus, UsdBackfillRunV2,
            UsdBackfillStartError,
        },
    },
    utils::HttpResult,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReconciliationRequest {
    start_time: i64,
    end_time: i64,
    limit: Option<usize>,
}

async fn status(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<CostAnalysisStatus>, ManagerApiError> {
    app_state
        .cost_analysis()
        .status()
        .await
        .map(HttpResult::new)
        .map_err(|error| match error {
            crate::service::cost_analysis::CostAnalysisError::AuditUnavailable => {
                ManagerApiError::StoreError(None)
            }
            crate::service::cost_analysis::CostAnalysisError::CommandTask => {
                ManagerApiError::InternalServerError(None)
            }
            _ => ManagerApiError::DatabaseFatal(None),
        })
}

async fn reconcile(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<crate::service::operation_audit::VerifiedOperationActor>,
    payload: Result<Json<ReconciliationRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisReconciliationResult>, ManagerApiError> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid JSON body: {error}")))
    })?;
    app_state
        .cost_analysis()
        .reconcile_range_audited(
            &actor,
            payload.start_time,
            payload.end_time,
            payload.limit.unwrap_or(500),
        )
        .await
        .map(HttpResult::new)
        .map_err(|error| match error {
            crate::service::cost_analysis::CostAnalysisError::InvalidRequest(message) => {
                ManagerApiError::ParamInvalid(Some(message))
            }
            crate::service::cost_analysis::CostAnalysisError::AuditUnavailable => {
                ManagerApiError::StoreError(None)
            }
            crate::service::cost_analysis::CostAnalysisError::CommandTask => {
                ManagerApiError::InternalServerError(None)
            }
            _ => ManagerApiError::DatabaseFatal(None),
        })
}

async fn usd_backfill_start(
    State(app_state): State<Arc<AppState>>,
    Extension(actor): Extension<crate::service::operation_audit::VerifiedOperationActor>,
) -> Result<HttpResult<UsdBackfillRunV2>, ManagerApiError> {
    app_state
        .start_usd_backfill(&actor)
        .await
        .map(HttpResult::new)
        .map_err(|error| match error {
            UsdBackfillStartError::NoWork => {
                ManagerApiError::ParamInvalid(Some("USD backfill has no work".into()))
            }
            UsdBackfillStartError::ShuttingDown => {
                ManagerApiError::InternalServerError(Some("shutdown in progress".into()))
            }
            UsdBackfillStartError::AlreadyRunning => {
                ManagerApiError::DatabaseDup(Some("USD backfill is already running".into()))
            }
            UsdBackfillStartError::Storage(_) => ManagerApiError::DatabaseFatal(None),
            UsdBackfillStartError::AuditUnavailable(_) => ManagerApiError::StoreError(None),
            UsdBackfillStartError::CommandTask => ManagerApiError::InternalServerError(None),
        })
}

async fn usd_backfill_status(
    State(app_state): State<Arc<AppState>>,
) -> HttpResult<Option<UsdBackfillRunV2>> {
    HttpResult::new(app_state.cost_analysis().usd_backfill_status().await)
}

pub(super) fn create_cost_analysis_router() -> StateRouter {
    create_state_router().nest(
        "/cost-analysis",
        create_state_router()
            .route("/status", get(status))
            .route("/reconciliation/run", post(reconcile))
            .route(
                "/usd-backfill",
                post(usd_backfill_start).get(usd_backfill_status),
            )
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::app_state::create_test_app_state;
    use axum::{body::Body, http::Request};
    use cyder_database::TestDatabase;
    use tower::ServiceExt;

    #[tokio::test]
    async fn retired_dashboard_period_route_is_closed_while_operations_remain() {
        let database =
            TestDatabase::new_sqlite_default("cost-analysis-retired-period.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let router = create_cost_analysis_router().with_state(app_state);
        let retired = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/cost-analysis/dashboard-period")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(retired.status(), StatusCode::NOT_FOUND);
        for (method, path) in [
            ("GET", "/cost-analysis/status"),
            ("POST", "/cost-analysis/reconciliation/run"),
            ("GET", "/cost-analysis/usd-backfill"),
        ] {
            let response = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(path)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_ne!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }
}
