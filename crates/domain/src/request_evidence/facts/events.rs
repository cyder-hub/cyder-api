use crate::{
    enums::DownstreamProtocol,
    request_evidence::{TransformPhase, TransformReasonCode, TransformSemanticUnit},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, num::NonZeroU64};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformEventAction {
    Supplement,
    Drop,
    Approximate,
    Merge,
    Reject,
    Error,
    ObservationLimit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformEventImpact {
    Equivalent,
    SemanticLoss,
    Rejected,
    Error,
    ObservationOnly,
}

/// Numeric shape/defaults and closed protocol values only; never arbitrary text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransformSafeParameters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_protocol: Option<DownstreamProtocol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_protocol: Option<DownstreamProtocol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransformEvent {
    pub phase: TransformPhase,
    pub semantic_object: TransformSemanticUnit,
    pub action: TransformEventAction,
    pub reason_code: TransformReasonCode,
    pub impact: TransformEventImpact,
    pub occurrence_count: NonZeroU64,
    pub parameters: TransformSafeParameters,
}

impl TransformEvent {
    fn validate(&self) -> Result<(), TransformEventError> {
        use TransformEventAction as A;
        use TransformEventImpact as I;
        if matches!(
            (self.action, self.impact),
            (A::Supplement, I::Equivalent)
                | (A::Merge, I::Equivalent | I::SemanticLoss)
                | (A::Drop | A::Approximate, I::SemanticLoss)
                | (A::Reject, I::Rejected)
                | (A::Error, I::Error)
                | (A::ObservationLimit, I::ObservationOnly)
        ) {
            Ok(())
        } else {
            Err(TransformEventError::InvalidDiagnostic)
        }
    }
}

type EventKey = (
    TransformPhase,
    TransformSemanticUnit,
    TransformEventAction,
    TransformReasonCode,
    TransformEventImpact,
    TransformSafeParameters,
);

/// Incremental merge avoids retaining a separate event for each repeated stream action.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransformEventCollector {
    events: Vec<TransformEvent>,
    indexes: HashMap<EventKey, usize>,
}
impl TransformEventCollector {
    pub fn record(&mut self, event: TransformEvent) -> Result<(), TransformEventError> {
        event.validate()?;
        let key = (
            event.phase,
            event.semantic_object,
            event.action,
            event.reason_code,
            event.impact,
            event.parameters.clone(),
        );
        if let Some(&index) = self.indexes.get(&key) {
            let prior = &mut self.events[index];
            prior.occurrence_count = NonZeroU64::new(
                prior
                    .occurrence_count
                    .get()
                    .checked_add(event.occurrence_count.get())
                    .ok_or(TransformEventError::EventCountOverflow)?,
            )
            .expect("positive counts have a positive sum");
        } else {
            self.indexes.insert(key, self.events.len());
            self.events.push(event);
        }
        Ok(())
    }

    pub fn into_events(self) -> Vec<TransformEvent> {
        self.events
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TransformEventError {
    #[error("transform event is in the wrong request/response group")]
    WrongSide,
    #[error("invalid transform event count")]
    EventCountOverflow,
    #[error("invalid diagnostic event")]
    InvalidDiagnostic,
}
