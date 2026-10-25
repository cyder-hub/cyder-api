use super::EvidenceV23Error;
use crate::{
    enums::DownstreamProtocol,
    request_evidence::{TransformPhase, TransformReasonCode, TransformSemanticUnit},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, num::NonZeroU64};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TransformEventActionV23 {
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
pub enum TransformEventImpactV23 {
    Equivalent,
    SemanticLoss,
    Rejected,
    Error,
    ObservationOnly,
}

/// Numeric shape/defaults and closed protocol values only; never arbitrary text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransformSafeParametersV23 {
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
pub struct TransformEventV23 {
    pub phase: TransformPhase,
    pub semantic_object: TransformSemanticUnit,
    pub action: TransformEventActionV23,
    pub reason_code: TransformReasonCode,
    pub impact: TransformEventImpactV23,
    pub occurrence_count: NonZeroU64,
    pub parameters: TransformSafeParametersV23,
}

impl TransformEventV23 {
    fn validate(&self) -> Result<(), EvidenceV23Error> {
        use TransformEventActionV23 as A;
        use TransformEventImpactV23 as I;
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
            Err(EvidenceV23Error::InvalidDiagnostic)
        }
    }
}

type EventKey = (
    TransformPhase,
    TransformSemanticUnit,
    TransformEventActionV23,
    TransformReasonCode,
    TransformEventImpactV23,
    TransformSafeParametersV23,
);

/// Incremental merge avoids retaining a separate event for each repeated stream action.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransformEventCollectorV23 {
    events: Vec<TransformEventV23>,
    indexes: HashMap<EventKey, usize>,
}
impl TransformEventCollectorV23 {
    pub fn record(&mut self, event: TransformEventV23) -> Result<(), EvidenceV23Error> {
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
                    .ok_or(EvidenceV23Error::EventCountOverflow)?,
            )
            .expect("positive counts have a positive sum");
        } else {
            self.indexes.insert(key, self.events.len());
            self.events.push(event);
        }
        Ok(())
    }

    pub fn into_events(self) -> Vec<TransformEventV23> {
        self.events
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticUnavailableReasonV23 {
    CollectionFailed,
    ObservationFailed,
    EncodingFailed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticSideV23 {
    pub events: Vec<TransformEventV23>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<DiagnosticUnavailableReasonV23>,
}
impl DiagnosticSideV23 {
    /// Merge identical meanings in first-seen order, without a diagnostic-specific cap.
    pub fn merge_duplicates(&mut self) -> Result<(), EvidenceV23Error> {
        let mut collector = TransformEventCollectorV23::default();
        for event in &self.events {
            collector.record(event.clone())?;
        }
        self.events = collector.into_events();
        Ok(())
    }
}

/// Its parent data row owns format and both statuses. Empty events are real absence.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticV23 {
    pub request: DiagnosticSideV23,
    pub response: DiagnosticSideV23,
}
impl DiagnosticV23 {
    pub fn normalize(&mut self) -> Result<(), EvidenceV23Error> {
        for (request, side) in [(true, &mut self.request), (false, &mut self.response)] {
            if side.events.iter().any(|event| {
                matches!(
                    event.phase,
                    TransformPhase::RequestDecode | TransformPhase::RequestEncode
                ) != request
            }) {
                return Err(EvidenceV23Error::WrongSide);
            }
            side.merge_duplicates()?;
        }
        Ok(())
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, EvidenceV23Error> {
        // The pre-existing whole-request byte/depth protection remains the only limit.
        let codec = crate::canonical::CanonicalJsonCodec::try_new(
            super::super::v22::MAX_TERMINAL_V22_BYTES,
            crate::canonical::MAX_CANONICAL_JSON_DEPTH,
        )
        .expect("fixed whole-request limits");
        let value: serde_json::Value = codec
            .decode(bytes)
            .map_err(|_| EvidenceV23Error::InvalidDiagnostic)?;
        if !value.is_object() {
            return Err(EvidenceV23Error::InvalidDiagnostic);
        }
        for side in ["request", "response"] {
            if !value[side].is_object()
                || !value[side]["events"].as_array().is_some_and(|events| {
                    events
                        .iter()
                        .all(|event| event.is_object() && event["parameters"].is_object())
                })
            {
                return Err(EvidenceV23Error::InvalidDiagnostic);
            }
        }
        let mut value: Self =
            serde_json::from_value(value).map_err(|_| EvidenceV23Error::InvalidDiagnostic)?;
        value.normalize()?;
        Ok(value)
    }
}
