use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, RawQuery, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    cost::rate_card::CurrencyCode,
    database::fx_rate::{FxRateFactCursor, FxRateRepositoryError, MAX_FX_FACT_LIST_LIMIT},
    schema::enum_def::FxRateProvider,
    service::{
        admin::fx_rate::{
            ConfigureAutomaticFxSourceCommand, FxRateAdminError, FxRateFactPageView,
            FxRateFactView, FxRateStatus, FxRefreshResult, ManualFxRateResult,
            RecordManualFxRateCommand,
        },
        app_state::{AppState, StateRouter, create_state_router},
        fx_rate::FxRateServiceError,
    },
    utils::HttpResult,
};

const DEFAULT_FACT_LIMIT: i64 = 50;

#[derive(Debug)]
struct FxRateHttpError {
    status: StatusCode,
    code: usize,
    message: String,
}

impl FxRateHttpError {
    fn validation(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1522,
            message: message.into(),
        }
    }

    fn cursor() -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1523,
            message: "FX fact cursor was not found".to_string(),
        }
    }

    fn not_found() -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: 1002,
            message: "FX fact was not found".to_string(),
        }
    }

    fn conflict(code: usize, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: "FX rate operation failed".to_string(),
        }
    }

    fn unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code: 1526,
            message: "FX rate operation is temporarily unavailable".to_string(),
        }
    }
}

impl From<FxRateAdminError> for FxRateHttpError {
    fn from(error: FxRateAdminError) -> Self {
        match error {
            FxRateAdminError::Validation(message) => Self::validation(message),
            FxRateAdminError::MutationTask => Self::unavailable(),
            FxRateAdminError::Service(FxRateServiceError::RefreshInProgress) => {
                Self::conflict(1525, "FX automatic refresh is already in progress")
            }
            FxRateAdminError::Service(FxRateServiceError::Provider(_)) => Self::unavailable(),
            FxRateAdminError::Service(FxRateServiceError::Repository(error))
            | FxRateAdminError::Repository(error) => match error {
                FxRateRepositoryError::Candidate(_)
                | FxRateRepositoryError::InvalidObservation(_)
                | FxRateRepositoryError::Conversion(_) => Self::validation(error.to_string()),
                FxRateRepositoryError::CursorNotFound => Self::cursor(),
                FxRateRepositoryError::ContentConflict => {
                    Self::conflict(1524, "FX operation id was replayed with different content")
                }
                FxRateRepositoryError::SourceRevisionConflict { expected, actual } => {
                    Self::conflict(
                        1524,
                        format!(
                            "FX source revision conflict; expected {expected}, actual {actual}"
                        ),
                    )
                }
                FxRateRepositoryError::AutomaticSourceDisabled
                | FxRateRepositoryError::SourceProviderConflict => {
                    Self::conflict(1524, "FX source state changed during the operation")
                }
                FxRateRepositoryError::GlobalRateMissing { .. }
                | FxRateRepositoryError::PairMissing { .. }
                | FxRateRepositoryError::Integrity(_)
                | FxRateRepositoryError::Database { .. }
                | FxRateRepositoryError::Persistence(_) => Self::internal(),
            },
        }
    }
}

