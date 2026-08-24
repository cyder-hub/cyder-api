use std::{
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex},
};

use futures::FutureExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::cost::rating::{
    CostFactDraft, RatingContextSnapshot, RatingEngineInput, RatingIssueCode, RatingStatus,
    RatingTrigger, ReportedCostEvidence, rate_cost_fact,
};
use crate::service::artifact::ArtifactCaptureHandle;
use crate::usage::UsageFact;

use super::{
    DiagnosticEventV3, EvidenceAdmissionResult, EvidenceEnvelopeV10,
    EvidenceEnvelopeValidationError, EvidenceErrorCategory, EvidenceGapReason, EvidenceSubmission,
    EvidenceWriter, RequestEvidenceFinish, RequestRecord, RequestRecordId, rating_request_outcome,
};

pub(crate) struct FrozenRequestEvidence {
    pub(crate) request_id: RequestRecordId,
    pub(crate) request_record: RequestRecord,
    pub(crate) usage_fact: Option<UsageFact>,
    pub(crate) rating_context: Option<RatingContextSnapshot>,
    pub(crate) reported_cost_evidence: Option<ReportedCostEvidence>,
    pub(crate) diagnostic_events: Vec<DiagnosticEventV3>,
    pub(crate) artifact_captures: Vec<ArtifactCaptureHandle>,
}

impl FrozenRequestEvidence {
    async fn finalize(
        self,
        writer: &EvidenceWriter,
        shutdown: &CancellationToken,
    ) -> RequestEvidenceFinish {
        let initial_cost_fact = match initial_cost_fact(
            &self.request_record,
            self.usage_fact.as_ref(),
            self.rating_context.as_ref(),
        ) {
            Ok(fact) => fact,
            Err(()) => {
                let sequence = writer.allocate_submission_sequence();
                crate::error_event!(
                    "cost.initial_rating_input_invalid",
                    reason = "invalid_engine_input",
                );
                writer.complete_freeze_gap(
                    sequence,
                    &self.request_id,
                    EvidenceGapReason::FreezeInvalid,
                    EvidenceErrorCategory::Validation,
                );
                return RequestEvidenceFinish::InvalidSnapshot;
            }
        };
        if let Some(fact) = initial_cost_fact.as_ref()
            && fact.status() == RatingStatus::RatingFailed
        {
            crate::warn_event!(
                "cost.initial_rating_domain_failed",
                issue = fact
                    .issues()
                    .first()
                    .map_or("unknown", |issue| rating_issue_label(issue.code)),
            );
        }
        let mut artifact_initial_manifests = Vec::with_capacity(self.artifact_captures.len());
        let mut artifact_ownership = Vec::with_capacity(self.artifact_captures.len());
        for capture in self.artifact_captures {
            let resolved = capture.resolve_for_finalization(shutdown).await;
            let (manifest, ownership) = resolved.into_parts();
            artifact_initial_manifests.push(manifest);
            artifact_ownership.extend(ownership);
        }

        let sequence = writer.allocate_submission_sequence();
        let envelope = match EvidenceEnvelopeV10::try_new_with_cost_evidence(
            self.request_id.clone(),
            self.request_record,
            self.usage_fact,
            self.rating_context,
            initial_cost_fact,
            self.reported_cost_evidence,
            self.diagnostic_events,
            artifact_initial_manifests,
        ) {
            Ok(envelope) => envelope.retain_artifact_ownership(artifact_ownership),
            Err(error) => {
                let (reason, category) = envelope_failure(&error);
                crate::error_event!(
                    "persistence.request_record_freeze_failed",
                    field = "envelope",
                    reason = reason.as_str(),
                );
                writer.complete_freeze_gap(sequence, &self.request_id, reason, category);
                return RequestEvidenceFinish::InvalidSnapshot;
            }
        };

        match writer
            .admit_submission(EvidenceSubmission::new(sequence, envelope))
            .await
        {
            EvidenceAdmissionResult::Accepted(_) => RequestEvidenceFinish::Submitted,
            EvidenceAdmissionResult::Gap { .. } => RequestEvidenceFinish::WriterRejected,
        }
    }
}

const fn rating_issue_label(code: RatingIssueCode) -> &'static str {
    match code {
        RatingIssueCode::MissingBinding => "missing_binding",
        RatingIssueCode::MissingEffectiveVersion => "missing_effective_version",
        RatingIssueCode::MissingUsage => "missing_usage",
        RatingIssueCode::MissingPrice => "missing_price",
        RatingIssueCode::TierBasisUnavailable => "tier_basis_unavailable",
        RatingIssueCode::Overflow => "overflow",
        RatingIssueCode::ContextResolutionFailed => "context_resolution_failed",
        RatingIssueCode::InternalRatingFailure => "internal_rating_failure",
    }
}

fn initial_cost_fact(
    request_record: &RequestRecord,
    usage_fact: Option<&UsageFact>,
    rating_context: Option<&RatingContextSnapshot>,
) -> Result<Option<CostFactDraft>, ()> {
    usage_fact
        .map(|usage| {
            rate_cost_fact(RatingEngineInput {
                trigger: RatingTrigger::Initial,
                reason: None,
                request_outcome: rating_request_outcome(request_record),
                usage,
                context: rating_context,
            })
            .map_err(|_| ())
        })
        .transpose()
}

