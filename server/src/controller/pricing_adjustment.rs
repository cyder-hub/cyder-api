use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;
use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    routing::{delete, get, post},
};
use serde::Deserialize;

use crate::service::admin::rate_card::{
    CreatePricingAdjustmentInput, PricingAdjustmentDetail, PricingAdjustmentListPage,
    PricingAdjustmentPhase,
};
use crate::service::app_state::{AppState, StateRouter, create_state_router};
use crate::utils::HttpResult;

use super::ManagerApiError;

#[derive(Debug, Deserialize, Default)]
struct ListQuery {
    model_id: Option<i64>,
    phase: Option<PricingAdjustmentPhase>,
    active_at: Option<i64>,
    page: Option<usize>,
    page_size: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRequest {
    model_id: i64,
    name: String,
    description: Option<String>,
    factor_ppm: i64,
    starts_at: i64,
    ends_at: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StopRequest {}

fn json<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, ManagerApiError> {
    payload.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Pricing Adjustment payload: {}",
            error.body_text()
        )))
    })
}

async fn list_adjustments(
    State(app_state): State<Arc<AppState>>,
    Query(query): Query<ListQuery>,
) -> Result<HttpResult<PricingAdjustmentListPage>, ManagerApiError> {
    let mut items = app_state
        .admin()
        .rate_card
        .list_adjustments(query.model_id)
        .await?;
    if let Some(phase) = query.phase {
        items.retain(|item| item.phase == phase);
    }
    if let Some(active_at) = query.active_at {
        items.retain(|item| {
            item.starts_at <= active_at && active_at < item.stopped_at.unwrap_or(item.ends_at)
        });
    }
    let page = query.page.unwrap_or(1);
    let page_size = query.page_size.unwrap_or(20);
    if page == 0 || !(1..=200).contains(&page_size) {
        return Err(ManagerApiError::ParamInvalid(Some(
            "page must be positive and page_size must be 1..=200".into(),
        )));
    }
    let total = items.len();
    let start = page.saturating_sub(1).saturating_mul(page_size);
    let items = items.into_iter().skip(start).take(page_size).collect();
    Ok(HttpResult::new(PricingAdjustmentListPage {
        page,
        page_size,
        total,
        items,
    }))
}

async fn create_adjustment(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreateRequest>, JsonRejection>,
) -> Result<HttpResult<PricingAdjustmentDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .create_adjustment_audited(
                &actor,
                CreatePricingAdjustmentInput {
                    model_id: request.model_id,
                    name: request.name,
                    description: request.description,
                    factor_ppm: request.factor_ppm,
                    starts_at: request.starts_at,
                    ends_at: request.ends_at,
                },
            )
            .await?,
    ))
}

async fn stop_adjustment(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<StopRequest>, JsonRejection>,
) -> Result<HttpResult<PricingAdjustmentDetail>, ManagerApiError> {
    let _request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .stop_adjustment_audited(&actor, id)
            .await?,
    ))
}

