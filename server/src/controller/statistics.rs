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
use cyder_database::statistics::{
    StatisticsBucketRange, StatisticsEntityKind as DbStatisticsEntityKind, StatisticsOptionsPage,
    StatisticsRepository,
};
use cyder_domain::statistics::{
    CostFilter, MAX_STATISTICS_POINTS, MAX_STATISTICS_RANGE_DAYS, MoneyMetric, StatisticsFilters,
    StatisticsGranularity, StatisticsPreset, StatisticsRange, StatisticsTimeError,
    StatisticsTimezone, TimeField, WalletFilter,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    controller::ManagerApiError,
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        metrics::statistics::plan_display_buckets,
    },
    utils::HttpResult,
};

mod response;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ContextQuery {
    entity_kind: Option<ManagerStatisticsEntityKind>,
    search: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum ManagerStatisticsEntityKind {
    Provider,
    Model,
    User,
}

impl From<ManagerStatisticsEntityKind> for DbStatisticsEntityKind {
    fn from(value: ManagerStatisticsEntityKind) -> Self {
        match value {
            ManagerStatisticsEntityKind::Provider => Self::Provider,
            ManagerStatisticsEntityKind::Model => Self::Model,
            ManagerStatisticsEntityKind::User => Self::User,
        }
    }
}

#[derive(Debug, Serialize)]
struct ContextResponse {
    timezone: &'static str,
    server_time_ms: i64,
    max_range_days: i64,
    max_points: usize,
    presets: [StatisticsPreset; 7],
    granularities: [StatisticsGranularity; 4],
    entity_kind: ManagerStatisticsEntityKind,
    options: StatisticsOptionsPage,
}

async fn context(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Query<ContextQuery>, QueryRejection>,
) -> Result<HttpResult<ContextResponse>, ManagerApiError> {
    let Query(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid statistics context query: {error}")))
    })?;
    let timezone = configured_timezone(&app_state)?;
    let entity_kind = payload
        .entity_kind
        .unwrap_or(ManagerStatisticsEntityKind::Provider);
    let options = StatisticsRepository::entity_options(
        app_state.metrics().database(),
        entity_kind.into(),
        payload.search.unwrap_or_default(),
        payload.offset.unwrap_or(0),
        payload.limit.unwrap_or(50),
    )
    .await?;
    Ok(HttpResult::new(ContextResponse {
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
        entity_kind,
        options,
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

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum HomeMoneyMetric {
    #[default]
    Valuation,
    Cost,
}

impl HomeMoneyMetric {
    fn metric(self) -> MoneyMetric {
        match self {
            Self::Valuation => MoneyMetric::Valuation,
            Self::Cost => MoneyMetric::Cost,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Valuation => "VALUATION",
            Self::Cost => "COST",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum UsageMoneyMetric {
    #[default]
    Valuation,
    Cost,
    WalletDebit,
}

impl UsageMoneyMetric {
    fn metric(self) -> MoneyMetric {
        match self {
            Self::Valuation => MoneyMetric::Valuation,
            Self::Cost => MoneyMetric::Cost,
            Self::WalletDebit => MoneyMetric::WalletDebit,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Valuation => "VALUATION",
            Self::Cost => "COST",
            Self::WalletDebit => "WALLET_DEBIT",
        }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct HomeRequest {
    metric: HomeMoneyMetric,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UsageRequest {
    range: StatisticsRange,
    #[serde(default)]
    filters: ManagerStatisticsFilters,
    #[serde(default)]
    metric: UsageMoneyMetric,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ManagerStatisticsFilters {
    provider_id: Option<i64>,
    model_id: Option<i64>,
    user_id: Option<i64>,
    protocol: Option<cyder_domain::enums::DownstreamProtocol>,
    operation: Option<cyder_domain::enums::RequestOperation>,
    wallet: WalletFilter,
    cost: CostFilter,
}

impl From<ManagerStatisticsFilters> for StatisticsFilters {
    fn from(value: ManagerStatisticsFilters) -> Self {
        Self {
            provider_id: value.provider_id,
            model_id: value.model_id,
            user_id: value.user_id,
            api_key_id: None,
            protocol: value.protocol,
            operation: value.operation,
            wallet: value.wallet,
            cost: value.cost,
        }
    }
}

async fn query_page(
    app_state: Arc<AppState>,
    page: &'static str,
    timezone: StatisticsTimezone,
    snapshot_ms: i64,
    range: StatisticsRange,
    filters: StatisticsFilters,
    money_metric: MoneyMetric,
    metric_name: &'static str,
    rank_limit: usize,
    cache_key: String,
) -> Result<HttpResult<Value>, Response> {
    let granularity = if page == "HOME" {
        StatisticsGranularity::FiveMinute
    } else {
        StatisticsGranularity::for_range(range)
    };
    let buckets = plan_display_buckets(range, timezone, granularity)
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())).into_response())?;
    let bucket_ranges = buckets
        .iter()
        .map(|bucket| StatisticsBucketRange {
            start_ms: bucket.start_ms,
            end_ms: bucket.end_ms,
        })
        .collect();
    let metrics = Arc::clone(app_state.metrics());
    let cache_owner = Arc::clone(&metrics);
    let value = cache_owner
        .cached_statistics(cache_key, move || async move {
            let snapshot = StatisticsRepository::request_user_snapshot(
                metrics.database(),
                range.start_ms,
                range.end_ms,
                filters,
                money_metric,
                bucket_ranges,
                rank_limit,
            )
            .await
            .map_err(|error| error.to_string())?;
            response::page(
                page,
                timezone.name(),
                snapshot_ms,
                range,
                granularity,
                &buckets,
                metric_name,
                &snapshot,
            )
        })
        .await
        .map_err(|error| match error {
            crate::service::metrics::query_cache::StatisticsQueryCacheError::Timeout => {
                ManagerApiError::DatabaseFatal(Some("statistics query timed out".into()))
                    .into_response()
            }
            crate::service::metrics::query_cache::StatisticsQueryCacheError::Busy => (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({
                    "code": 1002,
                    "message": "statistics query capacity exceeded",
                })),
            )
                .into_response(),
            crate::service::metrics::query_cache::StatisticsQueryCacheError::Backend(message) => {
                ManagerApiError::DatabaseFatal(Some(message)).into_response()
            }
        })?;
    Ok(HttpResult::new((*value).clone()))
}

async fn home(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<HomeRequest>, JsonRejection>,
) -> Result<HttpResult<Value>, Response> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid statistics home body: {error}")))
            .into_response()
    })?;
    let timezone = configured_timezone(&app_state).map_err(IntoResponse::into_response)?;
    let snapshot_ms = Utc::now().timestamp_millis().max(0);
    let range = StatisticsRange::from_preset(StatisticsPreset::Today, timezone, snapshot_ms)
        .map_err(invalid_range)?;
    let cache_key = format!(
        "home:{}:{}:{}",
        timezone.name(),
        range.start_ms,
        payload.metric.name()
    );
    query_page(
        app_state,
        "HOME",
        timezone,
        snapshot_ms,
        range,
        StatisticsFilters::default(),
        payload.metric.metric(),
        payload.metric.name(),
        5,
        cache_key,
    )
    .await
}

async fn usage(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<UsageRequest>, JsonRejection>,
) -> Result<HttpResult<Value>, Response> {
    let Json(payload) = payload.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid statistics usage body: {error}")))
            .into_response()
    })?;
    let timezone = configured_timezone(&app_state).map_err(IntoResponse::into_response)?;
    let snapshot_ms = Utc::now().timestamp_millis().max(0);
    let range = payload.range.validate(snapshot_ms).map_err(invalid_range)?;
    let filters = StatisticsFilters::from(payload.filters)
        .validate()
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())).into_response())?;
    let cache_key = format!(
        "usage:{}:{}:{}:{}:{}",
        timezone.name(),
        range.start_ms,
        range.end_ms,
        serde_json::to_string(&filters).expect("statistics filters serialize"),
        payload.metric.name(),
    );
    query_page(
        app_state,
        "USAGE",
        timezone,
        snapshot_ms,
        range,
        filters,
        payload.metric.metric(),
        payload.metric.name(),
        10,
        cache_key,
    )
    .await
}

