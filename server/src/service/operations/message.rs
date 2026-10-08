//! One fixed safe notification shape shared by transports. Only persisted
//! identities, closed dimensions and bounded incident evidence enter a body.
use cyder_database::operations::NotificationClaim;
use cyder_domain::operations::*;
use serde::Serialize;
use std::io::{self, Write};

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
enum MessageScope {
    Service {
        provider_id: String,
        channel_api: cyder_domain::channel::ChannelApiId,
        operation: cyder_domain::enums::RequestOperation,
        response_mode: cyder_domain::enums::ActualResponseMode,
    },
    Credential {
        credential_id: String,
    },
    Owner {
        owner: OperationsOwner,
    },
    CostGap {
        category: CostGapKind,
    },
}
impl From<EventScope> for MessageScope {
    fn from(scope: EventScope) -> Self {
        match scope {
            EventScope::Service {
                provider_id,
                channel_api,
                operation,
                response_mode,
            } => Self::Service {
                provider_id: provider_id.to_string(),
                channel_api,
                operation,
                response_mode,
            },
            EventScope::Credential { credential_id } => Self::Credential {
                credential_id: credential_id.to_string(),
            },
            EventScope::Owner { owner } => Self::Owner { owner },
            EventScope::CostGap { category } => Self::CostGap { category },
        }
    }
}

pub(crate) use cyder_domain::operations::{
    DeliveryCode as TransportCode, DeliveryResult as TransportResult,
};

#[derive(Debug, Serialize)]
pub(crate) struct NotificationMessage {
    schema_version: u8,
    notification_id: String,
    attempt_id: String,
    phase: NotificationPhase,
    sequence: i64,
    settings_revision: i64,
    created_at_ms: i64,
    event_id: Option<String>,
    event_version: Option<i64>,
    scope: Option<MessageScope>,
    rule: Option<RuleKind>,
    lifecycle: Option<EventLifecycle>,
    observation: Option<ObservationState>,
    occurred_at_ms: Option<i64>,
    last_seen_ms: Option<i64>,
    occurrences: Option<u64>,
    evidence: Option<EventEvidence>,
    console_path: &'static str,
    event_path: Option<String>,
    test: bool,
}
impl NotificationMessage {
    pub(crate) fn from_claim(
        claim: &NotificationClaim,
        event: Option<&OperationsEvent>,
    ) -> Result<Self, TransportCode> {
        let job = &claim.job;
        if job.state() != DeliveryState::Dispatching
            || job.current_attempt() != Some(claim.attempt_id)
            || job.key().settings_revision != claim.settings.settings.revision
            || job.key().validate().is_err()
        {
            return Err(TransportCode::InvalidClaim);
        }
        let valid_event = match (job.key().subject, event) {
            (NotificationSubject::Test {}, None) => job.key().phase == NotificationPhase::Test,
            (NotificationSubject::Event { id, version }, Some(event)) => {
                id == event.id()
                    && version == event.version()
                    && match job.key().phase {
                        NotificationPhase::First | NotificationPhase::Repeat => {
                            event.lifecycle() == EventLifecycle::Active
                        }
                        NotificationPhase::Recovery => {
                            event.lifecycle() == EventLifecycle::Recovered
                        }
                        NotificationPhase::Resend => matches!(
                            event.lifecycle(),
                            EventLifecycle::Active | EventLifecycle::Recovered
                        ),
                        NotificationPhase::Test => false,
                    }
            }
            _ => false,
        };
        if !valid_event {
            return Err(TransportCode::InvalidPayload);
        }
        Ok(Self {
            schema_version: 1,
            notification_id: job.id().get().to_string(),
            attempt_id: claim.attempt_id.get().to_string(),
            phase: job.key().phase,
            sequence: job.key().sequence.get(),
            settings_revision: job.key().settings_revision.get(),
            created_at_ms: job.created_at_ms(),
            event_id: event.map(|e| e.id().get().to_string()),
            event_version: event.map(|e| e.version().get()),
            scope: event.map(OperationsEvent::key).map(|k| k.scope.into()),
            rule: event.map(OperationsEvent::key).map(|k| k.rule),
            lifecycle: event.map(OperationsEvent::lifecycle),
            observation: event.map(OperationsEvent::observation),
            occurred_at_ms: event.map(OperationsEvent::occurred_at_ms),
            last_seen_ms: event.map(OperationsEvent::last_seen_ms),
            occurrences: event.map(OperationsEvent::occurrences),
            evidence: event.map(|e| e.evidence().clone()),
            console_path: "/app/operations/events",
            event_path: event.map(OperationsEvent::console_path),
            test: event.is_none(),
        })
    }
    pub(crate) fn bytes(&self) -> Result<Vec<u8>, TransportCode> {
        bounded_json(self)
    }
    /// Fixed ASCII text labels and safe generated values; no template or
    /// user-controlled subject/body is accepted by the SMTP transport.
    pub(crate) fn text(&self) -> Result<String, TransportCode> {
        let mut text = format!(
            "Cyder operations notification\nNotification: {}\nAttempt: {}\nPhase: {}\nSequence: {}\nCreated at (Unix ms): {}\n",
            self.notification_id,
            self.attempt_id,
            serde_json::to_string(&self.phase).map_err(|_| TransportCode::InvalidPayload)?,
            self.sequence,
            self.created_at_ms
        );
        if let Some(id) = &self.event_id {
            text.push_str(&format!("Event: {id}\nRule: {}\nScope: {}\nState: {}\nObservation: {}\nOccurrences: {}\nOccurred at (Unix ms): {}\nLast seen (Unix ms): {}\n", serde_json::to_string(&self.rule).map_err(|_| TransportCode::InvalidPayload)?, serde_json::to_string(&self.scope).map_err(|_| TransportCode::InvalidPayload)?, serde_json::to_string(&self.lifecycle).map_err(|_| TransportCode::InvalidPayload)?, serde_json::to_string(&self.observation).map_err(|_| TransportCode::InvalidPayload)?, self.occurrences.unwrap_or(0), self.occurred_at_ms.unwrap_or(0), self.last_seen_ms.unwrap_or(0)));
            if let Some(evidence) = &self.evidence {
                text.push_str(&format!(
                    "Affected: {}\nWindow (Unix ms): {}..{}\n",
                    evidence.affected_count, evidence.window_start_ms, evidence.window_end_ms
                ));
                for request in &evidence.sample_requests {
                    text.push_str(&format!("Sample request: {}\n", request.as_str()));
                }
            }
        } else {
            text.push_str("This is a fixed operations notification test.\n");
        }
        text.push_str(&format!(
            "Console: {}\n",
            self.event_path.as_deref().unwrap_or(self.console_path)
        ));
        if text.len() > PAYLOAD_LIMIT_BYTES {
            return Err(TransportCode::PayloadTooLarge);
        }
        Ok(text)
    }
}
struct LimitedWriter(Vec<u8>);
impl Write for LimitedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > PAYLOAD_LIMIT_BYTES.saturating_sub(self.0.len()) {
            return Err(io::Error::other("notification payload limit exceeded"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub(super) fn bounded_json(value: &impl Serialize) -> Result<Vec<u8>, TransportCode> {
    let mut writer = LimitedWriter(Vec::with_capacity(1024));
    serde_json::to_writer(&mut writer, value).map_err(|_| TransportCode::PayloadTooLarge)?;
    Ok(writer.0)
}