impl IntoResponse for FxRateHttpError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({
                "code": self.code,
                "msg": self.message,
            })),
        )
            .into_response()
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManualFxRateRequest {
    operation_id: String,
    base_currency: String,
    quote_currency: String,
    rate_picos: String,
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AutomaticFxSourceRequest {
    expected_revision: i64,
    enabled: bool,
    provider: FxRateProvider,
}

fn json_payload<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, FxRateHttpError> {
    payload
        .map(|Json(payload)| payload)
        .map_err(|error| FxRateHttpError::validation(format!("invalid JSON body: {error}")))
}

async fn fx_rate_status(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<FxRateStatus>, FxRateHttpError> {
    Ok(HttpResult::new(app_state.admin.fx_rate.status().await?))
}

async fn list_fx_rate_facts(
    State(app_state): State<Arc<AppState>>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<FxRateFactPageView>, FxRateHttpError> {
    let (cursor, limit) = parse_fact_query(raw_query.as_deref())?;
    Ok(HttpResult::new(
        app_state.admin.fx_rate.list_facts(cursor, limit).await?,
    ))
}

async fn get_fx_rate_fact(
    State(app_state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<HttpResult<FxRateFactView>, FxRateHttpError> {
    if id <= 0 {
        return Err(FxRateHttpError::validation("FX fact id must be positive"));
    }
    Ok(HttpResult::new(
        app_state
            .admin
            .fx_rate
            .get_fact(id)
            .await?
            .ok_or_else(FxRateHttpError::not_found)?,
    ))
}

async fn record_manual_fx_rate(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<ManualFxRateRequest>, JsonRejection>,
) -> Result<HttpResult<ManualFxRateResult>, FxRateHttpError> {
    let request = json_payload(payload)?;
    let operation_id = parse_canonical_operation_id(&request.operation_id)?;
    let base_currency = CurrencyCode::parse(&request.base_currency)
        .map_err(|_| FxRateHttpError::validation("base_currency is invalid"))?;
    let quote_currency = CurrencyCode::parse(&request.quote_currency)
        .map_err(|_| FxRateHttpError::validation("quote_currency is invalid"))?;
    let rate_picos = parse_rate_picos(&request.rate_picos)?;
    let reason = request.reason.trim().to_string();
    if !(1..=500).contains(&reason.chars().count()) {
        return Err(FxRateHttpError::validation(
            "reason must contain between 1 and 500 Unicode scalars after trimming",
        ));
    }
    Ok(HttpResult::new(
        app_state
            .admin
            .fx_rate
            .record_manual(RecordManualFxRateCommand {
                operation_id,
                base_currency,
                quote_currency,
                rate_picos,
                reason,
            })
            .await?,
    ))
}

async fn configure_automatic_fx_source(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<AutomaticFxSourceRequest>, JsonRejection>,
) -> Result<HttpResult<FxRefreshResult>, FxRateHttpError> {
    let request = json_payload(payload)?;
    if request.expected_revision < 0 {
        return Err(FxRateHttpError::validation(
            "expected_revision must be non-negative",
        ));
    }
    Ok(HttpResult::new(
        app_state
            .admin
            .fx_rate
            .configure_automatic_source(ConfigureAutomaticFxSourceCommand {
                expected_revision: request.expected_revision,
                enabled: request.enabled,
                provider: request.provider,
            })
            .await?,
    ))
}

async fn refresh_fx_rate(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<FxRefreshResult>, FxRateHttpError> {
    Ok(HttpResult::new(app_state.admin.fx_rate.refresh().await?))
}

fn parse_fact_query(
    raw_query: Option<&str>,
) -> Result<(Option<FxRateFactCursor>, i64), FxRateHttpError> {
    let mut cursor_created_at = None;
    let mut cursor_id = None;
    let mut limit = None;
    for (key, value) in url::form_urlencoded::parse(raw_query.unwrap_or_default().as_bytes()) {
        let slot = match key.as_ref() {
            "cursor_created_at" => &mut cursor_created_at,
            "cursor_id" => &mut cursor_id,
            "limit" => &mut limit,
            _ => {
                return Err(FxRateHttpError::validation(
                    "FX fact query contains an unknown parameter",
                ));
            }
        };
        if slot.is_some() {
            return Err(FxRateHttpError::validation(
                "FX fact query contains a repeated parameter",
            ));
        }
        *slot = Some(
            value
                .parse::<i64>()
                .map_err(|_| FxRateHttpError::validation(format!("{key} is invalid")))?,
        );
    }
    let cursor = match (cursor_created_at, cursor_id) {
        (None, None) => None,
        (Some(created_at), Some(id)) if created_at >= 0 && id > 0 => {
            Some(FxRateFactCursor { created_at, id })
        }
        _ => {
            return Err(FxRateHttpError::validation(
                "cursor_created_at and cursor_id must be supplied together",
            ));
        }
    };
    let limit = limit.unwrap_or(DEFAULT_FACT_LIMIT);
    if !(1..=MAX_FX_FACT_LIST_LIMIT).contains(&limit) {
        return Err(FxRateHttpError::validation(
            "limit must be between 1 and 200",
        ));
    }
    Ok((cursor, limit))
}

fn parse_canonical_operation_id(value: &str) -> Result<Uuid, FxRateHttpError> {
    let operation_id = Uuid::parse_str(value)
        .map_err(|_| FxRateHttpError::validation("operation_id must be a canonical UUID"))?;
    if operation_id.hyphenated().to_string() != value {
        return Err(FxRateHttpError::validation(
            "operation_id must be a canonical lowercase UUID",
        ));
    }
    Ok(operation_id)
}

fn parse_rate_picos(value: &str) -> Result<i64, FxRateHttpError> {
    if value.is_empty()
        || value.len() > 19
        || value.starts_with('0')
        || !value.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(FxRateHttpError::validation(
            "rate_picos must match ^[1-9][0-9]{0,18}$",
        ));
    }
    value.parse::<i64>().map_err(|_| {
        FxRateHttpError::validation("rate_picos exceeds the supported positive i64 range")
    })
}

pub fn create_fx_rate_router() -> StateRouter {
    create_state_router().nest(
        "/fx-rates",
        create_state_router()
            .route("/status", get(fx_rate_status))
            .route("/facts", get(list_fx_rate_facts))
            .route("/facts/{id}", get(get_fx_rate_fact))
            .route("/manual", post(record_manual_fx_rate))
            .route(
                "/automatic-source",
                axum::routing::put(configure_automatic_fx_source),
            )
            .route("/refresh", post(refresh_fx_rate))
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use axum::{
        body::{Body, to_bytes},
        extract::ConnectInfo,
        http::{Method, Request, StatusCode, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
    use crate::{
        config::ClientIdentityConfig,
        database::TestDatabase,
        ingress::{
            client_identity::ClientIdentityResolver,
            web_security::{MANAGER_CONTENT_SECURITY_POLICY, MANAGER_PERMISSIONS_POLICY},
        },
        service::app_state::create_test_app_state,
    };

    async fn send_direct(
        app_state: &Arc<AppState>,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        let body = if let Some(value) = body {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&value).unwrap())
        } else {
            Body::empty()
        };
        let response = create_fx_rate_router()
            .with_state(Arc::clone(app_state))
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
        (status, body)
    }

    #[test]
    fn manual_and_fact_query_parsers_are_strict() {
        assert!(parse_canonical_operation_id("018f4f52-b6a1-7b5d-b5a1-010203040511").is_ok());
        assert!(parse_canonical_operation_id("018F4F52-B6A1-7B5D-B5A1-010203040511").is_err());
        for valid in ["1", "7250000000000", "9223372036854775807"] {
            assert!(parse_rate_picos(valid).is_ok(), "{valid}");
        }
        for invalid in ["", "0", "01", "+1", "1.0", "9223372036854775808"] {
            assert!(parse_rate_picos(invalid).is_err(), "{invalid}");
        }
        assert_eq!(parse_fact_query(None).unwrap(), (None, 50));
        assert!(parse_fact_query(Some("limit=200")).is_ok());
        assert!(parse_fact_query(Some("limit=201")).is_err());
        assert!(parse_fact_query(Some("limit=1&limit=2")).is_err());
        assert!(parse_fact_query(Some("cursor_id=1")).is_err());
        assert!(parse_fact_query(Some("unknown=1")).is_err());
    }

    #[tokio::test]
    async fn fx_rate_controller_manual_idempotency_cursor_and_negative_contracts_work() {
        let database = TestDatabase::new_sqlite_default("r76-fx-controller.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;

        let (status, body) = send_direct(&app_state, Method::GET, "/fx-rates/status", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["health"], "MISSING");

        let operation_id = "018f4f52-b6a1-7b5d-b5a1-010203040511";
        let manual = json!({
            "operation_id": operation_id,
            "base_currency": "usd",
            "quote_currency": "cny",
            "rate_picos": "7250000000000",
            "reason": "  operator evidence  "
        });
        let (status, created) = send_direct(
            &app_state,
            Method::POST,
            "/fx-rates/manual",
            Some(manual.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(created["data"]["created"], true);
        assert_eq!(created["data"]["status"]["health"], "MANUAL_OVERRIDE");
        assert_eq!(
            created["data"]["facts"][0]["manual_reason"],
            "operator evidence"
        );
        let direct_fact_id = created["data"]["facts"][0]["id"].as_i64().unwrap();
        let (status, direct_fact) = send_direct(
            &app_state,
            Method::GET,
            &format!("/fx-rates/facts/{direct_fact_id}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{direct_fact}");
        assert_eq!(direct_fact["data"]["id"], direct_fact_id);
        let (status, missing_fact) =
            send_direct(&app_state, Method::GET, "/fx-rates/facts/1", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing_fact}");
        assert_eq!(missing_fact["code"], 1002);
        let observation_id = created["data"]["observation_id"].clone();

        let (status, replay) = send_direct(
            &app_state,
            Method::POST,
            "/fx-rates/manual",
            Some(manual.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{replay}");
        assert_eq!(replay["data"]["created"], false);
        assert_eq!(replay["data"]["observation_id"], observation_id);

        let mut conflict = manual.clone();
        conflict["rate_picos"] = json!("8000000000000");
        let (status, body) =
            send_direct(&app_state, Method::POST, "/fx-rates/manual", Some(conflict)).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], 1524);

        let mut unknown = manual;
        unknown["unknown"] = json!(true);
        let (status, body) =
            send_direct(&app_state, Method::POST, "/fx-rates/manual", Some(unknown)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], 1522);

        let (status, facts) =
            send_direct(&app_state, Method::GET, "/fx-rates/facts?limit=1", None).await;
        assert_eq!(status, StatusCode::OK, "{facts}");
        assert_eq!(facts["data"]["items"].as_array().unwrap().len(), 1);
        let cursor_created_at = facts["data"]["next_cursor_created_at"].as_i64().unwrap();
        let cursor_id = facts["data"]["next_cursor_id"].as_i64().unwrap();
        let (status, second_page) = send_direct(
            &app_state,
            Method::GET,
            &format!(
                "/fx-rates/facts?limit=1&cursor_created_at={cursor_created_at}&cursor_id={cursor_id}"
            ),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{second_page}");
        assert_ne!(
            second_page["data"]["items"][0]["id"],
            facts["data"]["items"][0]["id"]
        );
        let (status, body) = send_direct(
            &app_state,
            Method::GET,
            "/fx-rates/facts?cursor_created_at=1&cursor_id=9223372036854775807",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], 1523);

        let revision = replay["data"]["status"]["source_state"]["revision"]
            .as_i64()
            .unwrap();
        let (status, body) = send_direct(
            &app_state,
            Method::PUT,
            "/fx-rates/automatic-source",
            Some(json!({
                "expected_revision": revision,
                "enabled": false,
                "provider": "CUSTOM"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], 1522);
        let (status, disabled) = send_direct(
            &app_state,
            Method::PUT,
            "/fx-rates/automatic-source",
            Some(json!({
                "expected_revision": revision,
                "enabled": false,
                "provider": "ECB"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{disabled}");
        assert_eq!(disabled["data"]["outcome"], "DISABLED");
        let (status, body) = send_direct(
            &app_state,
            Method::PUT,
            "/fx-rates/automatic-source",
            Some(json!({
                "expected_revision": revision + 1,
                "enabled": false,
                "provider": "ECB"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["code"], 1524);
        let (status, refresh) =
            send_direct(&app_state, Method::POST, "/fx-rates/refresh", None).await;
        assert_eq!(status, StatusCode::OK, "{refresh}");
        assert_eq!(refresh["data"]["outcome"], "DISABLED");

        for (method, uri) in [
            (Method::DELETE, "/fx-rates/facts"),
            (Method::DELETE, "/fx-rates/manual"),
            (Method::PATCH, "/fx-rates/automatic-source"),
        ] {
            let (status, _) = send_direct(&app_state, method, uri, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        }
    }

    #[tokio::test]
    async fn manager_fx_route_enforces_auth_no_store_and_web_security() {
        let database = TestDatabase::new_sqlite_default("r76-fx-manager-security.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let tokens = app_state
            .admin
            .auth
            .bootstrap("manager FX security password")
            .await
            .unwrap();
        let send = |token: Option<String>| {
            let app_state = Arc::clone(&app_state);
            async move {
                let mut builder = Request::builder()
                    .method(Method::GET)
                    .uri("/manager/api/fx-rates/status");
                if let Some(token) = token {
                    builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
                }
                let mut request = builder.body(Body::empty()).unwrap();
                request
                    .extensions_mut()
                    .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_260))));
                super::super::create_manager_router(
                    Arc::clone(&app_state),
                    Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
                )
                .with_state(app_state)
                .oneshot(request)
                .await
                .unwrap()
            }
        };
        let unauthorized = send(None).await;
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(unauthorized.headers()[header::CACHE_CONTROL], "no-store");
        let authorized = send(Some(tokens.access_token)).await;
        assert_eq!(authorized.status(), StatusCode::OK);
        assert_eq!(authorized.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            authorized.headers()["content-security-policy"],
            MANAGER_CONTENT_SECURITY_POLICY
        );
        assert_eq!(
            authorized.headers()["permissions-policy"],
            MANAGER_PERMISSIONS_POLICY
        );
    }

    #[test]
    fn manager_fx_openapi_matches_routes_dtos_and_error_registry() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-fx-rate.openapi.yaml"
        ))
        .expect("manager FX OpenAPI should parse");
        assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
        assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.1"));
        assert_eq!(
            document["x-cyder-default-cache-control"].as_str(),
            Some("no-store")
        );
        let expected = [
            (
                "/ai/manager/api/fx-rates/status",
                "get",
                "getFxRateStatus",
                vec![],
            ),
            (
                "/ai/manager/api/fx-rates/facts",
                "get",
                "listFxRateFacts",
                vec![1522, 1523],
            ),
            (
                "/ai/manager/api/fx-rates/facts/{id}",
                "get",
                "getFxRateFact",
                vec![1522],
            ),
            (
                "/ai/manager/api/fx-rates/manual",
                "post",
                "recordManualFxRate",
                vec![1522, 1524],
            ),
            (
                "/ai/manager/api/fx-rates/automatic-source",
                "put",
                "configureAutomaticFxSource",
                vec![1522, 1524, 1525],
            ),
            (
                "/ai/manager/api/fx-rates/refresh",
                "post",
                "refreshFxRates",
                vec![1524, 1525],
            ),
        ];
        assert_eq!(
            document["paths"].as_mapping().unwrap().len(),
            expected.len()
        );
        for (path, method, operation_id, domain_codes) in expected {
            let operation = &document["paths"][path][method];
            assert_eq!(operation["operationId"].as_str(), Some(operation_id));
            let codes = operation["x-cyder-error-codes"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_u64)
                .collect::<Vec<_>>();
            for access_code in 1431..=1436 {
                assert!(codes.contains(&access_code));
            }
            assert!(codes.contains(&1100));
            assert!(codes.contains(&1526));
            assert_eq!(
                codes
                    .iter()
                    .copied()
                    .filter(|code| (1522..=1525).contains(code))
                    .collect::<Vec<_>>(),
                domain_codes
            );
            for status in ["200", "401", "500", "503"] {
                assert!(
                    operation["responses"][status].is_mapping(),
                    "{method} {path} {status}"
                );
            }
        }
        for request in ["ManualFxRateRequest", "AutomaticFxSourceRequest"] {
            assert_eq!(
                document["components"]["schemas"][request]["additionalProperties"].as_bool(),
                Some(false)
            );
        }
        assert_eq!(
            document["components"]["schemas"]["FxSourceHealth"]["enum"]
                .as_sequence()
                .unwrap()
                .len(),
            6
        );
        assert_eq!(
            document["components"]["schemas"]["ManualFxRateRequest"]["properties"]
                ["rate_picos"]["pattern"]
                .as_str(),
            Some("^[1-9][0-9]{0,18}$")
        );
    }
}
