use crate::service::operation_audit::VerifiedOperationActor;
use axum::Extension;
use std::sync::Arc;

use axum::{
    extract::{Json, Path, Query, State, rejection::JsonRejection},
    routing::{get, post},
};
use serde::Deserialize;

use crate::{
    service::{
        admin::rate_card::{CreateRateCardV5Input, CreateRateCardVersionV5Input, RateCardDetail},
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::HttpResult,
};
use cyder_domain::{cost::rate_card::v5::PricingPayloadV5, model::BillingScene};

use super::ManagerApiError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRateCardRequest {
    pricing_schema_version: u32,
    name: String,
    description: Option<String>,
    scene: BillingScene,
    currency_code: String,
    effective_from: i64,
    schedule_id: Option<i64>,
    #[serde(deserialize_with = "crate::service::rating_context::wire::deserialize")]
    pricing: PricingPayloadV5,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateVersionRequest {
    pricing_schema_version: u32,
    expected_revision: i64,
    effective_from: i64,
    schedule_id: Option<i64>,
    #[serde(deserialize_with = "crate::service::rating_context::wire::deserialize")]
    pricing: PricingPayloadV5,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CancelVersionRequest {
    expected_revision: i64,
    cancellation_reason: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RateCardListQuery {
    name: Option<String>,
    scene: Option<BillingScene>,
    currency: Option<String>,
}

fn json<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, ManagerApiError> {
    payload.map(|Json(value)| value).map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid Rate Card payload: {}",
            error.body_text()
        )))
    })
}

async fn list_rate_cards(
    State(app_state): State<Arc<AppState>>,
    Query(query): Query<RateCardListQuery>,
) -> Result<HttpResult<Vec<RateCardDetail>>, ManagerApiError> {
    let mut items = app_state.admin().rate_card.list().await?;
    if let Some(name) = query.name {
        let name = name.to_lowercase();
        items.retain(|item| item.name.to_lowercase().contains(&name));
    }
    if let Some(scene) = query.scene {
        items.retain(|item| item.scene == scene);
    }
    if let Some(currency) = query.currency {
        items.retain(|item| item.currency_code.eq_ignore_ascii_case(&currency));
    }
    Ok(HttpResult::new(items))
}

async fn create_rate_card(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreateRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    if request.pricing_schema_version != 5 {
        return Err(ManagerApiError::ParamInvalid(Some(
            "new Rate Card versions require pricing_schema_version=5".into(),
        )));
    }
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .create_v5_audited(
                &actor,
                CreateRateCardV5Input {
                    name: request.name,
                    description: request.description,
                    scene: request.scene,
                    currency_code: request.currency_code,
                    effective_from: request.effective_from,
                    schedule_id: request.schedule_id,
                    pricing: request.pricing,
                },
            )
            .await?,
    ))
}

async fn get_rate_card(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    Ok(HttpResult::new(app_state.admin().rate_card.get(id).await?))
}

async fn create_version(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<CreateVersionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    if request.pricing_schema_version != 5 {
        return Err(ManagerApiError::ParamInvalid(Some(
            "new Rate Card versions require pricing_schema_version=5".into(),
        )));
    }
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .create_version_v5_audited(
                &actor,
                id,
                CreateRateCardVersionV5Input {
                    expected_revision: request.expected_revision,
                    effective_from: request.effective_from,
                    schedule_id: request.schedule_id,
                    pricing: request.pricing,
                },
            )
            .await?,
    ))
}

async fn cancel_version(
    Extension(actor): Extension<VerifiedOperationActor>,
    State(app_state): State<Arc<AppState>>,
    Path((id, version_id)): Path<(i64, i64)>,
    payload: Result<Json<CancelVersionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .cancel_version_audited(
                &actor,
                id,
                version_id,
                request.expected_revision,
                request.cancellation_reason,
            )
            .await?,
    ))
}

