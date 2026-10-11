use std::sync::Arc;

use axum::{
    Json,
    extract::{
        Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::Utc;
use cyder_domain::statistics::{
    MAX_STATISTICS_POINTS, MAX_STATISTICS_RANGE_DAYS, StatisticsGranularity, StatisticsPreset,
    StatisticsRange, StatisticsTimeError, StatisticsTimezone, TimeField,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    controller::ManagerApiError,
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        metrics::{
            operations::{
                OperationsDefinition, OperationsOptionsInput, OperationsOrderInput,
                OperationsPageInput, OperationsQueryError, OperationsUsageInput,
            },
            statistics::plan_display_buckets,
        },
    },
    utils::HttpResult,
};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ContextQuery {}

#[derive(Debug, Serialize)]
struct ContextResponse {
    operations_definition: OperationsDefinition,
    timezone: &'static str,
    server_time_ms: i64,
    max_range_days: i64,
    max_points: usize,
    presets: [StatisticsPreset; 7],
    granularities: [StatisticsGranularity; 4],
}

async fn context(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Query<ContextQuery>, QueryRejection>,
) -> Result<HttpResult<ContextResponse>, ManagerApiError> {
    let Query(_payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid statistics context query: {error}")))
    })?;
    let timezone = configured_timezone(&app_state)?;
    Ok(HttpResult::new(ContextResponse {
        operations_definition: OperationsDefinition::CURRENT,
        timezone: timezone.name(),
        server_time_ms: Utc::now().timestamp_millis().max(0),
        max_range_days: MAX_STATISTICS_RANGE_DAYS,
        max_points: MAX_STATISTICS_POINTS,
        presets: [
            StatisticsPreset::Today,
            StatisticsPreset::Yesterday,
            StatisticsPreset::ThisWeek,
            StatisticsPreset::LastSevenDays,
            StatisticsPreset::LastThirtyDays,
            StatisticsPreset::ThisMonth,
            StatisticsPreset::LastMonth,
        ],
        granularities: [
            StatisticsGranularity::FiveMinute,
            StatisticsGranularity::Hour,
            StatisticsGranularity::Day,
            StatisticsGranularity::Month,
        ],
    }))
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
enum ResolveRangeRequest {
    Preset {
        preset: StatisticsPreset,
    },
    Custom {
        start_local: String,
        end_local: String,
        start_offset_seconds: Option<i32>,
        end_offset_seconds: Option<i32>,
    },
}

#[derive(Debug, Serialize)]
struct ResolveRangeResponse {
    timezone: &'static str,
    snapshot_ms: i64,
    range: StatisticsRange,
    granularity: StatisticsGranularity,
    point_count: usize,
}

#[derive(Debug, Serialize)]
struct RangeFieldError {
    field: &'static str,
    reason: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    allowed_offsets_seconds: Option<[i32; 2]>,
}

fn time_field_name(field: TimeField) -> &'static str {
    match field {
        TimeField::Start => "start_local",
        TimeField::End => "end_local",
    }
}

fn range_field_error(error: StatisticsTimeError) -> RangeFieldError {
    match error {
        StatisticsTimeError::InvalidLocalDateTime(field) => RangeFieldError {
            field: time_field_name(field),
            reason: "INVALID_LOCAL_DATETIME",
            allowed_offsets_seconds: None,
        },
        StatisticsTimeError::NonexistentLocalDateTime(field) => RangeFieldError {
            field: time_field_name(field),
            reason: "NONEXISTENT_LOCAL_DATETIME",
            allowed_offsets_seconds: None,
        },
        StatisticsTimeError::AmbiguousLocalDateTime {
            field,
            first_offset_seconds,
            second_offset_seconds,
        } => RangeFieldError {
            field: time_field_name(field),
            reason: "AMBIGUOUS_LOCAL_DATETIME",
            allowed_offsets_seconds: Some([first_offset_seconds, second_offset_seconds]),
        },
        StatisticsTimeError::InvalidOffset(field) => RangeFieldError {
            field: time_field_name(field),
            reason: "INVALID_OFFSET",
            allowed_offsets_seconds: None,
        },
        StatisticsTimeError::FutureEnd => RangeFieldError {
            field: "end_local",
            reason: "FUTURE_END",
            allowed_offsets_seconds: None,
        },
        StatisticsTimeError::RangeTooLarge => RangeFieldError {
            field: "range",
            reason: "RANGE_TOO_LARGE",
            allowed_offsets_seconds: None,
        },
        StatisticsTimeError::InvalidBounds => RangeFieldError {
            field: "range",
            reason: "INVALID_BOUNDS",
            allowed_offsets_seconds: None,
        },
        StatisticsTimeError::InvalidTimezone => RangeFieldError {
            field: "timezone",
            reason: "INVALID_TIMEZONE",
            allowed_offsets_seconds: None,
        },
    }
}

