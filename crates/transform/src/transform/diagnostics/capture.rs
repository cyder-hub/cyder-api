//! Direct run facts and safe events, independent of the bounded log summary.
use cyder_domain::request_evidence::facts::{
    DiagnosticSide, DiagnosticUnavailableReason, TransformEventError,
};
use cyder_domain::request_evidence::facts::{
    TransformEvent, TransformEventAction, TransformEventCollector, TransformEventImpact,
    TransformSafeParameters, TransformStatus,
};
use std::num::NonZeroU64;

use cyder_domain::request_evidence::{
    TransformAction, TransformOutcomeKind, TransformPhase, TransformReasonCode,
};

use super::TransformDiagnosticFact;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TransformCapture {
    request: TransformCollector,
    response: TransformCollector,
}

impl Default for TransformCapture {
    fn default() -> Self {
        Self {
            request: TransformCollector::new(TransformSide::Request),
            response: TransformCollector::new(TransformSide::Response),
        }
    }
}

impl TransformCapture {
    pub(super) fn side(&self, side: TransformSide) -> &TransformCollector {
        match side {
            TransformSide::Request => &self.request,
            TransformSide::Response => &self.response,
        }
    }

    pub(super) fn side_mut(&mut self, side: TransformSide) -> &mut TransformCollector {
        match side {
            TransformSide::Request => &mut self.request,
            TransformSide::Response => &mut self.response,
        }
    }

    pub(super) fn record(
        &mut self,
        fact: &TransformDiagnosticFact,
        parameters: TransformSafeParameters,
    ) {
        let side = TransformSide::for_phase(fact.phase);
        let collector = self.side_mut(side);
        collector.record_run_fact(TransformRunFact::Entered);
        if matches!(
            fact.outcome,
            TransformOutcomeKind::ControlledLossMinor | TransformOutcomeKind::ControlledLossMajor
        ) {
            collector.record_run_fact(TransformRunFact::SemanticLoss);
        }
        if fact.action == TransformAction::Reject {
            collector.record_run_fact(TransformRunFact::Rejected);
        }
        // Collection failure changes only diagnostic availability, never the run fact.
        let _ = collector.record_fact(fact, parameters);
    }