pub(super) fn create_statistics_router() -> StateRouter {
    create_state_router().nest(
        "/statistics",
        create_state_router()
            .route("/context", get(context))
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
    use cyder_database::TestDatabase;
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
        let (status, context) = send_direct(
            &app_state,
            Method::GET,
            "/statistics/context?entity_kind=MODEL&limit=1",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{context}");
        assert_eq!(context["data"]["timezone"], "UTC");
        assert_eq!(context["data"]["max_range_days"], MAX_STATISTICS_RANGE_DAYS);
        assert_eq!(context["data"]["entity_kind"], "MODEL");
        assert_eq!(
            context["data"]["options"]["items"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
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
        let (status, home) = send_direct(
            &app_state,
            Method::POST,
            "/statistics/home",
            Some(json!({"metric":"COST"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{home}");
        assert_eq!(home["data"]["page"], "HOME");
        assert_eq!(home["data"]["money"]["metric"], "COST");
        assert_eq!(home["data"]["request"]["total_count"], 0);
        assert_eq!(home["data"]["token"]["total_known_lower_bound"], "0");
        assert_eq!(home["data"]["money"]["totals"]["known_usd_picos"], "0");
        assert_eq!(home["data"]["projection"]["mode"], "BUILDING");
        assert!(home["data"]["projection"]["data_updated_at"].is_null());
        assert!(home["data"]["trend"].as_array().unwrap().len() <= 288);
        assert_eq!(
            home["data"]["trend"].as_array().unwrap().len(),
            usize::try_from(
                (home["data"]["range"]["end_ms"].as_i64().unwrap()
                    - home["data"]["range"]["start_ms"].as_i64().unwrap()
                    + 299_999)
                    / 300_000
            )
            .unwrap()
        );

        let end_ms = Utc::now().timestamp_millis() - 60_000;
        let range = json!({"start_ms":end_ms - 600_000,"end_ms":end_ms});
        let (status, usage) = send_direct(
            &app_state,
            Method::POST,
            "/statistics/usage",
            Some(json!({"range":range,"metric":"WALLET_DEBIT","filters":{"wallet":"DEBIT"}})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{usage}");
        assert_eq!(usage["data"]["page"], "USAGE");
        assert_eq!(usage["data"]["money"]["metric"], "WALLET_DEBIT");
        assert_eq!(usage["data"]["granularity"], "FIVE_MINUTE");
        assert_eq!(usage["data"]["request"]["total_count"], 0);
        assert_eq!(usage["data"]["ranks"]["money"]["user"], json!([]));
        assert_eq!(
            usage["data"]["trend"].as_array().unwrap().len(),
            usage["data"]["trend"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|point| point["request"]["total_count"] == 0)
                .count()
        );

        for (path, body) in [
            ("/statistics/home", json!({"metric":"WALLET_DEBIT"})),
            ("/statistics/home", json!({"client_timezone":"UTC"})),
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
                json!({"range":range,"filters":{"provider_id":1,"model_id":2}}),
            ),
            (
                "/statistics/usage",
                json!({"range":range,"filters":{"api_key_id":0}}),
            ),
        ] {
            let (status, response) = send_direct(&app_state, Method::POST, path, Some(body)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {response}");
        }
        database.runtime().close_and_drain().await;
    }

    async fn verify_usage_http_against_retained_facts(database: &TestDatabase) {
        let fixture = include_str!("../../../crates/database/tests/fixtures/r102_query_v2.sql");
        let fixture = if database.database_url().starts_with("postgres") {
            fixture.replace("X'", "'\\x")
        } else {
            fixture.to_owned()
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

        let app_state = create_test_app_state(database.clone()).await;
        let (status, context) = send_direct(
            &app_state,
            Method::GET,
            "/statistics/context?entity_kind=MODEL&limit=100",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{context}");
        assert!(
            context["data"]["options"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|model| model["provider_id"] == 1)
        );
        let (status, users) = send_direct(
            &app_state,
            Method::GET,
            "/statistics/context?entity_kind=USER&limit=100",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{users}");
        assert_eq!(
            users["data"]["options"]["items"].as_array().unwrap().len(),
            1
        );
        assert_eq!(users["data"]["options"]["items"][0]["name"], "operator-key");
        let (status, _) = send_direct(
            &app_state,
            Method::GET,
            "/statistics/context?entity_kind=API_KEY",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let range = json!({"start_ms":0,"end_ms":300_000});
        let (status, all) = send_direct(
            &app_state,
            Method::POST,
            "/statistics/usage",
            Some(json!({"range":range,"metric":"VALUATION"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{all}");
        assert_eq!(all["data"]["request"]["total_count"], 3);
        assert_eq!(all["data"]["token"]["total_known_lower_bound"], "10");
        assert_eq!(all["data"]["money"]["totals"]["known_usd_picos"], "300");
        assert_eq!(all["data"]["resources"]["users"], 1);
        assert_eq!(all["data"]["resources"]["enabled_users"], 1);
        assert_eq!(all["data"]["trend"][0]["request"], all["data"]["request"]);
        assert_eq!(all["data"]["trend"][0]["token"], all["data"]["token"]);
        assert_eq!(
            all["data"]["trend"][0]["money"],
            all["data"]["money"]["totals"]
        );
        assert_eq!(
            all["data"]["ranks"]["request"]["user_count"][0]["request"]["total_count"],
            3
        );
        let user_id = users["data"]["options"]["items"][0]["id"].as_i64().unwrap();
        let (status, user_usage) = send_direct(
            &app_state,
            Method::POST,
            "/statistics/usage",
            Some(json!({"range":range,"metric":"VALUATION","filters":{"user_id":user_id}})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{user_usage}");
        assert_eq!(user_usage["data"]["request"]["total_count"], 3);
        let (status, _) = send_direct(
            &app_state,
            Method::POST,
            "/statistics/usage",
            Some(json!({"range":range,"filters":{"api_key_id":50}})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let records = app_state
            .admin()
            .request_record
            .list(
                crate::service::admin::request_record::RequestRecordListInput {
                    page: Some(1),
                    page_size: Some(50),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let records = serde_json::to_value(records).unwrap();
        assert_eq!(records["items"].as_array().unwrap().len(), 3);
        assert!(
            records["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["user_id"] == user_id && item["user_name"] == "operator-key")
        );
        assert_eq!(
            all["data"]["ranks"]["money"]["combination"][0]["stable_id"],
            20
        );
        assert_eq!(
            all["data"]["ranks"]["money"]["combination"][0]["coverage"]["known_usd_picos"],
            "200"
        );
        assert!(
            all["data"]["ranks"]["money"]["combination"][0]["coverage"]["unknown_amount_count"]
                .as_u64()
                .unwrap()
                > 0
        );

        let (status, model) = send_direct(
            &app_state,
            Method::POST,
            "/statistics/usage",
            Some(json!({"range":range,"metric":"VALUATION","filters":{"model_id":10}})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{model}");
        assert_eq!(model["data"]["request"]["total_count"], 1);
        assert_eq!(model["data"]["money"]["totals"]["known_usd_picos"], "100");
        assert_eq!(
            model["data"]["snapshot_revision"],
            all["data"]["snapshot_revision"]
        );

        let (status, cost) = send_direct(
            &app_state,
            Method::POST,
            "/statistics/usage",
            Some(json!({"range":range,"metric":"COST"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{cost}");
        assert_eq!(cost["data"]["request"], all["data"]["request"]);
        assert_eq!(cost["data"]["token"], all["data"]["token"]);
        assert_eq!(cost["data"]["money"]["totals"]["known_usd_picos"], "0");
        assert_eq!(cost["data"]["ranks"]["money"]["combination"], json!([]));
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