fn invalid_range(error: StatisticsTimeError) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(serde_json::json!({
            "code": 1001,
            "message": "invalid statistics range",
            "fields": [range_field_error(error)],
        })),
    )
        .into_response()
}

fn configured_timezone(app_state: &AppState) -> Result<StatisticsTimezone, ManagerApiError> {
    StatisticsTimezone::from_server_config(app_state.timezone()).map_err(|_| {
        ManagerApiError::InternalServerError(Some("invalid configured statistics timezone".into()))
    })
}

fn operations_error(error: OperationsQueryError) -> Response {
    use crate::service::metrics::query_cache::StatisticsQueryCacheError;
    match error {
        OperationsQueryError::Invalid(message) => ManagerApiError::ParamInvalid(Some(message)).into_response(),
        OperationsQueryError::DefinitionConflict(definition) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"code":1260,"symbol":"STATISTICS_DEFINITION_CONFLICT","msg":"statistics definition changed; refresh the query context","definition":definition})),
        ).into_response(),
        OperationsQueryError::Cache(StatisticsQueryCacheError::Timeout) => ManagerApiError::DatabaseFatal(Some("statistics query timed out".into())).into_response(),
        OperationsQueryError::Cache(StatisticsQueryCacheError::Busy) => (
            StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({"code":1002,"message":"statistics query capacity exceeded"})),
        ).into_response(),
        OperationsQueryError::Cache(StatisticsQueryCacheError::Backend(message)) => ManagerApiError::DatabaseFatal(Some(message)).into_response(),
    }
}

async fn historical_options(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<OperationsOptionsInput>, JsonRejection>,
) -> Result<HttpResult<Value>, Response> {
    let Json(input) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!(
            "invalid historical statistics options body: {error}"
        )))
        .into_response()
    })?;
    let timezone = configured_timezone(&app_state).map_err(IntoResponse::into_response)?;
    let result = app_state
        .metrics()
        .operations_options(input, timezone, Utc::now().timestamp_millis().max(0))
        .await
        .map_err(operations_error)?;
    Ok(HttpResult::new((*result).clone()))
}

async fn resolve_range(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<ResolveRangeRequest>, JsonRejection>,
) -> Result<HttpResult<ResolveRangeResponse>, Response> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid statistics range body: {error}")))
            .into_response()
    })?;
    let timezone = configured_timezone(&app_state).map_err(IntoResponse::into_response)?;
    let snapshot_ms = Utc::now().timestamp_millis().max(0);
    let range = match payload {
        ResolveRangeRequest::Preset { preset } => {
            StatisticsRange::from_preset(preset, timezone, snapshot_ms)
        }
        ResolveRangeRequest::Custom {
            start_local,
            end_local,
            start_offset_seconds,
            end_offset_seconds,
        } => StatisticsRange::from_custom(
            timezone,
            &start_local,
            start_offset_seconds,
            &end_local,
            end_offset_seconds,
            snapshot_ms,
        ),
    }
    .map_err(invalid_range)?;
    let granularity = StatisticsGranularity::for_range(range);
    let point_count = plan_display_buckets(range, timezone, granularity)
        .map_err(|_| {
            ManagerApiError::ParamInvalid(Some(
                "statistics range exceeds 1,000 display points".into(),
            ))
            .into_response()
        })?
        .len();
    Ok(HttpResult::new(ResolveRangeResponse {
        timezone: timezone.name(),
        snapshot_ms,
        range,
        granularity,
        point_count,
    }))
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum HomeMoneyMetric {
    #[default]
    Valuation,
    Cost,
}