async fn delete_adjustment(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<()>, ManagerApiError> {
    app_state
        .admin()
        .rate_card
        .delete_adjustment_audited(&actor, id)
        .await?;
    Ok(HttpResult::new(()))
}

pub(super) fn create_pricing_adjustment_router() -> StateRouter {
    create_state_router()
        .route("/pricing-adjustment/list", get(list_adjustments))
        .route("/pricing-adjustment", post(create_adjustment))
        .route("/pricing-adjustment/{id}/stop", post(stop_adjustment))
        .route("/pricing-adjustment/{id}", delete(delete_adjustment))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    async fn send(
        state: &Arc<AppState>,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let response = create_pricing_adjustment_router()
            .layer(Extension(crate::service::admin::model::audit_tests::actor(
                cyder_domain::user::UserOperation::PricingManagement,
            )))
            .with_state(state.clone())
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }
    async fn insert(db: &cyder_database::TestDatabase, id: i64, start: i64, end: i64) {
        cyder_database::catalog_v2::CatalogV2Repository::insert_adjustment(
            db,
            cyder_domain::cost::rate_card::v2::PricingAdjustmentV2 {
                id,
                model_id: 10,
                name: format!("Adjustment {id}"),
                description: None,
                factor_ppm: 0,
                starts_at: start,
                ends_at: end,
                stopped_at: None,
                created_at: start - 1,
            },
        )
        .await
        .unwrap();
    }
    #[tokio::test]
    async fn adjustment_routes_reject_client_clock_and_preserve_historical_rows() {
        let (db, _) =
            crate::service::price_simulation::tests::fixture("adjustment-routes-current.sqlite")
                .await;
        let state = crate::service::app_state::create_test_app_state(db.clone()).await;
        let now = chrono::Utc::now().timestamp_millis();
        insert(&db, 25000, now - 60_000, now + 60_000).await;
        insert(&db, 25001, now + 120_000, now + 180_000).await;
        insert(&db, 25002, now - 180_000, now - 120_000).await;
        for body in [
            json!({"stopped_at":0}),
            json!({"stopped_at":i64::MAX}),
            json!({"now":now}),
        ] {
            let (status, value) =
                send(&state, Method::POST, "/pricing-adjustment/25000/stop", body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
        }
        let before = state.catalog().pricing_generation();
        let (status, value) = send(
            &state,
            Method::POST,
            "/pricing-adjustment/25000/stop",
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let values =
            cyder_database::catalog_v2::CatalogV2Repository::list_adjustments(&db, Some(10))
                .await
                .unwrap();
        let actual = values
            .iter()
            .find(|v| v.id == 25000)
            .unwrap()
            .stopped_at
            .unwrap();
        assert!(actual >= now && actual <= chrono::Utc::now().timestamp_millis());
        assert!(state.catalog().pricing_generation() > before);
        for id in [25000, 25001, 25002] {
            let (status, value) = send(
                &state,
                Method::POST,
                &format!("/pricing-adjustment/{id}/stop"),
                json!({}),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
        }
        for id in [25000, 25002] {
            let (status, value) = send(
                &state,
                Method::DELETE,
                &format!("/pricing-adjustment/{id}"),
                json!({}),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
        }
        let (status, value) = send(
            &state,
            Method::DELETE,
            "/pricing-adjustment/25001",
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        let values =
            cyder_database::catalog_v2::CatalogV2Repository::list_adjustments(&db, Some(10))
                .await
                .unwrap();
        assert_eq!(values.len(), 2);
        state.database().close_and_drain().await;
    }
    #[tokio::test]
    async fn adjustment_stop_samples_server_clock_after_pricing_write_lock() {
        let (db, _) =
            crate::service::price_simulation::tests::fixture("adjustment-lock-clock.sqlite").await;
        let state = crate::service::app_state::create_test_app_state(db.clone()).await;
        let now = chrono::Utc::now().timestamp_millis();
        insert(&db, 25100, now - 60_000, now + 60_000).await;
        let held = state.catalog().begin_pricing_write().await;
        let service = state.admin().rate_card.clone();
        let actor = crate::service::admin::model::audit_tests::actor(
            cyder_domain::user::UserOperation::PricingManagement,
        );
        let mut stop = Box::pin(service.stop_adjustment_audited(&actor, 25100));
        assert!(futures::poll!(stop.as_mut()).is_pending());
        let observed = chrono::Utc::now().timestamp_millis();
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while chrono::Utc::now().timestamp_millis() <= observed {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let after_wait = chrono::Utc::now().timestamp_millis();
        drop(held);
        let result = stop.await.unwrap();
        assert!(
            result.stopped_at.unwrap() >= after_wait,
            "clock sampled before lock release"
        );
        let values =
            cyder_database::catalog_v2::CatalogV2Repository::list_adjustments(&db, Some(10))
                .await
                .unwrap();
        assert_eq!(values[0].stopped_at, result.stopped_at);
        state.database().close_and_drain().await;
    }
    #[test]
    fn stop_request_accepts_only_empty_object_and_no_client_clock() {
        assert!(serde_json::from_value::<StopRequest>(serde_json::json!({})).is_ok());
        for value in [
            serde_json::json!({"stopped_at":0}),
            serde_json::json!({"stopped_at":9_223_372_036_854_775_807_i64}),
            serde_json::json!({"now":1}),
        ] {
            assert!(serde_json::from_value::<StopRequest>(value).is_err());
        }
    }
}