pub(super) fn envelope_failure(
    error: &EvidenceEnvelopeValidationError,
) -> (EvidenceGapReason, EvidenceErrorCategory) {
    match error {
        EvidenceEnvelopeValidationError::CanonicalEncodingFailed => (
            EvidenceGapReason::CanonicalEncodingFailed,
            EvidenceErrorCategory::Encoding,
        ),
        _ => (
            EvidenceGapReason::FreezeInvalid,
            EvidenceErrorCategory::Validation,
        ),
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EvidenceFinalizationSnapshot {
    pub(crate) accepting: bool,
    pub(crate) capacity: usize,
    pub(crate) active: usize,
    pub(crate) active_high_water: usize,
    pub(crate) submitted: u64,
    pub(crate) completed: u64,
    pub(crate) writer_rejected: u64,
    pub(crate) rejected: u64,
    pub(crate) panicked: u64,
}

struct EvidenceFinalizationState {
    accepting: bool,
    active: usize,
    active_high_water: usize,
    submitted: u64,
    completed: u64,
    writer_rejected: u64,
    rejected: u64,
    panicked: u64,
}

pub(crate) struct EvidenceFinalizer {
    writer: Arc<EvidenceWriter>,
    #[cfg(test)]
    capacity: usize,
    slots: Arc<Semaphore>,
    shutdown: CancellationToken,
    state: Mutex<EvidenceFinalizationState>,
    changed: tokio::sync::Notify,
}

impl EvidenceFinalizer {
    pub(crate) fn new(writer: Arc<EvidenceWriter>, capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            writer,
            #[cfg(test)]
            capacity,
            slots: Arc::new(Semaphore::new(capacity)),
            shutdown: CancellationToken::new(),
            state: Mutex::new(EvidenceFinalizationState {
                accepting: true,
                active: 0,
                active_high_water: 0,
                submitted: 0,
                completed: 0,
                writer_rejected: 0,
                rejected: 0,
                panicked: 0,
            }),
            changed: tokio::sync::Notify::new(),
        }
    }

    pub(crate) fn submit(self: &Arc<Self>, frozen: FrozenRequestEvidence) -> RequestEvidenceFinish {
        let request_id = frozen.request_id.clone();
        let runtime = match tokio::runtime::Handle::try_current() {
            Ok(runtime) => runtime,
            Err(_) => return self.reject(request_id),
        };
        let permit = match Arc::clone(&self.slots).try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => return self.reject(request_id),
        };
        {
            let mut state = self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned");
            if !state.accepting {
                drop(state);
                return self.reject(request_id);
            }
            state.active = state.active.saturating_add(1);
            state.active_high_water = state.active_high_water.max(state.active);
            state.submitted = state.submitted.saturating_add(1);
        }
        self.writer.mark_finalization_started();
        let registry = Arc::clone(self);
        runtime.spawn(async move {
            let guard = FinalizationGuard::new(Arc::clone(&registry), permit);
            let result = AssertUnwindSafe(frozen.finalize(&registry.writer, &registry.shutdown))
                .catch_unwind()
                .await;
            match result {
                Ok(finish) => registry.record_finish(finish),
                Err(_) => {
                    registry.record_panic(&request_id);
                    crate::error_event!("persistence.request_evidence_finalization_panicked");
                }
            }
            drop(guard);
        });
        RequestEvidenceFinish::Submitted
    }

    fn reject(&self, request_id: RequestRecordId) -> RequestEvidenceFinish {
        let sequence = self.writer.allocate_submission_sequence();
        self.writer.complete_freeze_gap(
            sequence,
            &request_id,
            EvidenceGapReason::AdmissionTaskUnavailable,
            EvidenceErrorCategory::RuntimeQueueFull,
        );
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.rejected = state.rejected.saturating_add(1);
        RequestEvidenceFinish::WriterRejected
    }

    fn record_finish(&self, finish: RequestEvidenceFinish) {
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.completed = state.completed.saturating_add(1);
        if finish == RequestEvidenceFinish::WriterRejected {
            state.writer_rejected = state.writer_rejected.saturating_add(1);
        }
    }

    fn record_panic(&self, request_id: &RequestRecordId) {
        let sequence = self.writer.allocate_submission_sequence();
        self.writer.complete_freeze_gap(
            sequence,
            request_id,
            EvidenceGapReason::AdmissionTaskUnavailable,
            EvidenceErrorCategory::Invariant,
        );
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.panicked = state.panicked.saturating_add(1);
    }

    fn complete_active(&self) {
        let mut state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        state.active = state.active.saturating_sub(1);
        drop(state);
        self.writer.mark_finalization_completed();
        self.changed.notify_waiters();
    }

    pub(crate) async fn flush(&self) {
        self.wait_until_idle().await;
    }

    pub(crate) async fn close_and_drain(&self) {
        {
            let mut state = self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned");
            state.accepting = false;
        }
        self.shutdown.cancel();
        self.wait_until_idle().await;
    }

    async fn wait_until_idle(&self) {
        loop {
            let changed = self.changed.notified();
            if self
                .state
                .lock()
                .expect("Evidence finalization state lock poisoned")
                .active
                == 0
            {
                return;
            }
            changed.await;
        }
    }

    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> EvidenceFinalizationSnapshot {
        let state = self
            .state
            .lock()
            .expect("Evidence finalization state lock poisoned");
        EvidenceFinalizationSnapshot {
            accepting: state.accepting,
            capacity: self.capacity,
            active: state.active,
            active_high_water: state.active_high_water,
            submitted: state.submitted,
            completed: state.completed,
            writer_rejected: state.writer_rejected,
            rejected: state.rejected,
            panicked: state.panicked,
        }
    }
}

struct FinalizationGuard {
    registry: Arc<EvidenceFinalizer>,
    _permit: OwnedSemaphorePermit,
}

impl FinalizationGuard {
    fn new(registry: Arc<EvidenceFinalizer>, permit: OwnedSemaphorePermit) -> Self {
        Self {
            registry,
            _permit: permit,
        }
    }
}

impl Drop for FinalizationGuard {
    fn drop(&mut self) {
        self.registry.complete_active();
    }
}