fn home_model_limit() -> i64 {
    5
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HomePageInput {
    #[serde(default = "home_model_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}
impl Default for HomePageInput {
    fn default() -> Self {
        Self {
            limit: home_model_limit(),
            offset: 0,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct HomeRequest {
    metric: HomeMoneyMetric,
    view: cyder_domain::statistics::operations::OperationsView,
    grouping: cyder_domain::statistics::operations::OperationsGrouping,
    model_page: HomePageInput,
    order: OperationsOrderInput,
    expected_definition: Option<OperationsDefinition>,
}
impl Default for HomeRequest {
    fn default() -> Self {
        Self {
            metric: HomeMoneyMetric::Valuation,
            view: Default::default(),
            grouping: Default::default(),
            model_page: HomePageInput::default(),
            order: Default::default(),
            expected_definition: None,
        }
    }
}

async fn home(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<HomeRequest>, JsonRejection>,
) -> Result<HttpResult<Value>, Response> {
    let Json(input) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid statistics home body: {error}")))
            .into_response()
    })?;
    let timezone = configured_timezone(&app_state).map_err(IntoResponse::into_response)?;
    let input = OperationsUsageInput {
        preset: Some(StatisticsPreset::Today),
        view: input.view,
        grouping: input.grouping,
        metric: match input.metric {
            HomeMoneyMetric::Valuation => {
                cyder_domain::statistics::operations::OperationsMoneyMetric::Valuation
            }
            HomeMoneyMetric::Cost => {
                cyder_domain::statistics::operations::OperationsMoneyMetric::Cost
            }
        },
        model_page: OperationsPageInput {
            limit: input.model_page.limit,
            offset: input.model_page.offset,
        },
        order: input.order,
        expected_definition: input.expected_definition,
        ..Default::default()
    };
    let value = app_state
        .metrics()
        .operations_page(input, timezone, Utc::now().timestamp_millis().max(0))
        .await
        .map_err(operations_error)?;
    Ok(HttpResult::new((*value).clone()))
}
async fn usage(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<OperationsUsageInput>, JsonRejection>,
) -> Result<HttpResult<Value>, Response> {
    let Json(input) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid statistics usage body: {error}")))
            .into_response()
    })?;
    let timezone = configured_timezone(&app_state).map_err(IntoResponse::into_response)?;
    let value = app_state
        .metrics()
        .operations_page(input, timezone, Utc::now().timestamp_millis().max(0))
        .await
        .map_err(operations_error)?;
    Ok(HttpResult::new((*value).clone()))
}

pub(super) fn create_statistics_router() -> StateRouter {
    create_state_router().nest(
        "/statistics",
        create_state_router()
            .route("/context", get(context))
            .route("/options", post(historical_options))
            .route("/resolve-range", post(resolve_range))
            .route("/home", post(home))
            .route("/usage", post(usage))
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::ClientIdentityConfig, ingress::client_identity::ClientIdentityResolver,
        service::app_state::create_test_app_state,
    };
    use axum::{
        body::{Body, to_bytes},
        extract::ConnectInfo,
        http::{Method, Request, header},
    };
    use cyder_database::{TestDatabase, statistics::StatisticsRepository};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    fn upgrade_to_user_schema(database: &TestDatabase) {
        drop(
            cyder_database::startup::StartupDatabaseConnection::establish(
                database.database_url(),
                std::time::Duration::from_secs(5),
            )
            .expect("statistics fixture should migrate to User Schema"),
        );
        database.refresh_statistics_schema_boundary();
    }

    async fn send_direct(
        app_state: &Arc<AppState>,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        let body = if let Some(body) = body {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&body).unwrap())
        } else {
            Body::empty()
        };
        let response = create_statistics_router()
            .with_state(Arc::clone(app_state))
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
    }

    #[test]
    fn range_error_reports_dst_field_and_both_offsets() {
        let error = range_field_error(StatisticsTimeError::AmbiguousLocalDateTime {
            field: TimeField::End,
            first_offset_seconds: -14_400,
            second_offset_seconds: -18_000,
        });
        assert_eq!(error.field, "end_local");
        assert_eq!(error.reason, "AMBIGUOUS_LOCAL_DATETIME");
        assert_eq!(error.allowed_offsets_seconds, Some([-14_400, -18_000]));
    }

    #[test]
    fn range_payload_rejects_unknown_fields_and_uses_explicit_kind() {
        assert!(
            serde_json::from_str::<ResolveRangeRequest>(
                r#"{"kind":"PRESET","preset":"TODAY","timezone":"UTC"}"#
            )
            .is_err()
        );
        assert!(serde_json::from_str::<ResolveRangeRequest>(r#"{"kind":"CUSTOM","start_local":"2024-01-01T00:00:00","end_local":"2024-01-02T00:00:00"}"#).is_ok());
        assert!(serde_json::from_str::<ResolveRangeRequest>(r#"{"kind":"TODAY"}"#).is_err());
    }

    #[tokio::test]
    async fn context_and_range_http_use_bounded_authoritative_contracts() {
        let database = TestDatabase::new_sqlite_default("statistics-context-http.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let (status, context) =
            send_direct(&app_state, Method::GET, "/statistics/context", None).await;
        assert_eq!(status, StatusCode::OK, "{context}");
        assert_eq!(context["data"]["timezone"], "UTC");
        assert_eq!(context["data"]["max_range_days"], MAX_STATISTICS_RANGE_DAYS);
        assert_eq!(
            context["data"]["operations_definition"],
            json!({"statistics_epoch":3,"quality_version":1,"histogram_version":1})
        );
        assert!(context["data"].get("options").is_none());
        let (status, _) = send_direct(
            &app_state,
            Method::GET,
            "/statistics/context?unknown=1",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, resolved) = send_direct(
            &app_state,
            Method::POST,
            "/statistics/resolve-range",
            Some(json!({"kind":"PRESET","preset":"TODAY"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{resolved}");
        assert_eq!(resolved["data"]["timezone"], "UTC");
        assert_eq!(resolved["data"]["granularity"], "FIVE_MINUTE");
        assert!(
            resolved["data"]["range"]["start_ms"].as_i64().unwrap()
                < resolved["data"]["range"]["end_ms"].as_i64().unwrap()
        );
        let (status, invalid) = send_direct(
            &app_state,
            Method::POST,
            "/statistics/resolve-range",
            Some(json!({"kind":"CUSTOM","start_local":"bad","end_local":"2026-01-01T00:00:00"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");
        assert_eq!(invalid["fields"][0]["field"], "start_local");
        assert_eq!(invalid["fields"][0]["reason"], "INVALID_LOCAL_DATETIME");
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn home_and_usage_http_return_one_exact_snapshot_and_reject_invalid_scope() {
        let database = TestDatabase::new_sqlite_default("statistics-pages-http.sqlite").await;
        upgrade_to_user_schema(&database);
        let app_state = create_test_app_state(database.clone()).await;
        for path in ["/statistics/home", "/statistics/usage"] {
            let (status, result) = send_direct(
                &app_state,
                Method::POST,
                path,
                Some(json!({"metric":"COST"})),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{result}");
            let data = &result["data"];
            assert_eq!(data["view"], "REQUEST");
            assert_eq!(data["metric"], "COST");
            assert_eq!(data["current"]["totals"]["requests"]["total"], 0);
            assert_eq!(
                data["current"]["totals"]["tokens"]["total_known_lower_bound"],
                "0"
            );
            assert_eq!(
                data["current"]["totals"]["quality"]["ttft"]["valid_samples"],
                0
            );
            assert!(data["current"]["totals"]["quality"]["ttft"]["p99"].is_null());
            assert_eq!(data["current"]["projection"]["mode"], "BUILDING");
            assert!(data["current"]["projection"]["data_updated_at"].is_null());
            assert!(
                data["current"]["trend"].as_array().unwrap().len()
                    + data["previous"]["trend"].as_array().unwrap().len()
                    <= 1000
            );
            assert!(
                data.get("request").is_none() && data.get("ranks").is_none(),
                "retired page DTO must not remain"
            );
        }
        let end = Utc::now().timestamp_millis() - 60_000;
        let range = json!({"start_ms":end-600_000,"end_ms":end});
        let (status,result)=send_direct(&app_state,Method::POST,"/statistics/usage",Some(json!({"range":range,"metric":"WALLET_DEBIT","filters":{"api_key_id":"9223372036854775807"}}))).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(result["data"]["current"]["totals"]["wallet"].is_object());
        for (path, body) in [
            ("/statistics/home", json!({"metric":"WALLET_DEBIT"})),
            ("/statistics/home", json!({"range":range})),
            (
                "/statistics/usage",
                json!({"range":range,"status":"SUCCESS"}),
            ),
            (
                "/statistics/usage",
                json!({"range":range,"client_timezone":"UTC"}),
            ),
            (
                "/statistics/usage",
                json!({"range":range,"view":"COMPONENT","metric":"WALLET_DEBIT"}),
            ),
            (
                "/statistics/usage",
                json!({"range":range,"filters":{"wallet":"DEBIT"}}),
            ),
            (
                "/statistics/usage",
                json!({"range":range,"filters":{"api_key_id":0}}),
            ),
        ] {
            let (status, result) = send_direct(&app_state, Method::POST, path, Some(body)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {result}");
        }
        database.runtime().close_and_drain().await;
    }

    async fn verify_usage_http_against_retained_facts(database: &TestDatabase) {
        let mut fixture =
            include_str!("../../../crates/database/tests/fixtures/r102_query_v2.sql").to_owned();
        // The legacy QueryV2 fixture used one-byte digest placeholders. The
        // operations source boundary requires actual 32-byte digest encodings.
        for byte in ["01", "02", "03", "11", "12", "13", "21", "22", "31", "32"] {
            fixture = fixture.replace(&format!("X'{byte}'"), &format!("X'{}'", byte.repeat(32)));
        }
        fixture = fixture.replace("PROVIDER_OMITTED", "NOT_OBSERVED");
        let fixture = if database.database_url().starts_with("postgres") {
            fixture.replace("X'", "'\\x")
        } else {
            fixture
        };
        database.execute_batch(fixture).await.unwrap();
        database.execute_batch("INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at) VALUES(500,50,'USD','OPEN',0,1,1); INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES(500,0,0,0,0,1);").await.unwrap();
        upgrade_to_user_schema(database);
        for id in [1001, 1002, 1003] {
            StatisticsRepository::ingest_request_participation(database, id, 130_000 + id)
                .await
                .unwrap();
            StatisticsRepository::ingest_usage(database, id, 130_000 + id)
                .await
                .unwrap();
        }
        for id in [1001, 1002] {
            StatisticsRepository::ingest_money_source(
                database,
                id,
                cyder_database::statistics::StatisticsMoneyKind::Valuation,
                131_000 + id,
            )
            .await
            .unwrap();
        }
        let usd = "INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind) VALUES (1001,2,'PARTIAL',100,X'41',X'51','BACKFILL',132001,'VALUATION'),(1002,2,'COMPLETE',200,X'42',X'52','BACKFILL',132002,'VALUATION'); INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos,missing_reason,amount_kind) VALUES (1001,0,'USD',100,100,NULL,'VALUATION'),(1001,1,'EUR',NULL,NULL,'AMOUNT_UNKNOWN','VALUATION'),(1002,0,'EUR',200,200,NULL,'VALUATION');";
        let mut usd = usd.to_owned();
        for byte in ["41", "51", "42", "52"] {
            usd = usd.replace(&format!("X'{byte}'"), &format!("X'{}'", byte.repeat(32)));
        }
        database
            .execute_batch(if database.database_url().starts_with("postgres") {
                usd.replace("X'", "'\\x")
            } else {
                usd.to_owned()
            })
            .await
            .unwrap();
        for id in [1001, 1002] {
            StatisticsRepository::ingest_money_usd(
                database,
                id,
                cyder_database::statistics::StatisticsMoneyKind::Valuation,
                133_000 + id,
            )
            .await
            .unwrap();
        }

        use cyder_domain::statistics::operations::*;
        let app_state = create_test_app_state(database.clone()).await;
        assert_eq!(app_state.metrics().tick_statistics_worker().await.failed, 0);
        let sources = StatisticsRepository::prepare_operations_projection_batch(
            database,
            vec![1001, 1002, 1003],
        )
        .await
        .unwrap();
        let user_id = sources
            .iter()
            .find_map(|s| s.request.dimensions().user.as_ref().map(|u| u.id))
            .unwrap();
        for view in [OperationsView::Request, OperationsView::Component] {
            for grouping in [OperationsGrouping::Physical, OperationsGrouping::Logical] {
                for filters in [
                    OperationsFilters::default(),
                    OperationsFilters {
                        user_id: Some(user_id),
                        api_key_id: Some(50),
                        ..Default::default()
                    },
                    OperationsFilters {
                        physical_model_id: Some(10),
                        provider_id: Some(1),
                        ..Default::default()
                    },
                    OperationsFilters {
                        primary_model_id: Some(10),
                        physical_model_id: Some(20),
                        ..Default::default()
                    },
                ] {
                    let selected = OperationsSelection {
                        view,
                        grouping,
                        money_metric: OperationsMoneyMetric::Valuation,
                        filters,
                    };
                    let contributions = sources
                        .iter()
                        .map(|s| s.contribution(selected).unwrap())
                        .collect::<Vec<_>>();
                    let count = contributions
                        .iter()
                        .map(|c| c.total.request.counts.total().unwrap())
                        .sum::<u64>();
                    let tokens = contributions
                        .iter()
                        .map(|c| c.total.usage.tokens.total_known_lower_bound().unwrap())
                        .sum::<u128>();
                    let usd = contributions
                        .iter()
                        .map(|c| c.total.money.valuation.known_usd_picos)
                        .sum::<i128>();
                    let payload = json!({"range":{"start_ms":0,"end_ms":300_000},"view":view,"grouping":grouping,"filters":filters});
                    let (status, result) = send_direct(
                        &app_state,
                        Method::POST,
                        "/statistics/usage",
                        Some(payload.clone()),
                    )
                    .await;
                    assert_eq!(status, StatusCode::OK, "{result}");
                    let totals = &result["data"]["current"]["totals"];
                    assert_eq!(totals["requests"]["total"], count, "{selected:?}");
                    assert_eq!(
                        totals["tokens"]["total_known_lower_bound"],
                        tokens.to_string()
                    );
                    assert_eq!(totals["valuation"]["known_usd_picos"], usd.to_string());
                    let trend = &result["data"]["current"]["trend"];
                    assert_eq!(trend.as_array().unwrap().len(), 1);
                    assert_eq!(trend[0]["totals"], *totals);
                    assert_eq!(
                        totals["quality"]["ttft"]["sum_ms"], "0",
                        "retained entry-relative first_token is not a dispatch-relative TTFT"
                    );
                    if view == OperationsView::Component {
                        assert!(totals["wallet"].is_null());
                    }
                    let mut cost = payload;
                    cost["metric"] = json!("COST");
                    let (status, cost) =
                        send_direct(&app_state, Method::POST, "/statistics/usage", Some(cost))
                            .await;
                    assert_eq!(status, StatusCode::OK, "{cost}");
                    assert_eq!(
                        cost["data"]["current"]["totals"], *totals,
                        "selected amount metric does not change source totals"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn sqlite_usage_http_filters_and_metrics_keep_one_snapshot() {
        let database = TestDatabase::new_sqlite_default("statistics-usage-http.sqlite").await;
        verify_usage_http_against_retained_facts(&database).await;
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    #[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
    async fn postgres17_usage_http_filters_and_metrics_keep_one_snapshot() {
        let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            "cyder_home_usage_accounting_test",
            "postgres",
        );
        let database = TestDatabase::new_postgres(&url).await;
        verify_usage_http_against_retained_facts(&database).await;
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn statistics_manager_route_requires_current_admin_access() {
        let database = TestDatabase::new_sqlite_default("statistics-manager-auth.sqlite").await;
        upgrade_to_user_schema(&database);
        let app_state = create_test_app_state(database.clone()).await;
        let tokens = app_state
            .auth()
            .bootstrap_admin("statistics manager password")
            .await
            .unwrap();
        for (method, uri, body) in [
            (Method::GET, "/api/admin/statistics/context", None),
            (
                Method::POST,
                "/api/admin/statistics/resolve-range",
                Some(json!({"kind":"PRESET","preset":"TODAY"})),
            ),
            (Method::POST, "/api/admin/statistics/home", Some(json!({}))),
            (
                Method::POST,
                "/api/admin/statistics/options",
                Some(json!({})),
            ),
            (
                Method::POST,
                "/api/admin/statistics/usage",
                Some(json!({"range":{"start_ms":0,"end_ms":300_000}})),
            ),
        ] {
            for (token, expected) in [
                (None, StatusCode::UNAUTHORIZED),
                (Some(tokens.access_token.as_str()), StatusCode::OK),
            ] {
                let mut builder = Request::builder().method(method.clone()).uri(uri);
                if let Some(token) = token {
                    builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
                }
                let body = if let Some(body) = &body {
                    builder = builder.header(header::CONTENT_TYPE, "application/json");
                    Body::from(serde_json::to_vec(body).unwrap())
                } else {
                    Body::empty()
                };
                let mut request = builder.body(body).unwrap();
                request
                    .extensions_mut()
                    .insert(ConnectInfo(std::net::SocketAddr::from((
                        [127, 0, 0, 1],
                        31_300,
                    ))));
                let response = crate::controller::create_application_router(
                    Arc::clone(&app_state),
                    Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
                )
                .with_state(Arc::clone(&app_state))
                .oneshot(request)
                .await
                .unwrap();
                assert_eq!(response.status(), expected, "{uri}");
                assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            }
        }
        database.runtime().close_and_drain().await;
    }
}