pub(super) fn create_rate_card_router() -> StateRouter {
    create_state_router().nest(
        "/rate-card",
        create_state_router()
            .route("/", post(create_rate_card))
            .route("/list", get(list_rate_cards))
            .route("/{id}", get(get_rate_card))
            .route("/{id}/version", post(create_version))
            .route("/{id}/version/{version_id}/cancel", post(cancel_version)),
    )
}

#[cfg(test)]
mod tests {
    use super::create_rate_card_router;
    use crate::service::admin::pricing_schedule::CreatePricingScheduleInput;
    use crate::service::app_state::create_test_app_state;
    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode, header},
    };
    use cyder_database::TestDatabase;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    async fn send(
        state: &std::sync::Arc<crate::service::app_state::AppState>,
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
        let response = create_rate_card_router()
            .layer(axum::Extension(
                crate::service::admin::model::audit_tests::actor(
                    cyder_domain::user::UserOperation::PricingManagement,
                ),
            ))
            .with_state(state.clone())
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn rate_card_routes_require_v4_and_roundtrip_independent_schedule_binding() {
        let db = crate::service::admin::model::audit_tests::current_database(
            "rate-card-v4-routes.sqlite",
        )
        .await;
        let state = create_test_app_state(db.clone()).await;
        let profile = json!({"tier_mode":"NONE","base":{"min_basis_quantity":"0","items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":"10"},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]});
        let effective = chrono::Utc::now().timestamp_millis() + 600_000;
        let initial_generation = state.catalog().pricing_generation();
        let mut body = json!({"pricing_schema_version":3,"name":"Current card","scene":"CONVERSATION","currency_code":"USD","effective_from":effective,"schedule_id":null,"pricing":{"standard":profile.clone(),"scheduled":null}});
        let (status, rejected) = send(&state, Method::POST, "/rate-card", Some(body.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}");
        body["pricing_schema_version"] = json!(5);
        let mut retired_base = body.clone();
        retired_base["pricing"]["standard"]["base"]["items"][0]["unit_price"]["pricing_quantity"] =
            json!(1);
        assert_eq!(
            send(&state, Method::POST, "/rate-card", Some(retired_base))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        let mut old_format = body.clone();
        old_format["pricing_schema_version"] = json!(4);
        assert_eq!(
            send(&state, Method::POST, "/rate-card", Some(old_format))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        for retired in ["version_no", "current_version_id", "name_key"] {
            let mut invalid = body.clone();
            invalid[retired] = json!(1);
            let (status, error) = send(&state, Method::POST, "/rate-card", Some(invalid)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
        }
        let (status, created) = send(&state, Method::POST, "/rate-card", Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert!(state.catalog().pricing_generation() > initial_generation);
        let card = &created["data"];
        let id = card["id"].as_i64().unwrap();
        let vid = card["versions"][0]["id"].as_i64().unwrap();
        assert_eq!(card["versions"][0]["pricing_schema_version"], 5);
        assert!(card["versions"][0].get("version_no").is_none());
        assert!(card.get("current_version_id").is_none());
        assert_eq!(
            card["versions"][0]["pricing"]["standard"]["tier_mode"],
            "NONE"
        );
        let (status, detail) = send(&state, Method::GET, &format!("/rate-card/{id}"), None).await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert_eq!(detail["data"], *card);
        let next = json!({"pricing_schema_version":5,"expected_revision":0,"effective_from":effective+1000,"schedule_id":null,"pricing":{"standard":profile.clone(),"scheduled":null}});
        let (status, rejected) = send(
            &state,
            Method::POST,
            &format!("/rate-card/{id}/version"),
            Some(next),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}");
        let (status, cancelled) = send(
            &state,
            Method::POST,
            &format!("/rate-card/{id}/version/{vid}/cancel"),
            Some(json!({"expected_revision":0,"cancellation_reason":"superseded"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{cancelled}");
        assert_eq!(cancelled["data"]["revision"], 1);
        assert!(
            cancelled["data"]["versions"][0]["cancelled_at"]
                .as_i64()
                .is_some()
        );
        let schedule=state.admin().pricing_schedule.create_audited(&crate::service::admin::model::audit_tests::actor(cyder_domain::user::UserOperation::PricingManagement), CreatePricingScheduleInput{name:"Shared calendar".into(),description:None,effective_from:effective,payload:serde_json::from_value(json!({"timezone":"UTC","rules":[{"rule_key":"day","name":"Day","day_kind":"EVERY_DAY","intervals":[{"start_minute":0,"end_minute":1440}]}],"include_dates":[],"exclude_dates":[]})).unwrap()}).await.unwrap();
        body["name"] = json!("Scheduled card");
        body["schedule_id"] = json!(schedule.id);
        body["pricing"] = json!({"standard":null,"scheduled":{"default_profile":profile.clone(),"alternate_profile":profile.clone()}});
        let mut duplicate = body.clone();
        duplicate["pricing"]["scheduled"]["schedule_id"] = json!(schedule.id);
        let (status, error) = send(&state, Method::POST, "/rate-card", Some(duplicate)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
        let (status, periodic) = send(&state, Method::POST, "/rate-card", Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{periodic}");
        assert_eq!(periodic["data"]["versions"][0]["schedule_id"], schedule.id);
        assert!(
            periodic["data"]["versions"][0]["pricing"]["scheduled"]
                .get("schedule_id")
                .is_none()
        );
        let (status, retired) = send(
            &state,
            Method::GET,
            "/rate-card/legacy-schedule-check",
            None,
        )
        .await;
        assert_ne!(status, StatusCode::OK, "{retired}");
        db.runtime().close_and_drain().await;
    }

    #[test]
    fn rate_card_openapi_requires_current_v5_without_retired_counter_or_scan() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-rate-card.openapi.yaml"
        ))
        .expect("manager Rate Card OpenAPI should parse");
        assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.10"));
        for (path, method) in [
            ("/api/admin/rate-card", "post"),
            ("/api/admin/rate-card/list", "get"),
            ("/api/admin/rate-card/{id}", "get"),
            ("/api/admin/rate-card/{id}/version", "post"),
            (
                "/api/admin/rate-card/{id}/version/{version_id}/cancel",
                "post",
            ),
        ] {
            assert!(document["paths"][path][method].is_mapping());
        }
        let schemas = &document["components"]["schemas"];
        assert_eq!(
            schemas["CreateRateCardRequest"]["properties"]["pricing_schema_version"]["const"]
                .as_u64(),
            Some(5)
        );
        assert_eq!(schemas["CreateRateCardVersionRequest"]["properties"]["pricing_schema_version"]["const"].as_u64(), Some(5));
        assert_eq!(
            schemas["RateCardVersion"]["properties"]["pricing_schema_version"]["enum"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_u64)
                .collect::<Vec<_>>(),
            vec![5]
        );
        assert!(schemas["PricingPayloadV5"]["properties"]["scheduled"].is_mapping());
        assert!(document["paths"]["/api/admin/rate-card/legacy-schedule-check"].is_null());
        assert!(schemas["RateCardVersion"]["properties"]["version_no"].is_null());
        assert!(schemas["ScheduledPricingV5"]["properties"]["schedule_id"].is_null());
        assert!(
            schemas["UnitPrice"]["oneOf"]
                .as_sequence()
                .unwrap()
                .iter()
                .any(|item| { item["properties"]["mode"]["const"].as_str() == Some("SPEC_TABLE") })
        );
        assert_eq!(
            schemas["BillingScene"]["enum"].as_sequence().unwrap().len(),
            7
        );
        let serialized = serde_yaml::to_string(&document).unwrap();
        for retired in ["pricing_schema_version: 1", "with-version"] {
            assert!(!serialized.contains(retired));
        }
    }
}
