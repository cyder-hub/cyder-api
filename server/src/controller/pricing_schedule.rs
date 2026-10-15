use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;
use std::sync::Arc;

use axum::{
    extract::{Json, Path, Query, State, rejection::JsonRejection},
    routing::{get, post},
};
use cyder_domain::cost::pricing_schedule::{PricingSchedulePayloadV1, PricingSchedulePreviewV1};
use serde::Deserialize;

use crate::{
    service::{
        admin::pricing_schedule::{
            CreatePricingScheduleInput, PreviewPricingScheduleInput, PricingScheduleDetail,
            PricingScheduleListPage, PublishPricingScheduleInput, UpdatePricingScheduleInput,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::HttpResult,
};

use super::ManagerApiError;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    page: Option<usize>,
    page_size: Option<usize>,
    name: Option<String>,
    include_archived: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRequest {
    name: String,
    description: Option<String>,
    effective_from: i64,
    payload: PricingSchedulePayloadV1,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateRequest {
    expected_revision: i64,
    name: String,
    description: Option<String>,
    archive: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishRequest {
    expected_revision: i64,
    effective_from: i64,
    payload: PricingSchedulePayloadV1,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelRequest {
    expected_revision: i64,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewRequest {
    pricing_at: i64,
    payload: Option<PricingSchedulePayloadV1>,
    version_id: Option<i64>,
}

fn json<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, ManagerApiError> {
    payload.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Pricing Schedule payload: {}",
            error.body_text()
        )))
    })
}

async fn list(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListQuery>,
) -> Result<HttpResult<PricingScheduleListPage>, ManagerApiError> {
    Ok(HttpResult::new(
        state
            .admin()
            .pricing_schedule
            .list(
                query.page.unwrap_or(1),
                query.page_size.unwrap_or(20),
                query.name,
                query.include_archived.unwrap_or(true),
            )
            .await?,
    ))
}

async fn create(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    payload: Result<Json<CreateRequest>, JsonRejection>,
) -> Result<HttpResult<PricingScheduleDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        state
            .admin()
            .pricing_schedule
            .create_audited(
                &actor,
                CreatePricingScheduleInput {
                    name: request.name,
                    description: request.description,
                    effective_from: request.effective_from,
                    payload: request.payload,
                },
            )
            .await?,
    ))
}

async fn get_one(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<PricingScheduleDetail>, ManagerApiError> {
    Ok(HttpResult::new(
        state.admin().pricing_schedule.get(id).await?,
    ))
}

async fn update(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<UpdateRequest>, JsonRejection>,
) -> Result<HttpResult<PricingScheduleDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        state
            .admin()
            .pricing_schedule
            .update_audited(
                &actor,
                id,
                UpdatePricingScheduleInput {
                    expected_revision: request.expected_revision,
                    name: request.name,
                    description: request.description,
                    archive: request.archive,
                },
            )
            .await?,
    ))
}

async fn publish(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<PublishRequest>, JsonRejection>,
) -> Result<HttpResult<PricingScheduleDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        state
            .admin()
            .pricing_schedule
            .publish_audited(
                &actor,
                id,
                PublishPricingScheduleInput {
                    expected_revision: request.expected_revision,
                    effective_from: request.effective_from,
                    payload: request.payload,
                },
            )
            .await?,
    ))
}

async fn cancel(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(state): State<Arc<AppState>>,
    Path((id, version_id)): Path<(i64, i64)>,
    payload: Result<Json<CancelRequest>, JsonRejection>,
) -> Result<HttpResult<PricingScheduleDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        state
            .admin()
            .pricing_schedule
            .cancel_audited(
                &actor,
                id,
                version_id,
                request.expected_revision,
                request.reason,
            )
            .await?,
    ))
}

async fn preview(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<PreviewRequest>, JsonRejection>,
) -> Result<HttpResult<PricingSchedulePreviewV1>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        state
            .admin()
            .pricing_schedule
            .preview(PreviewPricingScheduleInput {
                pricing_at: request.pricing_at,
                payload: request.payload,
                version_id: request.version_id,
            })
            .await?,
    ))
}

