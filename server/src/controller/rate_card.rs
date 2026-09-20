use std::sync::Arc;

use axum::{
    extract::{Json, Path, Query, State, rejection::JsonRejection},
    routing::{get, post},
};
use serde::Deserialize;

use crate::{
    service::{
        admin::rate_card::{CreateRateCardInput, CreateRateCardVersionInput, RateCardDetail},
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::HttpResult,
};
use cyder_domain::{cost::rate_card::v2::PricingPayloadV2, model::BillingScene};

use super::ManagerApiError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRateCardRequest {
    name: String,
    description: Option<String>,
    scene: BillingScene,
    currency_code: String,
    effective_from: i64,
    pricing: PricingPayloadV2,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateVersionRequest {
    expected_revision: i64,
    effective_from: i64,
    pricing: PricingPayloadV2,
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
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CreateRateCardRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .create(CreateRateCardInput {
                name: request.name,
                description: request.description,
                scene: request.scene,
                currency_code: request.currency_code,
                effective_from: request.effective_from,
                pricing: request.pricing,
            })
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
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    payload: Result<Json<CreateVersionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .create_version(
                id,
                CreateRateCardVersionInput {
                    expected_revision: request.expected_revision,
                    effective_from: request.effective_from,
                    pricing: request.pricing,
                },
            )
            .await?,
    ))
}

async fn cancel_version(
    State(app_state): State<Arc<AppState>>,
    Path((id, version_id)): Path<(i64, i64)>,
    payload: Result<Json<CancelVersionRequest>, JsonRejection>,
) -> Result<HttpResult<RateCardDetail>, ManagerApiError> {
    let request = json(payload)?;
    Ok(HttpResult::new(
        app_state
            .admin()
            .rate_card
            .cancel_version(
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
    #[test]
    fn r102_rate_card_openapi_matches_current_routes_and_pricing_v2_dto() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-rate-card.openapi.yaml"
        ))
        .expect("manager Rate Card OpenAPI should parse");
        assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.10"));
        for (path, method) in [
            ("/ai/manager/api/rate-card/", "post"),
            ("/ai/manager/api/rate-card/list", "get"),
            ("/ai/manager/api/rate-card/{id}", "get"),
            ("/ai/manager/api/rate-card/{id}/version", "post"),
            (
                "/ai/manager/api/rate-card/{id}/version/{version_id}/cancel",
                "post",
            ),
        ] {
            assert!(document["paths"][path][method].is_mapping());
        }
        let schemas = &document["components"]["schemas"];
        assert_eq!(
            schemas["RateCardVersion"]["properties"]["pricing_schema_version"]["const"].as_u64(),
            Some(2)
        );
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
