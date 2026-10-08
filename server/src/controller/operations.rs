use crate::{
    controller::ManagerApiError,
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        operation_audit::VerifiedOperationActor,
        operations::{
            events::{EventCommand, OperationsEventsError},
            management::{self, AdmissionView, DeliveryView, EventView, OperationsPage},
            settings::{
                NotificationSettingsUpdate, NotificationSettingsView, OperationsSettingsError,
            },
        },
    },
    utils::HttpResult,
};
use axum::{
    Json,
    extract::{
        Extension, Path, Query, State,
        rejection::{JsonRejection, QueryRejection},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use cyder_database::operations::{
    OperationsDeliveryQuery, OperationsEventQuery, StoredOperationsEvent,
};
use cyder_domain::operations::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;

enum ApiError {
    Native(ManagerApiError),
    Conflict,
    Unavailable,
    Unknown,
    NotAdmitted(TestReceipt),
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, symbol, data) = match self {
            Self::Native(error) => return error.into_response(),
            Self::Conflict => (
                StatusCode::CONFLICT,
                1750,
                "OPERATIONS_REVISION_CONFLICT",
                serde_json::Value::Null,
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1751,
                "OPERATIONS_UNAVAILABLE",
                serde_json::Value::Null,
            ),
            Self::Unknown => (
                StatusCode::SERVICE_UNAVAILABLE,
                1752,
                "OPERATIONS_WRITE_RESULT_UNKNOWN",
                serde_json::Value::Null,
            ),
            Self::NotAdmitted(receipt) => (
                StatusCode::CONFLICT,
                1753,
                "NOTIFICATION_NOT_ADMITTED",
                json!(receipt),
            ),
        };
        (
            status,
            Json(json!({"code":code,"symbol":symbol,"data":data})),
        )
            .into_response()
    }
}
impl From<OperationsSettingsError> for ApiError {
    fn from(error: OperationsSettingsError) -> Self {
        match error {
            OperationsSettingsError::Forbidden => Self::Native(ManagerApiError::Forbidden(None)),
            OperationsSettingsError::Conflict => Self::Conflict,
            OperationsSettingsError::InvalidInput
            | OperationsSettingsError::SecretUnavailable { .. } => {
                Self::Native(ManagerApiError::ParamInvalid(None))
            }
            OperationsSettingsError::UnknownWriteResult | OperationsSettingsError::Internal => {
                Self::Unknown
            }
            OperationsSettingsError::StorageUnavailable => Self::Unavailable,
        }
    }
}
impl From<OperationsEventsError> for ApiError {
    fn from(error: OperationsEventsError) -> Self {
        match error {
            OperationsEventsError::Forbidden => Self::Native(ManagerApiError::Forbidden(None)),
            OperationsEventsError::Conflict => Self::Conflict,
            OperationsEventsError::NotFound => Self::Native(ManagerApiError::NotFound(None)),
            OperationsEventsError::InvalidInput => {
                Self::Native(ManagerApiError::ParamInvalid(None))
            }
            OperationsEventsError::UnknownWriteResult | OperationsEventsError::Internal => {
                Self::Unknown
            }
            OperationsEventsError::StorageUnavailable => Self::Unavailable,
        }
    }
}
fn invalid() -> ApiError {
    ApiError::Native(ManagerApiError::ParamInvalid(None))
}
fn id(value: &str) -> Result<i64, ApiError> {
    value
        .parse::<i64>()
        .ok()
        .filter(|v| *v > 0 && v.to_string() == value)
        .ok_or_else(invalid)
}
fn page(
    cursor: Option<&str>,
    limit: Option<usize>,
) -> Result<(Option<(i64, i64)>, usize), ApiError> {
    let limit = limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(invalid());
    }
    let before = cursor
        .map(|value| {
            if value.len() > 40 {
                return Err(invalid());
            }
            let (at, key) = value.split_once(':').ok_or_else(invalid)?;
            let at = at
                .parse::<i64>()
                .ok()
                .filter(|v| *v >= 0 && v.to_string() == at)
                .ok_or_else(invalid)?;
            Ok((at, id(key)?))
        })
        .transpose()?;
    Ok((before, limit))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventQuery {
    cursor: Option<String>,
    limit: Option<usize>,
    lifecycle: Option<EventLifecycle>,
    rule: Option<RuleKind>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeliveryQuery {
    cursor: Option<String>,
    limit: Option<usize>,
    event_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TestInput {
    expected_revision: SettingsRevision,
    request_id: String,
}
#[derive(Serialize)]
struct TestReceipt {
    request_id: String,
    settings_revision: i64,
    replayed: bool,
    admissions: Vec<AdmissionView>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SilenceInput {
    expected_revision: i64,
    until_ms: i64,
    reason: OperationsReason,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UnsilenceInput {
    expected_revision: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResendInput {
    expected_revision: i64,
    reason: OperationsReason,
}
#[derive(Serialize)]
struct CommandReceipt {
    event: EventView,
    sequence: Option<String>,
    admissions: Vec<AdmissionView>,
}
async fn settings(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
) -> Result<HttpResult<NotificationSettingsView>, ApiError> {
    Ok(HttpResult::new(
        state.operations_settings().get(&actor).await?,
    ))
}
async fn update(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    input: Result<Json<NotificationSettingsUpdate>, JsonRejection>,
) -> Result<HttpResult<NotificationSettingsView>, ApiError> {
    Ok(HttpResult::new(
        state
            .operations_settings()
            .save(&actor, input.map_err(|_| invalid())?.0)
            .await?,
    ))
}
async fn test(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    input: Result<Json<TestInput>, JsonRejection>,
) -> Result<HttpResult<TestReceipt>, ApiError> {
    let Json(input) = input.map_err(|_| invalid())?;
    let request_id = NotificationSequence::new(id(&input.request_id)?).map_err(|_| invalid())?;
    let receipt = state
        .operations_settings()
        .test(&actor, input.expected_revision, request_id)
        .await?;
    let queued = receipt
        .admissions
        .iter()
        .any(|(_, d)| *d == cyder_database::operations::AdmissionDecision::Queued);
    let receipt = TestReceipt {
        request_id: input.request_id,
        settings_revision: input.expected_revision.get(),
        replayed: receipt.replayed,
        admissions: receipt.admissions.into_iter().map(Into::into).collect(),
    };
    if !queued {
        return Err(ApiError::NotAdmitted(receipt));
    }
    Ok(HttpResult::new(receipt))
}
async fn events(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    query: Result<Query<EventQuery>, QueryRejection>,
) -> Result<HttpResult<OperationsPage<EventView>>, ApiError> {
    let Query(q) = query.map_err(|_| invalid())?;
    let (before, limit) = page(q.cursor.as_deref(), q.limit)?;
    Ok(HttpResult::new(
        management::events(
            state.database(),
            &actor,
            OperationsEventQuery {
                before,
                limit,
                lifecycle: q.lifecycle,
                rule: q.rule,
            },
        )
        .await?,
    ))
}
async fn event(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(key): Path<String>,
) -> Result<HttpResult<EventView>, ApiError> {
    let key = EventId::new(id(&key)?).map_err(|_| invalid())?;
    Ok(HttpResult::new(
        management::event(state.database(), &actor, key).await?,
    ))
}
async fn deliveries(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    query: Result<Query<DeliveryQuery>, QueryRejection>,
) -> Result<HttpResult<OperationsPage<DeliveryView>>, ApiError> {
    let Query(q) = query.map_err(|_| invalid())?;
    let (before, limit) = page(q.cursor.as_deref(), q.limit)?;
    let event_id = q
        .event_id
        .as_deref()
        .map(|value| EventId::new(id(value)?).map_err(|_| invalid()))
        .transpose()?;
    Ok(HttpResult::new(
        management::deliveries(
            state.database(),
            &actor,
            OperationsDeliveryQuery {
                before,
                limit,
                event_id,
            },
        )
        .await?,
    ))
}
async fn delivery(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(key): Path<String>,
) -> Result<HttpResult<DeliveryView>, ApiError> {
    let key = NotificationId::new(id(&key)?).map_err(|_| invalid())?;
    Ok(HttpResult::new(
        management::delivery(state.database(), &actor, key).await?,
    ))
}
async fn command(
    state: &AppState,
    actor: &VerifiedOperationActor,
    input: EventCommand,
) -> Result<HttpResult<CommandReceipt>, ApiError> {
    let receipt = state.operations_events().command(actor, input).await?;
    Ok(HttpResult::new(CommandReceipt {
        event: StoredOperationsEvent {
            event: receipt.event,
            row_revision: receipt.row_revision,
        }
        .into(),
        sequence: receipt.sequence.map(|s| s.get().to_string()),
        admissions: receipt.admissions.into_iter().map(Into::into).collect(),
    }))
}
async fn silence(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(key): Path<String>,
    input: Result<Json<SilenceInput>, JsonRejection>,
) -> Result<HttpResult<CommandReceipt>, ApiError> {
    let Json(q) = input.map_err(|_| invalid())?;
    command(
        &state,
        &actor,
        EventCommand::Silence {
            event_id: EventId::new(id(&key)?).map_err(|_| invalid())?,
            expected_revision: q.expected_revision,
            until_ms: q.until_ms,
            reason: q.reason,
        },
    )
    .await
}
async fn unsilence(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(key): Path<String>,
    input: Result<Json<UnsilenceInput>, JsonRejection>,
) -> Result<HttpResult<CommandReceipt>, ApiError> {
    let Json(q) = input.map_err(|_| invalid())?;
    command(
        &state,
        &actor,
        EventCommand::Unsilence {
            event_id: EventId::new(id(&key)?).map_err(|_| invalid())?,
            expected_revision: q.expected_revision,
        },
    )
    .await
}
async fn resend(
    State(state): State<Arc<AppState>>,
    Extension(actor): Extension<VerifiedOperationActor>,
    Path(key): Path<String>,
    input: Result<Json<ResendInput>, JsonRejection>,
) -> Result<HttpResult<CommandReceipt>, ApiError> {
    let Json(q) = input.map_err(|_| invalid())?;
    command(
        &state,
        &actor,
        EventCommand::Resend {
            event_id: EventId::new(id(&key)?).map_err(|_| invalid())?,
            expected_revision: q.expected_revision,
            reason: q.reason,
        },
    )
    .await
}
pub(super) fn create_operations_router() -> StateRouter {
    create_state_router()
        .route("/operations/settings", get(settings).put(update))
        .route("/operations/settings/test", post(test))
        .route("/operations/events", get(events))
        .route("/operations/events/{id}", get(event))
        .route("/operations/events/{id}/silence", post(silence))
        .route("/operations/events/{id}/unsilence", post(unsilence))
        .route("/operations/events/{id}/resend", post(resend))
        .route("/operations/deliveries", get(deliveries))
        .route("/operations/deliveries/{id}", get(delivery))
        .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND })
}
