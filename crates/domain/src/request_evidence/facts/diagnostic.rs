use super::invalid;
use super::*;
use crate::request_evidence::TransformPhase;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticUnavailableReason {
    CollectionFailed,
    ObservationFailed,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticSide {
    pub events: Vec<TransformEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<DiagnosticUnavailableReason>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub request: DiagnosticSide,
    pub response: DiagnosticSide,
}
impl Diagnostic {
    pub fn decode(bytes: &[u8]) -> Result<Self, EvidenceError> {
        let value = super::decode_object_with_arrays(bytes, &["events"])?;
        let mut diagnostic: Self = serde_json::from_value(value)
            .map_err(|_| invalid("diagnostic", "invalid closed JSON field type"))?;
        diagnostic.normalize()?;
        Ok(diagnostic)
    }
    pub fn normalize(&mut self) -> Result<(), EvidenceError> {
        for (request, side) in [(true, &mut self.request), (false, &mut self.response)] {
            let mut collector = TransformEventCollector::default();
            for event in &side.events {
                if matches!(
                    event.phase,
                    TransformPhase::RequestDecode | TransformPhase::RequestEncode
                ) != request
                {
                    return Err(invalid("diagnostic", "event belongs to the other side"));
                }
                collector
                    .record(event.clone())
                    .map_err(|_| invalid("diagnostic", "invalid event or count overflow"))?;
            }
            side.events = collector.into_events();
        }
        Ok(())
    }
}
