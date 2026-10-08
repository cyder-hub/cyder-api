//! Safe read projections shared by admin and manager. No destination address,
//! encrypted envelope, lease token, raw job, error body or tracker is exposed.
use super::events::OperationsEventsError;
use crate::service::operation_audit::VerifiedOperationActor;
use cyder_database::{operations::*, runtime::DatabaseRuntime};
use cyder_domain::{operations::*, user::UserOperation};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Serialize)]
pub(crate) struct OperationsPage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
}
#[derive(Debug, Serialize)]
pub(crate) struct EventView {
    pub id: String,
    pub row_revision: i64,
    pub version: i64,
    pub rule: RuleKind,
    pub scope: Value,
    pub lifecycle: EventLifecycle,
    pub observation: ObservationState,
    pub occurred_at_ms: i64,
    pub last_seen_ms: i64,
    pub terminal_at_ms: Option<i64>,
    pub occurrences: String,
    pub evidence: EventEvidence,
    pub silence: Option<EventSilence>,
    pub console_path: String,
}
impl From<StoredOperationsEvent> for EventView {
    fn from(stored: StoredOperationsEvent) -> Self {
        let e = stored.event;
        let scope = match e.key().scope {
            EventScope::Service {
                provider_id,
                channel_api,
                operation,
                response_mode,
            } => {
                json!({"type":"SERVICE","provider_id":provider_id.to_string(),"channel_api":channel_api,"operation":operation,"response_mode":response_mode})
            }
            EventScope::Credential { credential_id } => {
                json!({"type":"CREDENTIAL","credential_id":credential_id.to_string()})
            }
            EventScope::Owner { owner } => json!({"type":"OWNER","owner":owner}),
            EventScope::CostGap { category } => json!({"type":"COST_GAP","category":category}),
        };
        Self {
            id: e.id().get().to_string(),
            row_revision: stored.row_revision,
            version: e.version().get(),
            rule: e.key().rule,
            scope,
            lifecycle: e.lifecycle(),
            observation: e.observation(),
            occurred_at_ms: e.occurred_at_ms(),
            last_seen_ms: e.last_seen_ms(),
            terminal_at_ms: e.terminal_at_ms(),
            occurrences: e.occurrences().to_string(),
            evidence: e.evidence().clone(),
            silence: e.silence_state(),
            console_path: e.console_path(),
        }
    }
}
#[derive(Debug, Serialize)]
pub(crate) struct AdmissionView {
    pub notification_id: String,
    pub queued: bool,
    pub reason: Option<SuppressionReason>,
}
impl From<(NotificationId, AdmissionDecision)> for AdmissionView {
    fn from((id, decision): (NotificationId, AdmissionDecision)) -> Self {
        Self {
            notification_id: id.get().to_string(),
            queued: decision == AdmissionDecision::Queued,
            reason: match decision {
                AdmissionDecision::Suppressed(reason) => Some(reason),
                _ => None,
            },
        }
    }
}
#[derive(Debug, Serialize)]
pub(crate) struct AttemptView {
    pub id: String,
    pub attempt_number: u8,
    pub started_at_ms: i64,
    pub finished_at_ms: Option<i64>,
    pub result: Option<DeliveryResult>,
}
#[derive(Debug, Serialize)]
pub(crate) struct DeliveryView {
    pub id: String,
    pub event_id: Option<String>,
    pub phase: NotificationPhase,
    pub sequence: String,
    pub settings_revision: i64,
    pub channel: &'static str,
    pub admission: AdmissionView,
    pub occurred_at_ms: i64,
    pub state: Option<DeliveryState>,
    pub attempt_count: u8,
    pub next_attempt_at_ms: Option<i64>,
    pub expires_at_ms: Option<i64>,
    pub terminal_at_ms: Option<i64>,
    pub last_outcome: Option<DeliveryOutcome>,
    pub attempts: Vec<AttemptView>,
}
impl From<OperationsDeliveryRecord> for DeliveryView {
    fn from(r: OperationsDeliveryRecord) -> Self {
        let job = r.job.as_ref();
        Self {
            id: r.id.get().to_string(),
            event_id: r.event_id.map(|id| id.get().to_string()),
            phase: r.phase,
            sequence: r.sequence.get().to_string(),
            settings_revision: r.settings_revision.get(),
            channel: match r.destination {
                NotificationDestination::Webhook {} => "WEBHOOK",
                NotificationDestination::Smtp { .. } => "SMTP",
            },
            admission: (r.id, r.admission).into(),
            occurred_at_ms: r.occurred_at_ms,
            state: job.map(DeliveryJob::state),
            attempt_count: job.map_or(0, DeliveryJob::attempt_count),
            next_attempt_at_ms: job.map(DeliveryJob::next_attempt_ms),
            expires_at_ms: job.map(DeliveryJob::expires_at_ms),
            terminal_at_ms: job.and_then(DeliveryJob::terminal_at_ms),
            last_outcome: job.and_then(DeliveryJob::last_outcome),
            attempts: r
                .attempts
                .into_iter()
                .map(|a| AttemptView {
                    id: a.id.get().to_string(),
                    attempt_number: a.attempt_number,
                    started_at_ms: a.started_at_ms,
                    finished_at_ms: a.finished_at_ms,
                    result: a.result,
                })
                .collect(),
        }
    }
}
fn authorize(actor: &VerifiedOperationActor) -> Result<(), OperationsEventsError> {
    if actor.permission() == UserOperation::OperationsRead
        && actor.actor().role().allows(UserOperation::OperationsRead)
    {
        Ok(())
    } else {
        Err(OperationsEventsError::Forbidden)
    }
}
pub(crate) async fn events(
    database: &DatabaseRuntime,
    actor: &VerifiedOperationActor,
    query: OperationsEventQuery,
) -> Result<OperationsPage<EventView>, OperationsEventsError> {
    authorize(actor)?;
    let limit = query.limit;
    let mut rows = OperationsRepository::events_page(database, query)
        .await
        .map_err(read_failure)?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let cursor = more
        .then(|| {
            rows.last()
                .map(|r| format!("{}:{}", r.event.occurred_at_ms(), r.event.id().get()))
        })
        .flatten();
    Ok(OperationsPage {
        items: rows.into_iter().map(Into::into).collect(),
        next_cursor: cursor,
    })
}
pub(crate) async fn event(
    database: &DatabaseRuntime,
    actor: &VerifiedOperationActor,
    id: EventId,
) -> Result<EventView, OperationsEventsError> {
    authorize(actor)?;
    Ok(OperationsRepository::event(database, id)
        .await
        .map_err(read_failure)?
        .into())
}
pub(crate) async fn deliveries(
    database: &DatabaseRuntime,
    actor: &VerifiedOperationActor,
    query: OperationsDeliveryQuery,
) -> Result<OperationsPage<DeliveryView>, OperationsEventsError> {
    authorize(actor)?;
    let limit = query.limit;
    let mut rows = OperationsRepository::deliveries_page(database, query)
        .await
        .map_err(read_failure)?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let cursor = more
        .then(|| {
            rows.last()
                .map(|r| format!("{}:{}", r.occurred_at_ms, r.id.get()))
        })
        .flatten();
    Ok(OperationsPage {
        items: rows.into_iter().map(Into::into).collect(),
        next_cursor: cursor,
    })
}
pub(crate) async fn delivery(
    database: &DatabaseRuntime,
    actor: &VerifiedOperationActor,
    id: NotificationId,
) -> Result<DeliveryView, OperationsEventsError> {
    authorize(actor)?;
    Ok(OperationsRepository::delivery_detail(database, id)
        .await
        .map_err(read_failure)?
        .into())
}

fn read_failure(error: OperationsRepositoryError) -> OperationsEventsError {
    match error {
        OperationsRepositoryError::NotFound => OperationsEventsError::NotFound,
        OperationsRepositoryError::Domain(_) => OperationsEventsError::InvalidInput,
        _ => OperationsEventsError::StorageUnavailable,
    }
}