pub(super) fn create_pricing_schedule_router() -> StateRouter {
    create_state_router()
        .route("/pricing-schedule/", post(create))
        .nest(
            "/pricing-schedule",
            create_state_router()
                .route("/", post(create))
                .route("/list", get(list))
                .route("/preview", post(preview))
                .route("/{id}", get(get_one).put(update))
                .route("/{id}/version", post(publish))
                .route("/{id}/version/{version_id}/cancel", post(cancel)),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::service::app_state::create_test_app_state;
    use cyder_database::TestDatabase;

    use super::{AppState, create_pricing_schedule_router};

    async fn send(
        state: &Arc<AppState>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder().method(method).uri(path);
        let body = if let Some(value) = body {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&value).unwrap())
        } else {
            Body::empty()
        };
        let response = create_pricing_schedule_router()
            .layer(axum::Extension(
                crate::service::admin::model::audit_tests::actor(
                    cyder_domain::user::UserOperation::PricingManagement,
                ),
            ))
            .with_state(Arc::clone(state))
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    fn payload() -> Value {
        json!({
            "timezone": "UTC",
            "rules": [{
                "rule_key": "all", "name": "All", "day_kind": "EVERY_DAY",
                "intervals": [{"start_minute": 0, "end_minute": 1440}]
            }],
            "include_dates": [], "exclude_dates": []
        })
    }

    #[test]
    fn schedule_commands_reject_retired_root_fields() {
        let valid = json!({"name":"Shared","effective_from":1,"payload":payload()});
        assert!(serde_json::from_value::<super::CreateRequest>(valid.clone()).is_ok());
        for field in ["name_key", "current_version_id", "version_no"] {
            let mut invalid = valid.clone();
            invalid[field] = json!("retired");
            assert!(serde_json::from_value::<super::CreateRequest>(invalid).is_err());
        }
        let mut update = json!({"expected_revision":0,"name":"Shared","archive":false});
        assert!(serde_json::from_value::<super::UpdateRequest>(update.clone()).is_ok());
        update["name_key"] = json!("retired");
        assert!(serde_json::from_value::<super::UpdateRequest>(update).is_err());
    }

    #[tokio::test]
    async fn manager_schedule_routes_create_preview_cancel_and_report_cas() {
        let db = crate::service::admin::model::audit_tests::current_database(
            "manager-schedule-routes.sqlite",
        )
        .await;
        let state = create_test_app_state(db.clone()).await;
        let effective = chrono::Utc::now().timestamp_millis() + 60_000;
        let (status, created) = send(
            &state,
            Method::POST,
            "/pricing-schedule",
            Some(json!({
                "name": " Shared ", "effective_from": effective,
                "payload": payload(),
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(created["data"]["name"], "Shared");
        assert!(created["data"].get("name_key").is_none());
        assert!(created["data"].get("current_version_id").is_none());
        assert!(created["data"]["versions"][0].get("version_no").is_none());
        let id = created["data"]["id"].as_i64().unwrap();
        let version_id = created["data"]["versions"][0]["id"].as_i64().unwrap();
        let (status, _) = send(&state, Method::POST, "/pricing-schedule/", Some(json!({}))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, listed) = send(
            &state,
            Method::GET,
            "/pricing-schedule/list?page=1&page_size=10",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{listed}");
        assert_eq!(listed["data"]["total"], 1);
        let (status, preview) = send(
            &state,
            Method::POST,
            "/pricing-schedule/preview",
            Some(json!({
                "pricing_at": effective, "version_id": version_id,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        assert_eq!(preview["data"]["reason"], "BASE_RULE");
        let (status, conflict) = send(
            &state,
            Method::PUT,
            &format!("/pricing-schedule/{id}"),
            Some(json!({
                "expected_revision": 5, "name": "Wrong", "archive": false,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
        let (status, cancelled) = send(
            &state,
            Method::POST,
            &format!("/pricing-schedule/{id}/version/{version_id}/cancel"),
            Some(json!({
                "expected_revision": 0, "reason": "rescheduled",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{cancelled}");
        assert!(
            cancelled["data"]["versions"][0]["cancelled_at"]
                .as_i64()
                .is_some()
        );
        db.runtime().close_and_drain().await;
    }

    #[test]
    fn manager_schedule_openapi_covers_published_routes() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-pricing-schedule.openapi.yaml"
        ))
        .expect("pricing schedule OpenAPI should parse");
        for (path, method) in [
            ("/api/admin/pricing-schedule/list", "get"),
            ("/api/admin/pricing-schedule/", "post"),
            ("/api/admin/pricing-schedule/{id}", "get"),
            ("/api/admin/pricing-schedule/{id}", "put"),
            ("/api/admin/pricing-schedule/{id}/version", "post"),
            (
                "/api/admin/pricing-schedule/{id}/version/{version_id}/cancel",
                "post",
            ),
            ("/api/admin/pricing-schedule/preview", "post"),
        ] {
            assert!(
                document["paths"][path][method].is_mapping(),
                "{method} {path}"
            );
        }
        assert_eq!(document["components"]["schemas"]["SchedulePayload"]["properties"]["rules"]["items"]["properties"]["day_kind"]["enum"].as_sequence().unwrap().len(), 3);
    }
}