    pub(super) fn absorb(&mut self, other: &Self) {
        self.request.absorb(&other.request);
        self.response.absorb(&other.response);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformSide {
    Request,
    Response,
}
impl TransformSide {
    pub(super) fn for_phase(phase: TransformPhase) -> Self {
        match phase {
            TransformPhase::RequestDecode | TransformPhase::RequestEncode => Self::Request,
            _ => Self::Response,
        }
    }

    fn contains(self, phase: TransformPhase) -> bool {
        matches!(
            phase,
            TransformPhase::RequestDecode | TransformPhase::RequestEncode
        ) == (self == Self::Request)
    }
}

/// Supplied by the actual execution path, independently of diagnostic availability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformRunFact {
    NotExecuted,
    Entered,
    PassthroughCompleted,
    ConversionCompleted,
    SemanticLoss,
    Rejected,
    Error,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectedTransform {
    pub status: TransformStatus,
    pub diagnostic: DiagnosticSide,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransformCollector {
    side: TransformSide,
    status: TransformStatus,
    entered: bool,
    events: TransformEventCollector,
    unavailable_reason: Option<DiagnosticUnavailableReason>,
}
impl TransformCollector {
    pub fn new(side: TransformSide) -> Self {
        Self {
            side,
            status: TransformStatus::Unknown,
            entered: false,
            events: TransformEventCollector::default(),
            unavailable_reason: None,
        }
    }

    pub fn status(&self) -> TransformStatus {
        self.status
    }

    pub fn has_run_fact(&self) -> bool {
        self.entered || self.status == TransformStatus::NotExecuted
    }

    pub fn record_run_fact(&mut self, fact: TransformRunFact) {
        use TransformRunFact as F;
        use TransformStatus as S;
        if matches!(self.status, S::Rejected | S::Error) || fact == F::Interrupted {
            return;
        }
        if fact == F::NotExecuted {
            if !self.entered {
                self.status = S::NotExecuted;
            }
            return;
        }
        self.entered = true;
        self.status = match fact {
            F::Entered if self.status == S::NotExecuted => S::Unknown,
            F::Entered => self.status,
            F::PassthroughCompleted | F::ConversionCompleted if self.status == S::Lossy => S::Lossy,
            F::PassthroughCompleted => S::Passthrough,
            F::ConversionCompleted => S::Converted,
            F::SemanticLoss => S::Lossy,
            F::Rejected => S::Rejected,
            F::Error => S::Error,
            F::NotExecuted | F::Interrupted => unreachable!("handled above"),
        };
    }

    pub fn mark_unavailable(&mut self, reason: DiagnosticUnavailableReason) {
        self.unavailable_reason.get_or_insert(reason);
    }

    /// Merge the direct collector, never retained legacy facts or issue groups.
    pub fn absorb(&mut self, other: &Self) {
        if self.side != other.side {
            self.mark_unavailable(DiagnosticUnavailableReason::CollectionFailed);
            return;
        }
        if other.entered {
            self.record_run_fact(TransformRunFact::Entered);
        }
        use TransformRunFact as F;
        use TransformStatus as S;
        match other.status {
            S::Unknown => {}
            S::NotExecuted => self.record_run_fact(F::NotExecuted),
            S::Passthrough => self.record_run_fact(F::PassthroughCompleted),
            S::Converted => self.record_run_fact(F::ConversionCompleted),
            S::Lossy => self.record_run_fact(F::SemanticLoss),
            S::Rejected => self.record_run_fact(F::Rejected),
            S::Error => self.record_run_fact(F::Error),
        }
        if let Some(reason) = other.unavailable_reason {
            self.mark_unavailable(reason);
        }
        for event in other.events.clone().into_events() {
            if self.events.record(event).is_err() {
                self.mark_unavailable(DiagnosticUnavailableReason::CollectionFailed);
            }
        }
    }

    /// Same-wire observers do not change the payload that the actual path forwards.
    pub(super) fn retain_observation_only(&mut self) {
        let mut observation = Self::new(self.side);
        observation.entered = self.entered;
        observation.unavailable_reason = self.unavailable_reason;
        for event in self.events.clone().into_events() {
            if event.impact == TransformEventImpact::ObservationOnly
                && observation.events.record(event).is_err()
            {
                observation.mark_unavailable(DiagnosticUnavailableReason::CollectionFailed);
            }
        }
        *self = observation;
    }

    /// Takes an untruncated fact plus closed, caller-observed parameters, never body data.
    /// Only `record_run_fact` sets status: legacy severity also covers upstream failures.
    pub fn record_fact(
        &mut self,
        fact: &TransformDiagnosticFact,
        parameters: TransformSafeParameters,
    ) -> Result<(), TransformEventError> {
        if !self.side.contains(fact.phase) {
            self.mark_unavailable(DiagnosticUnavailableReason::CollectionFailed);
            return Err(TransformEventError::WrongSide);
        }
        if fact.outcome == TransformOutcomeKind::ObservationDegraded {
            self.mark_unavailable(DiagnosticUnavailableReason::ObservationFailed);
        }
        let Some((action, impact)) = important_action(fact) else {
            return Ok(());
        };
        let result = self.events.record(TransformEvent {
            phase: fact.phase,
            semantic_object: fact.semantic_unit,
            action,
            reason_code: fact.reason_code,
            impact,
            occurrence_count: NonZeroU64::new(1).expect("one occurrence"),
            parameters,
        });
        if result.is_err() {
            self.mark_unavailable(DiagnosticUnavailableReason::CollectionFailed);
        }
        result
    }

    pub fn finish(self) -> CollectedTransform {
        CollectedTransform {
            status: self.status,
            diagnostic: DiagnosticSide {
                events: self.events.into_events(),
                unavailable_reason: self.unavailable_reason,
            },
        }
    }
}

fn important_action(
    fact: &TransformDiagnosticFact,
) -> Option<(TransformEventAction, TransformEventImpact)> {
    if fact.reason_code == TransformReasonCode::UpstreamApplicationFailed {
        return None;
    }
    use TransformEventAction as A;
    use TransformEventImpact as I;
    use TransformOutcomeKind as O;
    use TransformReasonCode as R;
    let merged = matches!(
        fact.reason_code,
        R::SystemInstructionMerged | R::ConsecutiveRoleMerged
    );
    Some(match fact.outcome {
        O::ObservationDegraded => (A::ObservationLimit, I::ObservationOnly),
        O::ExplicitReject => (A::Reject, I::Rejected),
        O::FatalError => (A::Error, I::Error),
        O::ControlledLossMinor | O::ControlledLossMajor => (
            if merged {
                A::Merge
            } else if fact.action == TransformAction::Drop {
                A::Drop
            } else {
                A::Approximate
            },
            I::SemanticLoss,
        ),
        O::Lossless if merged => (A::Merge, I::Equivalent),
        O::Lossless
            if fact.action == TransformAction::Synthesize
                && !matches!(
                    fact.reason_code,
                    R::SyntheticCorrelationId | R::SyntheticIndex
                ) =>
        {
            (A::Supplement, I::Equivalent)
        }
        O::Passthrough | O::Lossless => return None,
    })
}

#[cfg(test)]
mod runtime_tests;
#[cfg(test)]
mod tests;
