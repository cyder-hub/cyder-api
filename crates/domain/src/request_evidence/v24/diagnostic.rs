use super::{EvidenceV24Error, invalid};
use crate::request_evidence::{
    TransformPhase,
    v23::{TransformEventCollectorV23, TransformEventV23},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticUnavailableReasonV24 {
    HistoricalNotCollected,
    CollectionFailed,
    ObservationFailed,
    EncodingFailed,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticSideV24 {
    pub events: Vec<TransformEventV23>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<DiagnosticUnavailableReasonV24>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticV24 {
    pub request: DiagnosticSideV24,
    pub response: DiagnosticSideV24,
}
impl DiagnosticV24 {
    pub fn historical_not_collected() -> Self {
        let side = DiagnosticSideV24 {
            events: vec![],
            unavailable_reason: Some(DiagnosticUnavailableReasonV24::HistoricalNotCollected),
        };
        Self {
            request: side.clone(),
            response: side,
        }
    }
    pub fn normalize(&mut self) -> Result<(), EvidenceV24Error> {
        for (request, side) in [(true, &mut self.request), (false, &mut self.response)] {
            if side.unavailable_reason
                == Some(DiagnosticUnavailableReasonV24::HistoricalNotCollected)
                && !side.events.is_empty()
            {
                return Err(invalid(
                    "diagnostic",
                    "uncollected history cannot contain observed events",
                ));
            }
            let mut collector = TransformEventCollectorV23::default();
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
