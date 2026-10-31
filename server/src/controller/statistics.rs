use crate::{
    controller::ManagerApiError,
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        metrics::{admin::*, admin_time::AdminTimeInput},
    },
    utils::HttpResult,
};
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
    StatisticsTimeError, StatisticsTimezone, TimeField,
    admin_time::{AdminStatisticsPreset, AdminStatisticsTimeError},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Default, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct ContextQuery {}
async fn context(
    State(app): State<Arc<AppState>>,
    payload: Result<Query<ContextQuery>, QueryRejection>,
) -> Result<HttpResult<Value>, ManagerApiError> {
    payload.map_err(|e| ManagerApiError::ParamInvalid(Some(e.to_string())))?;
    let timezone = configured_timezone(&app)?;
    Ok(HttpResult::new(
        json!({"definition":AdminStatisticsDefinition::CURRENT,"timezone":timezone.name(),"server_time_ms":Utc::now().timestamp_millis().max(0)/1000*1000,"max_range_days":1827,"max_points":1000,"presets":AdminStatisticsPreset::ALL,"granularities":["MINUTE","FIVE_MINUTE","HOUR","DAY","MONTH"],"model_page_sizes":[20,50,100]}),
    ))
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

fn configured_timezone(app: &AppState) -> Result<StatisticsTimezone, ManagerApiError> {
    StatisticsTimezone::from_server_config(app.timezone()).map_err(|_| {
        ManagerApiError::InternalServerError(Some("invalid configured statistics timezone".into()))
    })
}
fn statistics_error(error: AdminStatisticsError) -> Response {
    use crate::service::query_read::QueryReadError;
    match error {
        AdminStatisticsError::Invalid(message)=>ManagerApiError::ParamInvalid(Some(message)).into_response(),
        AdminStatisticsError::Time(AdminStatisticsTimeError::Time(error))=>(StatusCode::BAD_REQUEST,Json(json!({"code":1001,"message":"invalid statistics range","fields":[range_field_error(error)]}))).into_response(),
        AdminStatisticsError::Time(error)=>ManagerApiError::ParamInvalid(Some(error.to_string())).into_response(),
        AdminStatisticsError::DefinitionConflict(definition)=>(StatusCode::CONFLICT,Json(json!({"code":1260,"symbol":"STATISTICS_DEFINITION_CONFLICT","msg":"statistics definition changed; refresh the query context","definition":definition}))).into_response(),
        AdminStatisticsError::Read(QueryReadError::Timeout)=>ManagerApiError::DatabaseFatal(Some("statistics query timed out".into())).into_response(),
        AdminStatisticsError::Read(QueryReadError::Busy)=>(StatusCode::SERVICE_UNAVAILABLE,Json(json!({"code":1002,"message":"statistics query capacity exceeded"}))).into_response(),
        AdminStatisticsError::Read(QueryReadError::Backend(message))=>ManagerApiError::DatabaseFatal(Some(message)).into_response(),
    }
}
fn body<T>(value: Result<Json<T>, JsonRejection>) -> Result<T, Response> {
    value.map(|Json(value)| value).map_err(|e| {
        ManagerApiError::ParamInvalid(Some(format!("invalid statistics body: {e}"))).into_response()
    })
}
async fn resolve_range(
    State(app): State<Arc<AppState>>,
    payload: Result<Json<AdminTimeInput>, JsonRejection>,
) -> Result<HttpResult<Value>, Response> {
    let input = body(payload)?;
    let timezone = configured_timezone(&app).map_err(IntoResponse::into_response)?;
    let time = input
        .resolve(timezone, Utc::now().timestamp_millis().max(0))
        .map_err(|e| statistics_error(AdminStatisticsError::Time(e)))?;
    Ok(HttpResult::new(
        serde_json::to_value(time).expect("serializable time plan"),
    ))
}
async fn overview(
    State(app): State<Arc<AppState>>,
    payload: Result<Query<ContextQuery>, QueryRejection>,
) -> Result<HttpResult<Value>, Response> {
    payload.map_err(|e| ManagerApiError::ParamInvalid(Some(e.to_string())).into_response())?;
    app.metrics()
        .admin_statistics_overview()
        .await
        .map(|v| HttpResult::new((*v).clone()))
        .map_err(statistics_error)
}
async fn home(
    app: Arc<AppState>,
    payload: Result<Json<AdminHomeInput>, JsonRejection>,
    today: bool,
) -> Result<HttpResult<Value>, Response> {
    let input = body(payload)?;
    let timezone = configured_timezone(&app).map_err(IntoResponse::into_response)?;
    app.metrics()
        .admin_statistics_home(today, input, timezone, Utc::now().timestamp_millis().max(0))
        .await
        .map(|v| HttpResult::new((*v).clone()))
        .map_err(statistics_error)
}
async fn today(
    State(app): State<Arc<AppState>>,
    payload: Result<Json<AdminHomeInput>, JsonRejection>,
) -> Result<HttpResult<Value>, Response> {
    home(app, payload, true).await
}
async fn lifetime(
    State(app): State<Arc<AppState>>,
    payload: Result<Json<AdminHomeInput>, JsonRejection>,
) -> Result<HttpResult<Value>, Response> {
    home(app, payload, false).await
}
async fn facts(
    app: Arc<AppState>,
    payload: Result<Json<AdminFactsInput>, JsonRejection>,
    block: AdminBlock,
) -> Result<HttpResult<Value>, Response> {
    let input = body(payload)?;
    let timezone = configured_timezone(&app).map_err(IntoResponse::into_response)?;
    app.metrics()
        .admin_statistics_block(block, input, timezone, Utc::now().timestamp_millis().max(0))
        .await
        .map(|v| HttpResult::new((*v).clone()))
        .map_err(statistics_error)
}
macro_rules! fact_handler {
    ($name:ident,$block:ident) => {
        async fn $name(
            State(app): State<Arc<AppState>>,
            payload: Result<Json<AdminFactsInput>, JsonRejection>,
        ) -> Result<HttpResult<Value>, Response> {
            facts(app, payload, AdminBlock::$block).await
        }
    };
}
fact_handler!(current, Current);
fact_handler!(previous, Previous);
fact_handler!(models, Models);
fact_handler!(analysis, Analysis);
fact_handler!(options, Options);
pub(super) fn create_statistics_router() -> StateRouter {
    create_state_router().nest(
        "/statistics",
        create_state_router()
            .route("/context", get(context))
            .route("/resolve-range", post(resolve_range))
            .route("/overview", get(overview))
            .route("/today", post(today))
            .route("/lifetime", post(lifetime))
            .route("/current", post(current))
            .route("/previous", post(previous))
            .route("/models", post(models))
            .route("/analysis", post(analysis))
            .route("/options", post(options))
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}
#[cfg(test)]
mod tests;
