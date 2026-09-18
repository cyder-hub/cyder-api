use std::io::Write;

use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    cost::UsdInitialCapture,
    cost::rating::history::{
        CostFactDraft, RatingContextSnapshot, RatingEngineInput, RatingRequestOutcome,
        RatingStatus, ReportedCostEvidence, rate_cost_fact, rate_model_free_cost_fact,
    },
    credit::{
        CreditProjectionMutationDraft, CreditSettlementDraft, CreditTransactionDraft,
        TerminalCreditSettlementDraft,
    },
    enums::{
        ActualResponseMode, BillingMode, DownstreamProtocol, ExecutionStage, ModelKind,
        ProxyErrorCode, RequestOperation, RequestRecordStatus, RequestStreamMode,
        ResponseVisibility, TimeoutPhase, UpstreamOutcome, UpstreamProtocol,
    },
    usage::{UsageBillability, UsageFact, UsageProducerProfile},
};

use super::*;

pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V11: u32 = 11;
pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V12: u32 = 12;
pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V13: u32 = 13;
pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V14: u32 = 14;
pub(crate) const MAX_ARTIFACT_INITIAL_MANIFESTS_V4: usize = 4;

/// Immutable, process-local payload admitted by the reliable evidence writer.
///
/// The canonical representation is streamed into a counter and SHA-256. The
/// writer never retains a second full canonical byte buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceEnvelopeV11 {
    request_id: RequestRecordId,
    request_record: RequestRecord,
    usage_fact: Option<UsageFact>,
    billing_context: Option<BillingContextSnapshot>,
    rating_context: Option<RatingContextSnapshot>,
    initial_cost_fact: Option<CostFactDraft>,
    credit_settlement: Option<CreditSettlementDraft>,
    credit_transaction: Option<CreditTransactionDraft>,
    credit_balance_projection: Option<CreditProjectionMutationDraft>,
    reported_cost_evidence: Option<ReportedCostEvidence>,
    diagnostic_events: Vec<DiagnosticEventV3>,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    canonical_size_bytes: usize,
    content_sha256: String,
    _sealed: (),
}

impl EvidenceEnvelopeV11 {
    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        let usage_fact = test_usage_fact_for_record(&request_record)?;
        Self::try_new_with_usage_fact(
            request_id,
            request_record,
            usage_fact,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new_with_usage_fact(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        Self::validate_request_parts(
            &request_id,
            &request_record,
            usage_fact.as_ref(),
            &diagnostic_events,
        )?;
        let (rating_context, initial_cost_fact, reported_cost_evidence) =
            test_cost_evidence_for_record(&request_record, usage_fact.as_ref())?;
        Self::try_new_with_cost_evidence(
            request_id,
            request_record,
            usage_fact,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new_with_cost_evidence(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        rating_context: Option<RatingContextSnapshot>,
        initial_cost_fact: Option<CostFactDraft>,
        reported_cost_evidence: Option<ReportedCostEvidence>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        Self::try_new_with_billing_evidence(
            request_id,
            request_record,
            usage_fact,
            None,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_new_with_billing_evidence(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        billing_context: Option<BillingContextSnapshot>,
        rating_context: Option<RatingContextSnapshot>,
        initial_cost_fact: Option<CostFactDraft>,
        reported_cost_evidence: Option<ReportedCostEvidence>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        if request_record.logical_model.is_some() {
            return Err(EvidenceEnvelopeValidationError::LogicalModelSnapshotUnsupportedByV11);
        }
        let terminal_credit =
            build_terminal_credit_settlement(billing_context.as_ref(), initial_cost_fact.as_ref())?;
        let (credit_settlement, credit_transaction, credit_balance_projection) = terminal_credit
            .map_or((None, None, None), |draft| {
                (
                    Some(draft.settlement),
                    draft.transaction,
                    Some(draft.projection),
                )
            });
        Self::validate_frozen_parts(
            &request_id,
            &request_record,
            usage_fact.as_ref(),
            billing_context.as_ref(),
            rating_context.as_ref(),
            initial_cost_fact.as_ref(),
            credit_settlement.as_ref(),
            credit_transaction.as_ref(),
            credit_balance_projection.as_ref(),
            reported_cost_evidence.as_ref(),
            &diagnostic_events,
        )?;
        validate_artifact_initial_manifests(&request_id, &artifact_initial_manifests)?;

        let canonical = CanonicalEnvelopeV11::new(
            &request_id,
            &request_record,
            usage_fact.as_ref(),
            billing_context.as_ref(),
            rating_context.as_ref(),
            initial_cost_fact.as_ref(),
            credit_settlement.as_ref(),
            credit_transaction.as_ref(),
            credit_balance_projection.as_ref(),
            reported_cost_evidence.as_ref(),
            &diagnostic_events,
            &artifact_initial_manifests,
        );
        let mut writer = DigestCountingWriter::default();
        serde_json::to_writer(&mut writer, &canonical)
            .map_err(|_| EvidenceEnvelopeValidationError::CanonicalEncodingFailed)?;
        let (canonical_size_bytes, content_sha256) = writer.finish();

        Ok(Self {
            request_id,
            request_record,
            usage_fact,
            billing_context,
            rating_context,
            initial_cost_fact,
            credit_settlement,
            credit_transaction,
            credit_balance_projection,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
            canonical_size_bytes,
            content_sha256,
            _sealed: (),
        })
    }

    pub(crate) fn validate_frozen_parts(
        request_id: &RequestRecordId,
        request_record: &RequestRecord,
        usage_fact: Option<&UsageFact>,
        billing_context: Option<&BillingContextSnapshot>,
        rating_context: Option<&RatingContextSnapshot>,
        initial_cost_fact: Option<&CostFactDraft>,
        credit_settlement: Option<&CreditSettlementDraft>,
        credit_transaction: Option<&CreditTransactionDraft>,
        credit_balance_projection: Option<&CreditProjectionMutationDraft>,
        reported_cost_evidence: Option<&ReportedCostEvidence>,
        diagnostic_events: &[DiagnosticEventV3],
    ) -> Result<(), EvidenceEnvelopeValidationError> {
        Self::validate_request_parts(request_id, request_record, usage_fact, diagnostic_events)?;
        validate_billing_context(request_record, usage_fact, billing_context, rating_context)?;
        validate_cost_evidence(
            request_record,
            usage_fact,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
        )?;
        validate_terminal_credit_drafts(
            billing_context,
            initial_cost_fact,
            credit_settlement,
            credit_transaction,
            credit_balance_projection,
        )
    }

    pub fn validate_request_parts(
        request_id: &RequestRecordId,
        request_record: &RequestRecord,
        usage_fact: Option<&UsageFact>,
        diagnostic_events: &[DiagnosticEventV3],
    ) -> Result<(), EvidenceEnvelopeValidationError> {
        if request_id != &request_record.request_id {
            return Err(EvidenceEnvelopeValidationError::RequestIdMismatch);
        }
        validate_actual_response(
            request_record.actual_response_mode,
            request_record.downstream_http_status,
        )
        .map_err(|_| EvidenceEnvelopeValidationError::ActualResponseFactsInvalid)?;
        validate_usage_fact(request_record, usage_fact)?;
        validate_diagnostic_events(request_id, diagnostic_events)
    }

    pub fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub const fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V11
    }

    pub fn request_record(&self) -> &RequestRecord {
        &self.request_record
    }

    pub fn usage_fact(&self) -> Option<&UsageFact> {
        self.usage_fact.as_ref()
    }

    pub fn billing_context(&self) -> Option<&BillingContextSnapshot> {
        self.billing_context.as_ref()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn rating_context(&self) -> Option<&RatingContextSnapshot> {
        self.rating_context.as_ref()
    }

    pub fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
        self.initial_cost_fact.as_ref()
    }

    pub fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
        self.credit_settlement.as_ref()
    }

    pub fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
        self.credit_transaction.as_ref()
    }

    pub fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
        self.credit_balance_projection.as_ref()
    }

    pub fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence> {
        self.reported_cost_evidence.as_ref()
    }

    pub fn diagnostic_events(&self) -> &[DiagnosticEventV3] {
        &self.diagnostic_events
    }

    pub const fn diagnostic_timeline(&self) -> Option<&DiagnosticTimelineV1> {
        None
    }

    pub fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        &self.artifact_initial_manifests
    }

    pub const fn canonical_size_bytes(&self) -> usize {
        self.canonical_size_bytes
    }

    pub fn content_sha256(&self) -> &str {
        &self.content_sha256
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&CanonicalEnvelopeV11::new(
            &self.request_id,
            &self.request_record,
            self.usage_fact.as_ref(),
            self.billing_context.as_ref(),
            self.rating_context.as_ref(),
            self.initial_cost_fact.as_ref(),
            self.credit_settlement.as_ref(),
            self.credit_transaction.as_ref(),
            self.credit_balance_projection.as_ref(),
            self.reported_cost_evidence.as_ref(),
            &self.diagnostic_events,
            &self.artifact_initial_manifests,
        ))
        .expect("canonical V11 test encoding should succeed")
    }
}

/// Immutable envelope for all newly produced request evidence.
///
/// V12 changes only the envelope/request-record projection: nested Artifact,
/// Diagnostic, Usage, Cost, and Billing contracts retain their frozen versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceEnvelopeV12 {
    request_id: RequestRecordId,
    request_record: RequestRecord,
    usage_fact: Option<UsageFact>,
    billing_context: Option<BillingContextSnapshot>,
    rating_context: Option<RatingContextSnapshot>,
    initial_cost_fact: Option<CostFactDraft>,
    credit_settlement: Option<CreditSettlementDraft>,
    credit_transaction: Option<CreditTransactionDraft>,
    credit_balance_projection: Option<CreditProjectionMutationDraft>,
    reported_cost_evidence: Option<ReportedCostEvidence>,
    diagnostic_events: Vec<DiagnosticEventV3>,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    canonical_size_bytes: usize,
    content_sha256: String,
    _sealed: (),
}

impl EvidenceEnvelopeV12 {
    pub fn validate_request_parts(
        request_id: &RequestRecordId,
        request_record: &RequestRecord,
        usage_fact: Option<&UsageFact>,
        diagnostic_events: &[DiagnosticEventV3],
    ) -> Result<(), EvidenceEnvelopeValidationError> {
        EvidenceEnvelopeV11::validate_request_parts(
            request_id,
            request_record,
            usage_fact,
            diagnostic_events,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        let usage_fact = test_usage_fact_for_record(&request_record)?;
        Self::try_new_with_usage_fact(
            request_id,
            request_record,
            usage_fact,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new_with_usage_fact(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        EvidenceEnvelopeV11::validate_request_parts(
            &request_id,
            &request_record,
            usage_fact.as_ref(),
            &diagnostic_events,
        )?;
        let (rating_context, initial_cost_fact, reported_cost_evidence) =
            test_cost_evidence_for_record(&request_record, usage_fact.as_ref())?;
        Self::try_new_with_cost_evidence(
            request_id,
            request_record,
            usage_fact,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new_with_cost_evidence(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        rating_context: Option<RatingContextSnapshot>,
        initial_cost_fact: Option<CostFactDraft>,
        reported_cost_evidence: Option<ReportedCostEvidence>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        Self::try_new_with_billing_evidence(
            request_id,
            request_record,
            usage_fact,
            None,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_new_with_billing_evidence(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        billing_context: Option<BillingContextSnapshot>,
        rating_context: Option<RatingContextSnapshot>,
        initial_cost_fact: Option<CostFactDraft>,
        reported_cost_evidence: Option<ReportedCostEvidence>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        if request_record
            .logical_model
            .as_ref()
            .is_some_and(|snapshot| snapshot.validate().is_err())
        {
            return Err(EvidenceEnvelopeValidationError::LogicalModelSnapshotInvalid);
        }
        let terminal_credit =
            build_terminal_credit_settlement(billing_context.as_ref(), initial_cost_fact.as_ref())?;
        let (credit_settlement, credit_transaction, credit_balance_projection) = terminal_credit
            .map_or((None, None, None), |draft| {
                (
                    Some(draft.settlement),
                    draft.transaction,
                    Some(draft.projection),
                )
            });
        EvidenceEnvelopeV11::validate_frozen_parts(
            &request_id,
            &request_record,
            usage_fact.as_ref(),
            billing_context.as_ref(),
            rating_context.as_ref(),
            initial_cost_fact.as_ref(),
            credit_settlement.as_ref(),
            credit_transaction.as_ref(),
            credit_balance_projection.as_ref(),
            reported_cost_evidence.as_ref(),
            &diagnostic_events,
        )?;
        validate_artifact_initial_manifests(&request_id, &artifact_initial_manifests)?;

        let canonical = CanonicalEnvelopeV12::new(
            &request_id,
            &request_record,
            usage_fact.as_ref(),
            billing_context.as_ref(),
            rating_context.as_ref(),
            initial_cost_fact.as_ref(),
            credit_settlement.as_ref(),
            credit_transaction.as_ref(),
            credit_balance_projection.as_ref(),
            reported_cost_evidence.as_ref(),
            &diagnostic_events,
            &artifact_initial_manifests,
        );
        let mut writer = DigestCountingWriter::default();
        serde_json::to_writer(&mut writer, &canonical)
            .map_err(|_| EvidenceEnvelopeValidationError::CanonicalEncodingFailed)?;
        let (canonical_size_bytes, content_sha256) = writer.finish();

        Ok(Self {
            request_id,
            request_record,
            usage_fact,
            billing_context,
            rating_context,
            initial_cost_fact,
            credit_settlement,
            credit_transaction,
            credit_balance_projection,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
            canonical_size_bytes,
            content_sha256,
            _sealed: (),
        })
    }

    pub fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub const fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V12
    }

    pub fn request_record(&self) -> &RequestRecord {
        &self.request_record
    }

    pub fn usage_fact(&self) -> Option<&UsageFact> {
        self.usage_fact.as_ref()
    }

    pub fn billing_context(&self) -> Option<&BillingContextSnapshot> {
        self.billing_context.as_ref()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn rating_context(&self) -> Option<&RatingContextSnapshot> {
        self.rating_context.as_ref()
    }

    pub fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
        self.initial_cost_fact.as_ref()
    }

    pub fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
        self.credit_settlement.as_ref()
    }

    pub fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
        self.credit_transaction.as_ref()
    }

    pub fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
        self.credit_balance_projection.as_ref()
    }

    pub fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence> {
        self.reported_cost_evidence.as_ref()
    }

    pub fn diagnostic_events(&self) -> &[DiagnosticEventV3] {
        &self.diagnostic_events
    }

    pub const fn diagnostic_timeline(&self) -> Option<&DiagnosticTimelineV1> {
        None
    }

    pub fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        &self.artifact_initial_manifests
    }

    pub const fn canonical_size_bytes(&self) -> usize {
        self.canonical_size_bytes
    }

    pub fn content_sha256(&self) -> &str {
        &self.content_sha256
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&CanonicalEnvelopeV12::new(
            &self.request_id,
            &self.request_record,
            self.usage_fact.as_ref(),
            self.billing_context.as_ref(),
            self.rating_context.as_ref(),
            self.initial_cost_fact.as_ref(),
            self.credit_settlement.as_ref(),
            self.credit_transaction.as_ref(),
            self.credit_balance_projection.as_ref(),
            self.reported_cost_evidence.as_ref(),
            &self.diagnostic_events,
            &self.artifact_initial_manifests,
        ))
        .expect("canonical V12 test encoding should succeed")
    }
}

/// Immutable envelope for the terminal Root/Version/Credential request identity.
///
/// V13 retains the nested V12 contracts and changes only the canonical request
/// projection. The older V11/V12 encoders remain closed and byte-stable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceEnvelopeV13 {
    inner: EvidenceEnvelopeV12,
    diagnostic_timeline: DiagnosticTimelineV1,
    canonical_size_bytes: usize,
    content_sha256: String,
}

impl EvidenceEnvelopeV13 {
    pub fn validate_request_parts(
        request_id: &RequestRecordId,
        request_record: &RequestRecord,
        usage_fact: Option<&UsageFact>,
        diagnostic_events: &[DiagnosticEventV3],
    ) -> Result<(), EvidenceEnvelopeValidationError> {
        EvidenceEnvelopeV12::validate_request_parts(
            request_id,
            request_record,
            usage_fact,
            diagnostic_events,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        let usage_fact = test_usage_fact_for_record(&request_record)?;
        Self::try_new_with_usage_fact(
            request_id,
            request_record,
            usage_fact,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new_with_usage_fact(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        let (rating_context, initial_cost_fact, reported_cost_evidence) =
            test_cost_evidence_for_record(&request_record, usage_fact.as_ref())?;
        Self::try_new_with_cost_evidence(
            request_id,
            request_record,
            usage_fact,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new_with_cost_evidence(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        rating_context: Option<RatingContextSnapshot>,
        initial_cost_fact: Option<CostFactDraft>,
        reported_cost_evidence: Option<ReportedCostEvidence>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        Self::try_new_with_billing_evidence(
            request_id,
            request_record,
            usage_fact,
            None,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_new_with_billing_evidence(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        billing_context: Option<BillingContextSnapshot>,
        rating_context: Option<RatingContextSnapshot>,
        initial_cost_fact: Option<CostFactDraft>,
        reported_cost_evidence: Option<ReportedCostEvidence>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        let inner = EvidenceEnvelopeV12::try_new_with_billing_evidence(
            request_id,
            request_record,
            usage_fact,
            billing_context,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        )?;
        let diagnostic_timeline = DiagnosticTimelineV1::from_final_events(
            inner.request_id.clone(),
            inner.diagnostic_events.clone(),
        )
        .map_err(|_| EvidenceEnvelopeValidationError::DiagnosticTimelineInvalid)?;
        let mut writer = DigestCountingWriter::default();
        serde_json::to_writer(
            &mut writer,
            &CanonicalEnvelopeV13::from_parts(&inner, &diagnostic_timeline),
        )
        .map_err(|_| EvidenceEnvelopeValidationError::CanonicalEncodingFailed)?;
        let (canonical_size_bytes, content_sha256) = writer.finish();
        Ok(Self {
            inner,
            diagnostic_timeline,
            canonical_size_bytes,
            content_sha256,
        })
    }

    pub fn request_id(&self) -> &RequestRecordId {
        self.inner.request_id()
    }

    pub const fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V13
    }

    pub fn request_record(&self) -> &RequestRecord {
        self.inner.request_record()
    }

    pub fn usage_fact(&self) -> Option<&UsageFact> {
        self.inner.usage_fact()
    }

    pub fn billing_context(&self) -> Option<&BillingContextSnapshot> {
        self.inner.billing_context()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn rating_context(&self) -> Option<&RatingContextSnapshot> {
        self.inner.rating_context()
    }

    pub fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
        self.inner.initial_cost_fact()
    }

    pub fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
        self.inner.credit_settlement()
    }

    pub fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
        self.inner.credit_transaction()
    }

    pub fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
        self.inner.credit_balance_projection()
    }

    pub fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence> {
        self.inner.reported_cost_evidence()
    }

    pub fn diagnostic_events(&self) -> &[DiagnosticEventV3] {
        self.diagnostic_timeline.events()
    }

    pub fn diagnostic_timeline(&self) -> Option<&DiagnosticTimelineV1> {
        Some(&self.diagnostic_timeline)
    }

    pub fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        self.inner.artifact_initial_manifests()
    }

    pub const fn canonical_size_bytes(&self) -> usize {
        self.canonical_size_bytes
    }

    pub fn content_sha256(&self) -> &str {
        &self.content_sha256
    }

    pub const fn usd_initial_capture(&self) -> Option<&UsdInitialCapture> {
        None
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&CanonicalEnvelopeV13::from_parts(
            &self.inner,
            &self.diagnostic_timeline,
        ))
        .expect("canonical V13 test encoding should succeed")
    }
}

/// Immutable envelope for terminal evidence that carries the initial USD
/// valuation captured at request completion. V14 delegates every pre-existing
/// projection to V13 and adds one new canonical field, leaving V11-V13 byte
/// encoders untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceEnvelopeV14 {
    inner: EvidenceEnvelopeV13,
    usd_initial_capture: Option<UsdInitialCapture>,
    canonical_size_bytes: usize,
    content_sha256: String,
}

impl EvidenceEnvelopeV14 {
    #[cfg(any(test, feature = "test-support"))]
    pub fn try_new(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        let usage_fact = test_usage_fact_for_record(&request_record)?;
        let (rating_context, initial_cost_fact, reported_cost_evidence) =
            test_cost_evidence_for_record(&request_record, usage_fact.as_ref())?;
        Self::try_new_with_usd_capture(
            request_id,
            request_record,
            usage_fact,
            None,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
            None,
            diagnostic_events,
            artifact_initial_manifests,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn try_new_with_usd_capture(
        request_id: RequestRecordId,
        request_record: RequestRecord,
        usage_fact: Option<UsageFact>,
        billing_context: Option<BillingContextSnapshot>,
        rating_context: Option<RatingContextSnapshot>,
        initial_cost_fact: Option<CostFactDraft>,
        reported_cost_evidence: Option<ReportedCostEvidence>,
        usd_initial_capture: Option<UsdInitialCapture>,
        diagnostic_events: Vec<DiagnosticEventV3>,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        let inner = EvidenceEnvelopeV13::try_new_with_billing_evidence(
            request_id,
            request_record,
            usage_fact,
            billing_context,
            rating_context,
            initial_cost_fact,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        )?;
        validate_usd_initial_capture(inner.initial_cost_fact(), usd_initial_capture.as_ref())?;
        let mut writer = DigestCountingWriter::default();
        serde_json::to_writer(
            &mut writer,
            &CanonicalEnvelopeV14::from_parts(&inner, usd_initial_capture.as_ref()),
        )
        .map_err(|_| EvidenceEnvelopeValidationError::CanonicalEncodingFailed)?;
        let (canonical_size_bytes, content_sha256) = writer.finish();
        Ok(Self {
            inner,
            usd_initial_capture,
            canonical_size_bytes,
            content_sha256,
        })
    }

    pub fn request_id(&self) -> &RequestRecordId {
        self.inner.request_id()
    }

    pub const fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V14
    }

    pub fn request_record(&self) -> &RequestRecord {
        self.inner.request_record()
    }

    pub fn usage_fact(&self) -> Option<&UsageFact> {
        self.inner.usage_fact()
    }

    pub fn billing_context(&self) -> Option<&BillingContextSnapshot> {
        self.inner.billing_context()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn rating_context(&self) -> Option<&RatingContextSnapshot> {
        self.inner.rating_context()
    }

    pub fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
        self.inner.initial_cost_fact()
    }

    pub fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
        self.inner.credit_settlement()
    }

    pub fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
        self.inner.credit_transaction()
    }

    pub fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
        self.inner.credit_balance_projection()
    }

    pub fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence> {
        self.inner.reported_cost_evidence()
    }

    pub fn usd_initial_capture(&self) -> Option<&UsdInitialCapture> {
        self.usd_initial_capture.as_ref()
    }

    pub fn diagnostic_events(&self) -> &[DiagnosticEventV3] {
        self.inner.diagnostic_events()
    }

    pub fn diagnostic_timeline(&self) -> Option<&DiagnosticTimelineV1> {
        self.inner.diagnostic_timeline()
    }

    pub fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        self.inner.artifact_initial_manifests()
    }

    pub const fn canonical_size_bytes(&self) -> usize {
        self.canonical_size_bytes
    }

    pub fn content_sha256(&self) -> &str {
        &self.content_sha256
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&CanonicalEnvelopeV14::from_parts(
            &self.inner,
            self.usd_initial_capture.as_ref(),
        ))
        .expect("canonical V14 test encoding should succeed")
    }
}

mod sealed {
    pub trait EvidenceEnvelopePayloadSealed {}
}

/// Common read-only persistence surface for the closed V11/V12/V13 envelope set.
pub trait EvidenceEnvelopePayload: sealed::EvidenceEnvelopePayloadSealed {
    fn request_id(&self) -> &RequestRecordId;
    fn schema_version(&self) -> u32;
    fn request_record(&self) -> &RequestRecord;
    fn usage_fact(&self) -> Option<&UsageFact>;
    fn billing_context(&self) -> Option<&BillingContextSnapshot>;
    fn initial_cost_fact(&self) -> Option<&CostFactDraft>;
    fn usd_initial_capture(&self) -> Option<&UsdInitialCapture>;
    fn credit_settlement(&self) -> Option<&CreditSettlementDraft>;
    fn credit_transaction(&self) -> Option<&CreditTransactionDraft>;
    fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft>;
    fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence>;
    fn diagnostic_events(&self) -> &[DiagnosticEventV3];
    fn diagnostic_timeline(&self) -> Option<&DiagnosticTimelineV1>;
    fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4];
    fn canonical_size_bytes(&self) -> usize;
    fn content_sha256(&self) -> &str;
}

macro_rules! impl_envelope_payload {
    ($type:ty) => {
        impl sealed::EvidenceEnvelopePayloadSealed for $type {}

        impl EvidenceEnvelopePayload for $type {
            fn request_id(&self) -> &RequestRecordId {
                self.request_id()
            }
            fn schema_version(&self) -> u32 {
                self.schema_version()
            }
            fn request_record(&self) -> &RequestRecord {
                self.request_record()
            }
            fn usage_fact(&self) -> Option<&UsageFact> {
                self.usage_fact()
            }
            fn billing_context(&self) -> Option<&BillingContextSnapshot> {
                self.billing_context()
            }
            fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
                self.initial_cost_fact()
            }
            fn usd_initial_capture(&self) -> Option<&UsdInitialCapture> {
                None
            }
            fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
                self.credit_settlement()
            }
            fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
                self.credit_transaction()
            }
            fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
                self.credit_balance_projection()
            }
            fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence> {
                self.reported_cost_evidence()
            }
            fn diagnostic_events(&self) -> &[DiagnosticEventV3] {
                self.diagnostic_events()
            }
            fn diagnostic_timeline(&self) -> Option<&DiagnosticTimelineV1> {
                self.diagnostic_timeline()
            }
            fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
                self.artifact_initial_manifests()
            }
            fn canonical_size_bytes(&self) -> usize {
                self.canonical_size_bytes()
            }
            fn content_sha256(&self) -> &str {
                self.content_sha256()
            }
        }
    };
}

impl_envelope_payload!(EvidenceEnvelopeV11);
impl_envelope_payload!(EvidenceEnvelopeV12);
impl_envelope_payload!(EvidenceEnvelopeV13);

impl sealed::EvidenceEnvelopePayloadSealed for EvidenceEnvelopeV14 {}

impl EvidenceEnvelopePayload for EvidenceEnvelopeV14 {
    fn request_id(&self) -> &RequestRecordId {
        self.request_id()
    }
    fn schema_version(&self) -> u32 {
        self.schema_version()
    }
    fn request_record(&self) -> &RequestRecord {
        self.request_record()
    }
    fn usage_fact(&self) -> Option<&UsageFact> {
        self.usage_fact()
    }
    fn billing_context(&self) -> Option<&BillingContextSnapshot> {
        self.billing_context()
    }
    fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
        self.initial_cost_fact()
    }
    fn usd_initial_capture(&self) -> Option<&UsdInitialCapture> {
        self.usd_initial_capture()
    }
    fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
        self.credit_settlement()
    }
    fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
        self.credit_transaction()
    }
    fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
        self.credit_balance_projection()
    }
    fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence> {
        self.reported_cost_evidence()
    }
    fn diagnostic_events(&self) -> &[DiagnosticEventV3] {
        self.diagnostic_events()
    }
    fn diagnostic_timeline(&self) -> Option<&DiagnosticTimelineV1> {
        self.diagnostic_timeline()
    }
    fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        self.artifact_initial_manifests()
    }
    fn canonical_size_bytes(&self) -> usize {
        self.canonical_size_bytes()
    }
    fn content_sha256(&self) -> &str {
        self.content_sha256()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionedEvidenceEnvelope {
    V11(EvidenceEnvelopeV11),
    V12(EvidenceEnvelopeV12),
    V13(EvidenceEnvelopeV13),
    V14(EvidenceEnvelopeV14),
}

impl From<EvidenceEnvelopeV11> for VersionedEvidenceEnvelope {
    fn from(value: EvidenceEnvelopeV11) -> Self {
        Self::V11(value)
    }
}

impl From<EvidenceEnvelopeV12> for VersionedEvidenceEnvelope {
    fn from(value: EvidenceEnvelopeV12) -> Self {
        Self::V12(value)
    }
}

impl From<EvidenceEnvelopeV13> for VersionedEvidenceEnvelope {
    fn from(value: EvidenceEnvelopeV13) -> Self {
        Self::V13(value)
    }
}

impl From<EvidenceEnvelopeV14> for VersionedEvidenceEnvelope {
    fn from(value: EvidenceEnvelopeV14) -> Self {
        Self::V14(value)
    }
}

impl sealed::EvidenceEnvelopePayloadSealed for VersionedEvidenceEnvelope {}

impl EvidenceEnvelopePayload for VersionedEvidenceEnvelope {
    fn request_id(&self) -> &RequestRecordId {
        match self {
            Self::V11(v) => v.request_id(),
            Self::V12(v) => v.request_id(),
            Self::V13(v) => v.request_id(),
            Self::V14(v) => v.request_id(),
        }
    }
    fn schema_version(&self) -> u32 {
        match self {
            Self::V11(v) => v.schema_version(),
            Self::V12(v) => v.schema_version(),
            Self::V13(v) => v.schema_version(),
            Self::V14(v) => v.schema_version(),
        }
    }
    fn request_record(&self) -> &RequestRecord {
        match self {
            Self::V11(v) => v.request_record(),
            Self::V12(v) => v.request_record(),
            Self::V13(v) => v.request_record(),
            Self::V14(v) => v.request_record(),
        }
    }
    fn usage_fact(&self) -> Option<&UsageFact> {
        match self {
            Self::V11(v) => v.usage_fact(),
            Self::V12(v) => v.usage_fact(),
            Self::V13(v) => v.usage_fact(),
            Self::V14(v) => v.usage_fact(),
        }
    }
    fn billing_context(&self) -> Option<&BillingContextSnapshot> {
        match self {
            Self::V11(v) => v.billing_context(),
            Self::V12(v) => v.billing_context(),
            Self::V13(v) => v.billing_context(),
            Self::V14(v) => v.billing_context(),
        }
    }
    fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
        match self {
            Self::V11(v) => v.initial_cost_fact(),
            Self::V12(v) => v.initial_cost_fact(),
            Self::V13(v) => v.initial_cost_fact(),
            Self::V14(v) => v.initial_cost_fact(),
        }
    }
    fn usd_initial_capture(&self) -> Option<&UsdInitialCapture> {
        match self {
            Self::V11(v) => v.usd_initial_capture(),
            Self::V12(v) => v.usd_initial_capture(),
            Self::V13(v) => v.usd_initial_capture(),
            Self::V14(v) => v.usd_initial_capture(),
        }
    }
    fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
        match self {
            Self::V11(v) => v.credit_settlement(),
            Self::V12(v) => v.credit_settlement(),
            Self::V13(v) => v.credit_settlement(),
            Self::V14(v) => v.credit_settlement(),
        }
    }
    fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
        match self {
            Self::V11(v) => v.credit_transaction(),
            Self::V12(v) => v.credit_transaction(),
            Self::V13(v) => v.credit_transaction(),
            Self::V14(v) => v.credit_transaction(),
        }
    }
    fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
        match self {
            Self::V11(v) => v.credit_balance_projection(),
            Self::V12(v) => v.credit_balance_projection(),
            Self::V13(v) => v.credit_balance_projection(),
            Self::V14(v) => v.credit_balance_projection(),
        }
    }
    fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence> {
        match self {
            Self::V11(v) => v.reported_cost_evidence(),
            Self::V12(v) => v.reported_cost_evidence(),
            Self::V13(v) => v.reported_cost_evidence(),
            Self::V14(v) => v.reported_cost_evidence(),
        }
    }
    fn diagnostic_events(&self) -> &[DiagnosticEventV3] {
        match self {
            Self::V11(v) => v.diagnostic_events(),
            Self::V12(v) => v.diagnostic_events(),
            Self::V13(v) => v.diagnostic_events(),
            Self::V14(v) => v.diagnostic_events(),
        }
    }
    fn diagnostic_timeline(&self) -> Option<&DiagnosticTimelineV1> {
        match self {
            Self::V11(v) => v.diagnostic_timeline(),
            Self::V12(v) => v.diagnostic_timeline(),
            Self::V13(v) => v.diagnostic_timeline(),
            Self::V14(v) => v.diagnostic_timeline(),
        }
    }
    fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        match self {
            Self::V11(v) => v.artifact_initial_manifests(),
            Self::V12(v) => v.artifact_initial_manifests(),
            Self::V13(v) => v.artifact_initial_manifests(),
            Self::V14(v) => v.artifact_initial_manifests(),
        }
    }
    fn canonical_size_bytes(&self) -> usize {
        match self {
            Self::V11(v) => v.canonical_size_bytes(),
            Self::V12(v) => v.canonical_size_bytes(),
            Self::V13(v) => v.canonical_size_bytes(),
            Self::V14(v) => v.canonical_size_bytes(),
        }
    }
    fn content_sha256(&self) -> &str {
        match self {
            Self::V11(v) => v.content_sha256(),
            Self::V12(v) => v.content_sha256(),
            Self::V13(v) => v.content_sha256(),
            Self::V14(v) => v.content_sha256(),
        }
    }
}

impl VersionedEvidenceEnvelope {
    pub fn request_id(&self) -> &RequestRecordId {
        EvidenceEnvelopePayload::request_id(self)
    }
    pub fn schema_version(&self) -> u32 {
        EvidenceEnvelopePayload::schema_version(self)
    }
    pub fn request_record(&self) -> &RequestRecord {
        EvidenceEnvelopePayload::request_record(self)
    }
    pub fn usage_fact(&self) -> Option<&UsageFact> {
        EvidenceEnvelopePayload::usage_fact(self)
    }
    pub fn billing_context(&self) -> Option<&BillingContextSnapshot> {
        EvidenceEnvelopePayload::billing_context(self)
    }
    pub fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
        EvidenceEnvelopePayload::initial_cost_fact(self)
    }
    pub fn usd_initial_capture(&self) -> Option<&UsdInitialCapture> {
        EvidenceEnvelopePayload::usd_initial_capture(self)
    }
    pub fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
        EvidenceEnvelopePayload::credit_settlement(self)
    }
    pub fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
        EvidenceEnvelopePayload::credit_transaction(self)
    }
    pub fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
        EvidenceEnvelopePayload::credit_balance_projection(self)
    }
    pub fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence> {
        EvidenceEnvelopePayload::reported_cost_evidence(self)
    }
    pub fn diagnostic_events(&self) -> &[DiagnosticEventV3] {
        EvidenceEnvelopePayload::diagnostic_events(self)
    }
    pub fn diagnostic_timeline(&self) -> Option<&DiagnosticTimelineV1> {
        EvidenceEnvelopePayload::diagnostic_timeline(self)
    }
    pub fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        EvidenceEnvelopePayload::artifact_initial_manifests(self)
    }
    pub fn canonical_size_bytes(&self) -> usize {
        EvidenceEnvelopePayload::canonical_size_bytes(self)
    }
    pub fn content_sha256(&self) -> &str {
        EvidenceEnvelopePayload::content_sha256(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EvidenceEnvelopeValidationError {
    #[error("evidence envelope request_id does not match RequestRecord")]
    RequestIdMismatch,
    #[error("evidence envelope RequestRecord actual response facts are invalid")]
    ActualResponseFactsInvalid,
    #[error("evidence envelope V11 cannot contain a Logical Model snapshot")]
    LogicalModelSnapshotUnsupportedByV11,
    #[error("evidence envelope V12 Logical Model snapshot is invalid")]
    LogicalModelSnapshotInvalid,
    #[error("evidence envelope UsageFact is incompatible with the immutable request facts")]
    UsageFactInvalid,
    #[error("evidence envelope BillingContext is incompatible with the immutable request facts")]
    BillingContextInvalid,
    #[error("evidence envelope rating context is incompatible with the immutable request facts")]
    RatingContextInvalid,
    #[error("evidence envelope initial CostFact is missing or does not match deterministic rating")]
    InitialCostFactInvalid,
    #[error("evidence envelope initial USD capture is missing or does not match the CostFact")]
    UsdInitialCaptureInvalid,
    #[error("evidence envelope terminal credit settlement draft is invalid")]
    CreditSettlementInvalid,
    #[error("evidence envelope reported cost evidence presence is invalid")]
    ReportedCostEvidenceInvalid,
    #[error("evidence envelope diagnostic event count exceeds the V3 collection bound")]
    DiagnosticEventCountTooLarge,
    #[error("evidence envelope diagnostic event request_id does not match the envelope")]
    DiagnosticEventRequestIdMismatch,
    #[error("evidence envelope diagnostic event sequence is not contiguous from one")]
    DiagnosticEventSequenceInvalid,
    #[error("evidence envelope diagnostic event schema version is unsupported")]
    UnsupportedDiagnosticEventVersion,
    #[error("evidence envelope Diagnostic Timeline payload or projections are invalid")]
    DiagnosticTimelineInvalid,
    #[error("evidence envelope diagnostic event kind/scope/detail mapping is invalid")]
    DiagnosticEventMappingInvalid,
    #[error("evidence envelope collection truncation event must be unique and last")]
    DiagnosticTruncationInvalid,
    #[error("evidence envelope artifact initial manifest count exceeds the V4 collection bound")]
    ArtifactInitialManifestCountTooLarge,
    #[error("evidence envelope artifact initial manifest is invalid")]
    ArtifactInitialManifestInvalid,
    #[error("evidence envelope artifact initial manifest request_id does not match the envelope")]
    ArtifactInitialManifestRequestIdMismatch,
    #[error("evidence envelope artifact initial manifest kind is duplicated")]
    ArtifactInitialManifestKindDuplicate,
    #[error("evidence envelope artifact initial manifests are not in canonical kind order")]
    ArtifactInitialManifestOrderInvalid,
    #[error("evidence envelope canonical encoding failed")]
    CanonicalEncodingFailed,
}

fn validate_usd_initial_capture(
    initial_cost_fact: Option<&CostFactDraft>,
    capture: Option<&UsdInitialCapture>,
) -> Result<(), EvidenceEnvelopeValidationError> {
    let Some(capture) = capture else {
        return Ok(());
    };
    let source = capture.source();
    let Some(initial_cost_fact) = initial_cost_fact else {
        return capture
            .valuation()
            .available()
            .is_none()
            .then_some(())
            .ok_or(EvidenceEnvelopeValidationError::UsdInitialCaptureInvalid);
    };
    if source.rating_fingerprint() != initial_cost_fact.input_fingerprint() {
        return Err(EvidenceEnvelopeValidationError::UsdInitialCaptureInvalid);
    }
    if initial_cost_fact
        .context()
        .is_some_and(|context| source.pricing_at() != context.pricing_at())
    {
        return Err(EvidenceEnvelopeValidationError::UsdInitialCaptureInvalid);
    }
    let money = initial_cost_fact
        .calculated()
        .or_else(|| initial_cost_fact.known_subtotal());
    if let Some(money) = money {
        if source.currency() != Some(&money.currency)
            || source.amount_picos() != Some(money.amount_picos)
        {
            return Err(EvidenceEnvelopeValidationError::UsdInitialCaptureInvalid);
        }
    } else if capture.valuation().available().is_some() {
        return Err(EvidenceEnvelopeValidationError::UsdInitialCaptureInvalid);
    }
    Ok(())
}

fn validate_usage_fact(
    request_record: &RequestRecord,
    usage_fact: Option<&UsageFact>,
) -> Result<(), EvidenceEnvelopeValidationError> {
    if (request_record.upstream_outcome == UpstreamOutcome::NotDispatched) != usage_fact.is_none() {
        return Err(EvidenceEnvelopeValidationError::UsageFactInvalid);
    }
    let Some(usage_fact) = usage_fact else {
        return Ok(());
    };
    let protocol = request_record
        .target
        .as_ref()
        .and_then(|target| target.source.as_ref())
        .map(|source| source.upstream_protocol)
        .ok_or(EvidenceEnvelopeValidationError::UsageFactInvalid)?;
    let profile = UsageProducerProfile::for_request(protocol, request_record.operation)
        .map_err(|_| EvidenceEnvelopeValidationError::UsageFactInvalid)?;
    usage_fact
        .validate_for_profile(profile)
        .map_err(|_| EvidenceEnvelopeValidationError::UsageFactInvalid)
}

fn validate_billing_context(
    request_record: &RequestRecord,
    usage_fact: Option<&UsageFact>,
    billing_context: Option<&BillingContextSnapshot>,
    rating_context: Option<&RatingContextSnapshot>,
) -> Result<(), EvidenceEnvelopeValidationError> {
    let Some(context) = billing_context else {
        // Legacy constructors remain available to focused envelope/database
        // tests; the production finalizer always uses billing evidence.
        return Ok(());
    };
    if usage_fact.is_none() {
        return Err(EvidenceEnvelopeValidationError::BillingContextInvalid);
    }
    // `pricing_at` is the exact wall-clock instant captured in the synchronous
    // dispatch callback. Request timing offsets deliberately use the monotonic
    // clock, so reconstructing a wall-clock instant from `received_at` and an
    // offset is not exact. The dispatch marker proves the request was sent;
    // the frozen RatingContext below proves the pricing instant and target.
    if context.schema_version != BILLING_CONTEXT_SCHEMA_VERSION
        || request_record.timing.upstream_request_sent_at != Some(context.pricing_at)
    {
        return Err(EvidenceEnvelopeValidationError::BillingContextInvalid);
    }
    match context.billing_mode {
        BillingMode::Free => {
            if context.rating_context.is_some()
                || context.fx.is_some()
                || context.credit.is_some()
                || rating_context.is_some()
            {
                return Err(EvidenceEnvelopeValidationError::BillingContextInvalid);
            }
        }
        BillingMode::Metered => {
            let frozen_rating = context
                .rating_context
                .as_ref()
                .ok_or(EvidenceEnvelopeValidationError::BillingContextInvalid)?;
            let fx = context
                .fx
                .as_ref()
                .ok_or(EvidenceEnvelopeValidationError::BillingContextInvalid)?;
            let credit = context
                .credit
                .as_ref()
                .ok_or(EvidenceEnvelopeValidationError::BillingContextInvalid)?;
            let target = request_record
                .target
                .as_ref()
                .ok_or(EvidenceEnvelopeValidationError::BillingContextInvalid)?;
            let source = target
                .source
                .as_ref()
                .ok_or(EvidenceEnvelopeValidationError::BillingContextInvalid)?;
            let version = frozen_rating
                .version()
                .ok_or(EvidenceEnvelopeValidationError::BillingContextInvalid)?;
            if rating_context != Some(frozen_rating)
                || frozen_rating.pricing_at() != context.pricing_at
                || frozen_rating.provider_id() != target.provider.id
                || frozen_rating.model_id() != target.model.id
                || frozen_rating.upstream_source_id() != source.id
                || credit.facts.api_key_id != request_record.api_key.id
                || fx.source_currency != *version.currency()
                || fx.account_currency.as_str() != credit.facts.currency.as_str()
            {
                return Err(EvidenceEnvelopeValidationError::BillingContextInvalid);
            }
        }
    }
    Ok(())
}

fn validate_cost_evidence(
    request_record: &RequestRecord,
    usage_fact: Option<&UsageFact>,
    rating_context: Option<&RatingContextSnapshot>,
    initial_cost_fact: Option<&CostFactDraft>,
    reported_cost_evidence: Option<&ReportedCostEvidence>,
) -> Result<(), EvidenceEnvelopeValidationError> {
    let Some(usage_fact) = usage_fact else {
        if rating_context.is_some()
            || initial_cost_fact.is_some()
            || reported_cost_evidence.is_some()
        {
            return Err(EvidenceEnvelopeValidationError::InitialCostFactInvalid);
        }
        return Ok(());
    };

    let fact = initial_cost_fact.ok_or(EvidenceEnvelopeValidationError::InitialCostFactInvalid)?;
    if fact.billing_mode() == BillingMode::Free {
        if rating_context.is_some() {
            return Err(EvidenceEnvelopeValidationError::RatingContextInvalid);
        }
        let expected =
            rate_model_free_cost_fact(usage_fact, rating_request_outcome(request_record))
                .map_err(|_| EvidenceEnvelopeValidationError::InitialCostFactInvalid)?;
        if fact != &expected {
            return Err(EvidenceEnvelopeValidationError::InitialCostFactInvalid);
        }
        return Ok(());
    }

    match usage_fact.billability() {
        UsageBillability::Billable => {
            let context =
                rating_context.ok_or(EvidenceEnvelopeValidationError::RatingContextInvalid)?;
            let target = request_record
                .target
                .as_ref()
                .ok_or(EvidenceEnvelopeValidationError::RatingContextInvalid)?;
            let source = target
                .source
                .as_ref()
                .ok_or(EvidenceEnvelopeValidationError::RatingContextInvalid)?;
            if context.provider_id() != target.provider.id
                || context.model_id() != target.model.id
                || context.upstream_source_id() != source.id
            {
                return Err(EvidenceEnvelopeValidationError::RatingContextInvalid);
            }
        }
        UsageBillability::NotBillable if rating_context.is_some() => {
            return Err(EvidenceEnvelopeValidationError::RatingContextInvalid);
        }
        UsageBillability::NotBillable => {}
    }

    let expected = rate_cost_fact(RatingEngineInput {
        request_outcome: rating_request_outcome(request_record),
        usage: usage_fact,
        context: rating_context,
    })
    .map_err(|_| EvidenceEnvelopeValidationError::InitialCostFactInvalid)?;
    if fact != &expected {
        return Err(EvidenceEnvelopeValidationError::InitialCostFactInvalid);
    }
    Ok(())
}

pub fn build_initial_cost_fact(
    request_record: &RequestRecord,
    usage_fact: Option<&UsageFact>,
    billing_context: Option<&BillingContextSnapshot>,
    rating_context: Option<&RatingContextSnapshot>,
) -> Result<Option<CostFactDraft>, EvidenceEnvelopeValidationError> {
    usage_fact
        .map(|usage| {
            match billing_context.map(|context| context.billing_mode) {
                Some(BillingMode::Free) => {
                    rate_model_free_cost_fact(usage, rating_request_outcome(request_record))
                }
                Some(BillingMode::Metered) | None => rate_cost_fact(RatingEngineInput {
                    request_outcome: rating_request_outcome(request_record),
                    usage,
                    context: rating_context,
                }),
            }
            .map_err(|_| EvidenceEnvelopeValidationError::InitialCostFactInvalid)
        })
        .transpose()
}

pub fn build_terminal_credit_settlement(
    billing_context: Option<&BillingContextSnapshot>,
    initial_cost_fact: Option<&CostFactDraft>,
) -> Result<Option<TerminalCreditSettlementDraft>, EvidenceEnvelopeValidationError> {
    let Some(context) = billing_context else {
        return Ok(None);
    };
    let Some(fact) = initial_cost_fact else {
        return Ok(None);
    };
    match context.billing_mode {
        BillingMode::Free => return Ok(None),
        BillingMode::Metered if fact.status() == RatingStatus::NotBillable => return Ok(None),
        BillingMode::Metered => {}
    }
    let fx = context
        .fx
        .as_ref()
        .ok_or(EvidenceEnvelopeValidationError::CreditSettlementInvalid)?;
    let credit = context
        .credit
        .as_ref()
        .ok_or(EvidenceEnvelopeValidationError::CreditSettlementInvalid)?;
    let source_amount = match fact.status() {
        RatingStatus::Rated => fact.calculated(),
        RatingStatus::PartiallyRated => fact.known_subtotal(),
        RatingStatus::Unrated | RatingStatus::RatingFailed => None,
        RatingStatus::NotBillable => unreachable!("not-billable facts returned above"),
    };
    if source_amount.is_some_and(|money| money.currency != fx.source_currency) {
        return Err(EvidenceEnvelopeValidationError::CreditSettlementInvalid);
    }
    TerminalCreditSettlementDraft::from_metered_cost(
        credit.facts.api_key_id,
        credit.facts.account_id,
        fx.fact_id,
        credit.facts.currency,
        fx.ratio,
        fact.status(),
        source_amount.map(|money| money.amount_picos),
    )
    .map(Some)
    .map_err(|_| EvidenceEnvelopeValidationError::CreditSettlementInvalid)
}

fn validate_terminal_credit_drafts(
    billing_context: Option<&BillingContextSnapshot>,
    initial_cost_fact: Option<&CostFactDraft>,
    credit_settlement: Option<&CreditSettlementDraft>,
    credit_transaction: Option<&CreditTransactionDraft>,
    credit_balance_projection: Option<&CreditProjectionMutationDraft>,
) -> Result<(), EvidenceEnvelopeValidationError> {
    match build_terminal_credit_settlement(billing_context, initial_cost_fact)? {
        None if credit_settlement.is_none()
            && credit_transaction.is_none()
            && credit_balance_projection.is_none() =>
        {
            Ok(())
        }
        Some(expected)
            if credit_settlement == Some(&expected.settlement)
                && credit_transaction == expected.transaction.as_ref()
                && credit_balance_projection == Some(&expected.projection) =>
        {
            Ok(())
        }
        _ => Err(EvidenceEnvelopeValidationError::CreditSettlementInvalid),
    }
}

pub fn rating_request_outcome(record: &RequestRecord) -> RatingRequestOutcome {
    match record.outcome.status {
        crate::enums::RequestRecordStatus::Success => RatingRequestOutcome::Succeeded,
        crate::enums::RequestRecordStatus::Cancelled => RatingRequestOutcome::Cancelled,
        crate::enums::RequestRecordStatus::Error
            if record.upstream_outcome == UpstreamOutcome::Indeterminate =>
        {
            RatingRequestOutcome::Indeterminate
        }
        crate::enums::RequestRecordStatus::Error => RatingRequestOutcome::Failed,
    }
}

#[cfg(any(test, feature = "test-support"))]
fn test_usage_fact_for_record(
    request_record: &RequestRecord,
) -> Result<Option<UsageFact>, EvidenceEnvelopeValidationError> {
    if request_record.upstream_outcome == UpstreamOutcome::NotDispatched {
        return Ok(None);
    }
    let protocol = request_record
        .target
        .as_ref()
        .and_then(|target| target.source.as_ref())
        .map(|source| source.upstream_protocol)
        .ok_or(EvidenceEnvelopeValidationError::UsageFactInvalid)?;
    let profile = UsageProducerProfile::for_request(protocol, request_record.operation)
        .map_err(|_| EvidenceEnvelopeValidationError::UsageFactInvalid)?;
    let mut observation = crate::usage::UsageObservation::dispatched(profile);
    observation
        .observe_meter(
            crate::usage::UsageMeter::ImageInputCount,
            0,
            crate::usage::UsageEvidenceSource::DerivedExact,
        )
        .map_err(|_| EvidenceEnvelopeValidationError::UsageFactInvalid)?;
    UsageFact::freeze(observation, crate::usage::UsageFinality::NonFinal)
        .map(|frozen| Some(frozen.fact))
        .map_err(|_| EvidenceEnvelopeValidationError::UsageFactInvalid)
}

#[cfg(any(test, feature = "test-support"))]
pub fn test_cost_evidence_for_record(
    request_record: &RequestRecord,
    usage_fact: Option<&UsageFact>,
) -> Result<
    (
        Option<RatingContextSnapshot>,
        Option<CostFactDraft>,
        Option<ReportedCostEvidence>,
    ),
    EvidenceEnvelopeValidationError,
> {
    let Some(usage_fact) = usage_fact else {
        return Ok((None, None, None));
    };
    let rating_context = if usage_fact.billability() == UsageBillability::Billable {
        let target = request_record
            .target
            .as_ref()
            .ok_or(EvidenceEnvelopeValidationError::RatingContextInvalid)?;
        let source = target
            .source
            .as_ref()
            .ok_or(EvidenceEnvelopeValidationError::RatingContextInvalid)?;
        let pricing_at = request_record
            .timing
            .upstream_request_sent_at
            .ok_or(EvidenceEnvelopeValidationError::RatingContextInvalid)?;
        Some(
            RatingContextSnapshot::try_new(
                pricing_at,
                target.provider.id,
                target.model.id,
                source.id,
                None,
                None,
                None,
                crate::cost::rating::history::RatingContextState::MissingBinding,
            )
            .map_err(|_| EvidenceEnvelopeValidationError::RatingContextInvalid)?,
        )
    } else {
        None
    };
    let cost_fact = rate_cost_fact(RatingEngineInput {
        request_outcome: rating_request_outcome(request_record),
        usage: usage_fact,
        context: rating_context.as_ref(),
    })
    .map_err(|_| EvidenceEnvelopeValidationError::InitialCostFactInvalid)?;
    let reported = ReportedCostEvidence::try_new(
        crate::cost::rating::history::ReportedCostProfile::None,
        crate::cost::rating::history::ReportedCostState::Absent,
        None,
        None,
        None,
        None,
        None,
        request_record.timing.completed_at,
    )
    .map_err(|_| EvidenceEnvelopeValidationError::ReportedCostEvidenceInvalid)?;
    Ok((rating_context, Some(cost_fact), Some(reported)))
}

fn validate_artifact_initial_manifests(
    request_id: &RequestRecordId,
    manifests: &[ArtifactInitialManifestV4],
) -> Result<(), EvidenceEnvelopeValidationError> {
    if manifests.len() > MAX_ARTIFACT_INITIAL_MANIFESTS_V4 {
        return Err(EvidenceEnvelopeValidationError::ArtifactInitialManifestCountTooLarge);
    }

    let mut previous_kind: Option<ArtifactKindV4> = None;
    for manifest in manifests {
        manifest
            .validate()
            .map_err(|_| EvidenceEnvelopeValidationError::ArtifactInitialManifestInvalid)?;
        if manifest.request_id() != request_id {
            return Err(EvidenceEnvelopeValidationError::ArtifactInitialManifestRequestIdMismatch);
        }
        if let Some(previous_kind) = previous_kind {
            if previous_kind == manifest.artifact_kind() {
                return Err(EvidenceEnvelopeValidationError::ArtifactInitialManifestKindDuplicate);
            }
            if previous_kind.canonical_order() > manifest.artifact_kind().canonical_order() {
                return Err(EvidenceEnvelopeValidationError::ArtifactInitialManifestOrderInvalid);
            }
        }
        previous_kind = Some(manifest.artifact_kind());
    }
    Ok(())
}

fn validate_diagnostic_events(
    request_id: &RequestRecordId,
    events: &[DiagnosticEventV3],
) -> Result<(), EvidenceEnvelopeValidationError> {
    if events.len() > MAX_DIAGNOSTIC_EVENTS_V3 {
        return Err(EvidenceEnvelopeValidationError::DiagnosticEventCountTooLarge);
    }
    let mut truncation_seen = false;
    for (index, event) in events.iter().enumerate() {
        if event.request_id() != request_id {
            return Err(EvidenceEnvelopeValidationError::DiagnosticEventRequestIdMismatch);
        }
        if usize::from(event.sequence()) != index + 1 {
            return Err(EvidenceEnvelopeValidationError::DiagnosticEventSequenceInvalid);
        }
        if event.event_schema_version() != super::DIAGNOSTIC_EVENT_SCHEMA_VERSION_V3 {
            return Err(EvidenceEnvelopeValidationError::UnsupportedDiagnosticEventVersion);
        }
        if event.scope() != event.detail().scope() || event.kind() != event.detail().kind() {
            return Err(EvidenceEnvelopeValidationError::DiagnosticEventMappingInvalid);
        }
        if event.kind() == DiagnosticEventKindV3::CollectionTruncated {
            if truncation_seen || index + 1 != events.len() {
                return Err(EvidenceEnvelopeValidationError::DiagnosticTruncationInvalid);
            }
            truncation_seen = true;
        }
    }
    Ok(())
}

#[derive(Default)]
struct DigestCountingWriter {
    digest: Sha256,
    bytes: usize,
}

impl DigestCountingWriter {
    fn finish(self) -> (usize, String) {
        (self.bytes, format!("{:x}", self.digest.finalize()))
    }
}

impl Write for DigestCountingWriter {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(buffer.len())
            .ok_or_else(|| std::io::Error::other("canonical evidence size overflow"))?;
        self.digest.update(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Serialize)]
struct CanonicalEnvelopeV11<'a> {
    schema_version: u32,
    request_id: &'a str,
    request_record: CanonicalRequestRecordV11<'a>,
    usage_fact: Option<&'a UsageFact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    billing_context: Option<&'a BillingContextSnapshot>,
    rating_context: Option<&'a RatingContextSnapshot>,
    cost_fact: Option<&'a CostFactDraft>,
    credit_settlement: Option<&'a CreditSettlementDraft>,
    credit_transaction: Option<&'a CreditTransactionDraft>,
    credit_balance_projection: Option<&'a CreditProjectionMutationDraft>,
    reported_cost_evidence: Option<&'a ReportedCostEvidence>,
    diagnostic_events: &'a [DiagnosticEventV3],
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}

impl<'a> CanonicalEnvelopeV11<'a> {
    fn new(
        request_id: &'a RequestRecordId,
        record: &'a RequestRecord,
        usage_fact: Option<&'a UsageFact>,
        billing_context: Option<&'a BillingContextSnapshot>,
        rating_context: Option<&'a RatingContextSnapshot>,
        initial_cost_fact: Option<&'a CostFactDraft>,
        credit_settlement: Option<&'a CreditSettlementDraft>,
        credit_transaction: Option<&'a CreditTransactionDraft>,
        credit_balance_projection: Option<&'a CreditProjectionMutationDraft>,
        reported_cost_evidence: Option<&'a ReportedCostEvidence>,
        diagnostic_events: &'a [DiagnosticEventV3],
        artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
    ) -> Self {
        Self {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V11,
            request_id: request_id.as_str(),
            request_record: CanonicalRequestRecordV11::from(record),
            usage_fact,
            billing_context,
            rating_context,
            cost_fact: initial_cost_fact,
            credit_settlement,
            credit_transaction,
            credit_balance_projection,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        }
    }
}

#[derive(Serialize)]
struct CanonicalEnvelopeV12<'a> {
    schema_version: u32,
    request_id: &'a str,
    request_record: CanonicalRequestRecordV12<'a>,
    usage_fact: Option<&'a UsageFact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    billing_context: Option<&'a BillingContextSnapshot>,
    rating_context: Option<&'a RatingContextSnapshot>,
    cost_fact: Option<&'a CostFactDraft>,
    credit_settlement: Option<&'a CreditSettlementDraft>,
    credit_transaction: Option<&'a CreditTransactionDraft>,
    credit_balance_projection: Option<&'a CreditProjectionMutationDraft>,
    reported_cost_evidence: Option<&'a ReportedCostEvidence>,
    diagnostic_events: &'a [DiagnosticEventV3],
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}

#[derive(Serialize)]
struct CanonicalEnvelopeV13<'a> {
    schema_version: u32,
    request_id: &'a str,
    request_record: CanonicalRequestRecordV13<'a>,
    usage_fact: Option<&'a UsageFact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    billing_context: Option<&'a BillingContextSnapshot>,
    rating_context: Option<&'a RatingContextSnapshot>,
    cost_fact: Option<&'a CostFactDraft>,
    credit_settlement: Option<&'a CreditSettlementDraft>,
    credit_transaction: Option<&'a CreditTransactionDraft>,
    credit_balance_projection: Option<&'a CreditProjectionMutationDraft>,
    reported_cost_evidence: Option<&'a ReportedCostEvidence>,
    diagnostic_timeline_payload: &'a str,
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}

impl<'a> CanonicalEnvelopeV13<'a> {
    fn from_parts(
        inner: &'a EvidenceEnvelopeV12,
        diagnostic_timeline: &'a DiagnosticTimelineV1,
    ) -> Self {
        Self {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V13,
            request_id: inner.request_id.as_str(),
            request_record: CanonicalRequestRecordV13::from(&inner.request_record),
            usage_fact: inner.usage_fact.as_ref(),
            billing_context: inner.billing_context.as_ref(),
            rating_context: inner.rating_context.as_ref(),
            cost_fact: inner.initial_cost_fact.as_ref(),
            credit_settlement: inner.credit_settlement.as_ref(),
            credit_transaction: inner.credit_transaction.as_ref(),
            credit_balance_projection: inner.credit_balance_projection.as_ref(),
            reported_cost_evidence: inner.reported_cost_evidence.as_ref(),
            diagnostic_timeline_payload: diagnostic_timeline.canonical_payload(),
            artifact_initial_manifests: &inner.artifact_initial_manifests,
        }
    }
}

#[derive(Serialize)]
struct CanonicalEnvelopeV14<'a> {
    schema_version: u32,
    request_id: &'a str,
    request_record: CanonicalRequestRecordV13<'a>,
    usage_fact: Option<&'a UsageFact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    billing_context: Option<&'a BillingContextSnapshot>,
    rating_context: Option<&'a RatingContextSnapshot>,
    cost_fact: Option<&'a CostFactDraft>,
    usd_initial_capture: Option<&'a UsdInitialCapture>,
    credit_settlement: Option<&'a CreditSettlementDraft>,
    credit_transaction: Option<&'a CreditTransactionDraft>,
    credit_balance_projection: Option<&'a CreditProjectionMutationDraft>,
    reported_cost_evidence: Option<&'a ReportedCostEvidence>,
    diagnostic_timeline_payload: &'a str,
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}

impl<'a> CanonicalEnvelopeV14<'a> {
    fn from_parts(
        inner: &'a EvidenceEnvelopeV13,
        usd_initial_capture: Option<&'a UsdInitialCapture>,
    ) -> Self {
        Self {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V14,
            request_id: inner.request_id().as_str(),
            request_record: CanonicalRequestRecordV13::from(inner.request_record()),
            usage_fact: inner.usage_fact(),
            billing_context: inner.billing_context(),
            rating_context: inner.inner.rating_context.as_ref(),
            cost_fact: inner.initial_cost_fact(),
            usd_initial_capture,
            credit_settlement: inner.credit_settlement(),
            credit_transaction: inner.credit_transaction(),
            credit_balance_projection: inner.credit_balance_projection(),
            reported_cost_evidence: inner.reported_cost_evidence(),
            diagnostic_timeline_payload: inner
                .diagnostic_timeline()
                .expect("V13 always carries a diagnostic timeline")
                .canonical_payload(),
            artifact_initial_manifests: inner.artifact_initial_manifests(),
        }
    }
}

#[derive(Serialize)]
struct CanonicalRequestRecordV13<'a> {
    identity: CanonicalIdentityV13<'a>,
    request: CanonicalRequestV13<'a>,
    logical_model: Option<CanonicalLogicalModelV13<'a>>,
    target: Option<CanonicalTargetV13<'a>>,
    upstream: Option<CanonicalUpstreamV11<'a>>,
    outcome: CanonicalOutcomeV11<'a>,
    timing: CanonicalTimingV13,
}

impl<'a> From<&'a RequestRecord> for CanonicalRequestRecordV13<'a> {
    fn from(record: &'a RequestRecord) -> Self {
        Self {
            identity: CanonicalIdentityV13 {
                request_id: record.request_id.as_str(),
                client_request_id: record.client_request_id.as_deref(),
                api_key: CanonicalApiKeyV13::from(&record.api_key),
                client_ip: record.client_ip.as_deref(),
            },
            request: CanonicalRequestV13 {
                operation: record.operation,
                downstream_protocol: record.downstream_protocol,
                stream_mode: record.stream_mode,
                downstream_method: &record.downstream_method,
                downstream_request_url: record
                    .downstream_request_url
                    .as_ref()
                    .map(CanonicalUrlV11::from),
                requested_model_name: record.requested_model_name.as_deref(),
                base_requested_model_name: record.base_requested_model_name.as_deref(),
                resolved_patch_suffix: record.resolved_patch_suffix.as_deref(),
                requested_model_namespace: record.requested_model_namespace(),
                requested_model_variant: record.requested_model_variant(),
            },
            logical_model: record
                .logical_model
                .as_ref()
                .map(CanonicalLogicalModelV13::from),
            target: record.target.as_ref().map(CanonicalTargetV13::from),
            upstream: record.upstream.as_ref().map(CanonicalUpstreamV11::from),
            outcome: CanonicalOutcomeV11::from(record),
            timing: CanonicalTimingV13::from(&record.timing),
        }
    }
}

#[derive(Serialize)]
struct CanonicalIdentityV13<'a> {
    request_id: &'a str,
    client_request_id: Option<&'a str>,
    api_key: CanonicalApiKeyV13<'a>,
    client_ip: Option<&'a str>,
}

#[derive(Serialize)]
struct CanonicalApiKeyV13<'a> {
    id: i64,
    version_id: i64,
    credential_id: i64,
    name: &'a str,
    key_prefix: &'a str,
    key_last4: &'a str,
}

impl<'a> From<&'a ApiKeySnapshot> for CanonicalApiKeyV13<'a> {
    fn from(value: &'a ApiKeySnapshot) -> Self {
        Self {
            id: value.id,
            version_id: value.version_id,
            credential_id: value.credential_id,
            name: &value.name,
            key_prefix: &value.key_prefix,
            key_last4: &value.key_last4,
        }
    }
}

#[derive(Serialize)]
struct CanonicalRequestV13<'a> {
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    stream_mode: RequestStreamMode,
    downstream_method: &'a str,
    downstream_request_url: Option<CanonicalUrlV11<'a>>,
    requested_model_name: Option<&'a str>,
    base_requested_model_name: Option<&'a str>,
    resolved_patch_suffix: Option<&'a str>,
    requested_model_namespace: RequestedModelNamespace,
    requested_model_variant: RequestedModelVariant,
}

#[derive(Serialize)]
struct CanonicalLogicalModelV13<'a> {
    id: i64,
    version_id: i64,
    public_name: &'a str,
}

impl<'a> From<&'a LogicalModelSnapshot> for CanonicalLogicalModelV13<'a> {
    fn from(value: &'a LogicalModelSnapshot) -> Self {
        Self {
            id: value.id,
            version_id: value.version_id,
            public_name: &value.name,
        }
    }
}

#[derive(Serialize)]
struct CanonicalTargetV13<'a> {
    provider: CanonicalProviderV13<'a>,
    model: CanonicalModelV13<'a>,
    source: Option<CanonicalSourceV13<'a>>,
}

impl<'a> From<&'a TargetSnapshot> for CanonicalTargetV13<'a> {
    fn from(value: &'a TargetSnapshot) -> Self {
        Self {
            provider: CanonicalProviderV13::from(&value.provider),
            model: CanonicalModelV13::from(&value.model),
            source: value.source.as_ref().map(CanonicalSourceV13::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalProviderV13<'a> {
    id: i64,
    version_id: i64,
    provider_key: &'a str,
    name: &'a str,
}

impl<'a> From<&'a ProviderSnapshot> for CanonicalProviderV13<'a> {
    fn from(value: &'a ProviderSnapshot) -> Self {
        Self {
            id: value.id,
            version_id: value.version_id,
            provider_key: &value.provider_key,
            name: &value.name,
        }
    }
}

#[derive(Serialize)]
struct CanonicalModelV13<'a> {
    id: i64,
    version_id: i64,
    public_name: &'a str,
    upstream_model_name: &'a str,
    model_kind: ModelKind,
}

impl<'a> From<&'a ModelSnapshot> for CanonicalModelV13<'a> {
    fn from(value: &'a ModelSnapshot) -> Self {
        Self {
            id: value.id,
            version_id: value.version_id,
            public_name: &value.name,
            upstream_model_name: &value.real_model_name,
            model_kind: value.model_kind,
        }
    }
}

#[derive(Serialize)]
struct CanonicalSourceV13<'a> {
    id: i64,
    version_id: i64,
    profile_type: UpstreamProfileType,
    base_url: Option<CanonicalUrlV11<'a>>,
    upstream_protocol: UpstreamProtocol,
    selection_reason: SourceSelectionReason,
    provider_credential: Option<CanonicalProviderCredentialV13<'a>>,
}

impl<'a> From<&'a SourceSnapshot> for CanonicalSourceV13<'a> {
    fn from(value: &'a SourceSnapshot) -> Self {
        Self {
            id: value.id,
            version_id: value.version_id,
            profile_type: value.profile_type,
            base_url: value.base_url.as_ref().map(CanonicalUrlV11::from),
            upstream_protocol: value.upstream_protocol,
            selection_reason: value.selection_reason,
            provider_credential: value
                .provider_credential
                .as_ref()
                .map(CanonicalProviderCredentialV13::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalProviderCredentialV13<'a> {
    id: i64,
    key_prefix: &'a str,
    key_last4: &'a str,
}

impl<'a> From<&'a ProviderCredentialSnapshot> for CanonicalProviderCredentialV13<'a> {
    fn from(value: &'a ProviderCredentialSnapshot) -> Self {
        Self {
            id: value.id,
            key_prefix: &value.key_prefix,
            key_last4: &value.key_last4,
        }
    }
}

#[derive(Serialize)]
struct CanonicalTimingV13 {
    received_at: i64,
    completed_at: i64,
    total_duration_ms: i64,
    upstream_request_sent_at: Option<i64>,
    upstream_request_sent_after_ms: Option<i64>,
    upstream_response_headers_after_ms: Option<i64>,
    upstream_first_body_chunk_after_ms: Option<i64>,
    first_response_body_after_ms: Option<i64>,
    first_token_after_ms: Option<i64>,
    max_upstream_response_idle_ms: Option<i64>,
}

impl From<&RequestTiming> for CanonicalTimingV13 {
    fn from(value: &RequestTiming) -> Self {
        Self {
            received_at: value.received_at,
            completed_at: value.completed_at,
            total_duration_ms: value.total_duration_ms,
            upstream_request_sent_at: value.upstream_request_sent_at,
            upstream_request_sent_after_ms: value.upstream_request_sent_after_ms,
            upstream_response_headers_after_ms: value.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: value.upstream_first_body_chunk_after_ms,
            first_response_body_after_ms: value.first_response_body_after_ms,
            first_token_after_ms: value.first_token_after_ms,
            max_upstream_response_idle_ms: value.max_upstream_response_idle_ms,
        }
    }
}

impl<'a> CanonicalEnvelopeV12<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        request_id: &'a RequestRecordId,
        record: &'a RequestRecord,
        usage_fact: Option<&'a UsageFact>,
        billing_context: Option<&'a BillingContextSnapshot>,
        rating_context: Option<&'a RatingContextSnapshot>,
        initial_cost_fact: Option<&'a CostFactDraft>,
        credit_settlement: Option<&'a CreditSettlementDraft>,
        credit_transaction: Option<&'a CreditTransactionDraft>,
        credit_balance_projection: Option<&'a CreditProjectionMutationDraft>,
        reported_cost_evidence: Option<&'a ReportedCostEvidence>,
        diagnostic_events: &'a [DiagnosticEventV3],
        artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
    ) -> Self {
        Self {
            schema_version: EVIDENCE_ENVELOPE_SCHEMA_VERSION_V12,
            request_id: request_id.as_str(),
            request_record: CanonicalRequestRecordV12::from(record),
            usage_fact,
            billing_context,
            rating_context,
            cost_fact: initial_cost_fact,
            credit_settlement,
            credit_transaction,
            credit_balance_projection,
            reported_cost_evidence,
            diagnostic_events,
            artifact_initial_manifests,
        }
    }
}

#[derive(Serialize)]
struct CanonicalRequestRecordV12<'a> {
    identity: CanonicalIdentityV11<'a>,
    request: CanonicalRequestV11<'a>,
    logical_model: Option<CanonicalLogicalModelV12<'a>>,
    target: Option<CanonicalTargetV11<'a>>,
    upstream: Option<CanonicalUpstreamV11<'a>>,
    outcome: CanonicalOutcomeV11<'a>,
    timing: CanonicalTimingV11,
}

impl<'a> From<&'a RequestRecord> for CanonicalRequestRecordV12<'a> {
    fn from(record: &'a RequestRecord) -> Self {
        Self {
            identity: CanonicalIdentityV11 {
                request_id: record.request_id.as_str(),
                client_request_id: record.client_request_id.as_deref(),
                api_key: CanonicalApiKeyV11::from(&record.api_key),
                client_ip: record.client_ip.as_deref(),
            },
            request: CanonicalRequestV11 {
                operation: record.operation,
                downstream_protocol: record.downstream_protocol,
                stream_mode: record.stream_mode,
                downstream_method: &record.downstream_method,
                downstream_request_url: record
                    .downstream_request_url
                    .as_ref()
                    .map(CanonicalUrlV11::from),
                requested_model_name: record.requested_model_name.as_deref(),
                base_requested_model_name: record.base_requested_model_name.as_deref(),
                resolved_patch_suffix: record.resolved_patch_suffix.as_deref(),
            },
            logical_model: record
                .logical_model
                .as_ref()
                .map(CanonicalLogicalModelV12::from),
            target: record.target.as_ref().map(CanonicalTargetV11::from),
            upstream: record.upstream.as_ref().map(CanonicalUpstreamV11::from),
            outcome: CanonicalOutcomeV11::from(record),
            timing: CanonicalTimingV11::from(&record.timing),
        }
    }
}

#[derive(Serialize)]
struct CanonicalLogicalModelV12<'a> {
    id: i64,
    name: &'a str,
    revision: i64,
}

impl<'a> From<&'a LogicalModelSnapshot> for CanonicalLogicalModelV12<'a> {
    fn from(value: &'a LogicalModelSnapshot) -> Self {
        Self {
            id: value.id,
            name: &value.name,
            revision: value.revision,
        }
    }
}

#[derive(Serialize)]
struct CanonicalRequestRecordV11<'a> {
    identity: CanonicalIdentityV11<'a>,
    request: CanonicalRequestV11<'a>,
    target: Option<CanonicalTargetV11<'a>>,
    upstream: Option<CanonicalUpstreamV11<'a>>,
    outcome: CanonicalOutcomeV11<'a>,
    timing: CanonicalTimingV11,
}

impl<'a> From<&'a RequestRecord> for CanonicalRequestRecordV11<'a> {
    fn from(record: &'a RequestRecord) -> Self {
        Self {
            identity: CanonicalIdentityV11 {
                request_id: record.request_id.as_str(),
                client_request_id: record.client_request_id.as_deref(),
                api_key: CanonicalApiKeyV11::from(&record.api_key),
                client_ip: record.client_ip.as_deref(),
            },
            request: CanonicalRequestV11 {
                operation: record.operation,
                downstream_protocol: record.downstream_protocol,
                stream_mode: record.stream_mode,
                downstream_method: &record.downstream_method,
                downstream_request_url: record
                    .downstream_request_url
                    .as_ref()
                    .map(CanonicalUrlV11::from),
                requested_model_name: record.requested_model_name.as_deref(),
                base_requested_model_name: record.base_requested_model_name.as_deref(),
                resolved_patch_suffix: record.resolved_patch_suffix.as_deref(),
            },
            target: record.target.as_ref().map(CanonicalTargetV11::from),
            upstream: record.upstream.as_ref().map(CanonicalUpstreamV11::from),
            outcome: CanonicalOutcomeV11::from(record),
            timing: CanonicalTimingV11::from(&record.timing),
        }
    }
}

#[derive(Serialize)]
struct CanonicalIdentityV11<'a> {
    request_id: &'a str,
    client_request_id: Option<&'a str>,
    api_key: CanonicalApiKeyV11<'a>,
    client_ip: Option<&'a str>,
}

#[derive(Serialize)]
struct CanonicalApiKeyV11<'a> {
    id: i64,
    name: &'a str,
    key_prefix: &'a str,
    key_last4: &'a str,
}

impl<'a> From<&'a ApiKeySnapshot> for CanonicalApiKeyV11<'a> {
    fn from(value: &'a ApiKeySnapshot) -> Self {
        Self {
            id: value.id,
            name: &value.name,
            key_prefix: &value.key_prefix,
            key_last4: &value.key_last4,
        }
    }
}

#[derive(Serialize)]
struct CanonicalRequestV11<'a> {
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    stream_mode: RequestStreamMode,
    downstream_method: &'a str,
    downstream_request_url: Option<CanonicalUrlV11<'a>>,
    requested_model_name: Option<&'a str>,
    base_requested_model_name: Option<&'a str>,
    resolved_patch_suffix: Option<&'a str>,
}

#[derive(Serialize)]
struct CanonicalUrlV11<'a> {
    value: &'a str,
    truncated: bool,
    original_bytes: usize,
}

impl<'a> From<&'a UrlSnapshot> for CanonicalUrlV11<'a> {
    fn from(value: &'a UrlSnapshot) -> Self {
        Self {
            value: value.value(),
            truncated: value.truncated(),
            original_bytes: value.original_bytes(),
        }
    }
}

#[derive(Serialize)]
struct CanonicalTargetV11<'a> {
    provider: CanonicalProviderV11<'a>,
    model: CanonicalModelV11<'a>,
    source: Option<CanonicalSourceV11<'a>>,
}

impl<'a> From<&'a TargetSnapshot> for CanonicalTargetV11<'a> {
    fn from(value: &'a TargetSnapshot) -> Self {
        Self {
            provider: CanonicalProviderV11::from(&value.provider),
            model: CanonicalModelV11::from(&value.model),
            source: value.source.as_ref().map(CanonicalSourceV11::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalProviderV11<'a> {
    id: i64,
    provider_key: &'a str,
    name: &'a str,
}

impl<'a> From<&'a ProviderSnapshot> for CanonicalProviderV11<'a> {
    fn from(value: &'a ProviderSnapshot) -> Self {
        Self {
            id: value.id,
            provider_key: &value.provider_key,
            name: &value.name,
        }
    }
}

#[derive(Serialize)]
struct CanonicalModelV11<'a> {
    id: i64,
    name: &'a str,
    real_model_name: &'a str,
    model_kind: ModelKind,
}

impl<'a> From<&'a ModelSnapshot> for CanonicalModelV11<'a> {
    fn from(value: &'a ModelSnapshot) -> Self {
        Self {
            id: value.id,
            name: &value.name,
            real_model_name: &value.real_model_name,
            model_kind: value.model_kind,
        }
    }
}

#[derive(Serialize)]
struct CanonicalSourceV11<'a> {
    id: i64,
    profile_type: UpstreamProfileType,
    base_url: Option<CanonicalUrlV11<'a>>,
    upstream_protocol: UpstreamProtocol,
    selection_reason: &'static str,
    provider_key: Option<CanonicalProviderKeyV11<'a>>,
}

impl<'a> From<&'a SourceSnapshot> for CanonicalSourceV11<'a> {
    fn from(value: &'a SourceSnapshot) -> Self {
        Self {
            id: value.id,
            profile_type: value.profile_type,
            base_url: value.base_url.as_ref().map(CanonicalUrlV11::from),
            upstream_protocol: value.upstream_protocol,
            selection_reason: value.selection_reason.as_key(),
            provider_key: value
                .provider_credential
                .as_ref()
                .map(CanonicalProviderKeyV11::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalProviderKeyV11<'a> {
    id: i64,
    key_prefix: &'a str,
    key_last4: &'a str,
}

impl<'a> From<&'a ProviderCredentialSnapshot> for CanonicalProviderKeyV11<'a> {
    fn from(value: &'a ProviderCredentialSnapshot) -> Self {
        Self {
            id: value.id,
            key_prefix: &value.key_prefix,
            key_last4: &value.key_last4,
        }
    }
}

#[derive(Serialize)]
struct CanonicalUpstreamV11<'a> {
    method: Option<&'a str>,
    request_url: Option<CanonicalUrlV11<'a>>,
    http_status: Option<u16>,
}

impl<'a> From<&'a UpstreamSnapshot> for CanonicalUpstreamV11<'a> {
    fn from(value: &'a UpstreamSnapshot) -> Self {
        Self {
            method: value.method.as_deref(),
            request_url: value.request_url.as_ref().map(CanonicalUrlV11::from),
            http_status: value.http_status,
        }
    }
}

#[derive(Serialize)]
struct CanonicalOutcomeV11<'a> {
    status: RequestRecordStatus,
    stage: ExecutionStage,
    visibility: ResponseVisibility,
    upstream_outcome: UpstreamOutcome,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<u16>,
    error: Option<CanonicalErrorV11<'a>>,
}

impl<'a> From<&'a RequestRecord> for CanonicalOutcomeV11<'a> {
    fn from(record: &'a RequestRecord) -> Self {
        Self {
            status: record.outcome.status,
            stage: record.outcome.stage,
            visibility: record.outcome.visibility,
            upstream_outcome: record.upstream_outcome,
            actual_response_mode: record.actual_response_mode,
            downstream_http_status: record.downstream_http_status,
            error: record.outcome.error.as_ref().map(CanonicalErrorV11::from),
        }
    }
}

#[derive(Serialize)]
struct CanonicalErrorV11<'a> {
    code: ProxyErrorCode,
    http_status: u16,
    timeout_phase: Option<TimeoutPhase>,
    retry_after_seconds: Option<u64>,
    summary: CanonicalNormalizedTextV11<'a>,
}

impl<'a> From<&'a ErrorFacts> for CanonicalErrorV11<'a> {
    fn from(value: &'a ErrorFacts) -> Self {
        Self {
            code: value.code,
            http_status: value.http_status,
            timeout_phase: value.timeout_phase,
            retry_after_seconds: value.retry_after_seconds,
            summary: CanonicalNormalizedTextV11::from(value.normalized_summary()),
        }
    }
}

#[derive(Serialize)]
struct CanonicalNormalizedTextV11<'a> {
    value: &'a str,
    truncated: bool,
    original_bytes: usize,
}

impl<'a> From<&'a NormalizedText> for CanonicalNormalizedTextV11<'a> {
    fn from(value: &'a NormalizedText) -> Self {
        Self {
            value: value.value(),
            truncated: value.truncated(),
            original_bytes: value.original_bytes(),
        }
    }
}

#[derive(Serialize)]
struct CanonicalTimingV11 {
    received_at: i64,
    completed_at: i64,
    total_duration_ms: i64,
    upstream_request_sent_after_ms: Option<i64>,
    upstream_response_headers_after_ms: Option<i64>,
    upstream_first_body_chunk_after_ms: Option<i64>,
    first_response_body_after_ms: Option<i64>,
    first_token_after_ms: Option<i64>,
    max_upstream_response_idle_ms: Option<i64>,
}

impl From<&RequestTiming> for CanonicalTimingV11 {
    fn from(value: &RequestTiming) -> Self {
        Self {
            received_at: value.received_at,
            completed_at: value.completed_at,
            total_duration_ms: value.total_duration_ms,
            upstream_request_sent_after_ms: value.upstream_request_sent_after_ms,
            upstream_response_headers_after_ms: value.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: value.upstream_first_body_chunk_after_ms,
            first_response_body_after_ms: value.first_response_body_after_ms,
            first_token_after_ms: value.first_token_after_ms,
            max_upstream_response_idle_ms: value.max_upstream_response_idle_ms,
        }
    }
}

#[cfg(test)]
mod terminal_identity_tests {
    use super::*;

    fn terminal_record() -> RequestRecord {
        RequestRecord::try_new(RequestRecordInput {
            request_id: RequestRecordId::parse("7a24ee24-6268-47f0-89ce-e76e501ef101")
                .expect("request id"),
            client_request_id: None,
            api_key: ApiKeySnapshot {
                id: 1,
                version_id: 11,
                credential_id: 12,
                name: "key-at-auth".into(),
                key_prefix: "cyder-a".into(),
                key_last4: "1234".into(),
            },
            client_ip: None,
            operation: RequestOperation::Generation,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode: RequestStreamMode::NonStreaming,
            downstream_method: "POST".into(),
            downstream_request_url: None,
            requested_model_name: Some("provider/model.patch".into()),
            base_requested_model_name: Some("provider/model".into()),
            resolved_patch_suffix: Some("patch".into()),
            logical_model: None,
            target: Some(TargetSnapshot {
                provider: ProviderSnapshot {
                    id: 2,
                    version_id: 21,
                    provider_key: "provider".into(),
                    name: "provider-at-resolution".into(),
                },
                model: ModelSnapshot {
                    id: 3,
                    version_id: 31,
                    name: "model".into(),
                    real_model_name: "upstream-model".into(),
                    model_kind: ModelKind::Chat,
                },
                source: Some(SourceSnapshot {
                    id: 4,
                    version_id: 41,
                    profile_type: UpstreamProfileType::Openai,
                    base_url: None,
                    upstream_protocol: UpstreamProtocol::Openai,
                    selection_reason: SourceSelectionReason::ProtocolMatch,
                    provider_credential: Some(ProviderCredentialSnapshot {
                        id: 5,
                        key_prefix: "sk-a".into(),
                        key_last4: "5678".into(),
                    }),
                }),
            }),
            upstream: None,
            upstream_outcome: UpstreamOutcome::NotDispatched,
            actual_response_mode: ActualResponseMode::NotFormed,
            downstream_http_status: None,
            outcome: TerminalOutcome::error(
                ExecutionStage::Materialize,
                ResponseVisibility::NotVisible,
                ErrorFacts::try_new(
                    ProxyErrorCode::ProviderConfigurationError,
                    502,
                    None,
                    None,
                    "configuration failed",
                )
                .expect("error facts"),
            )
            .expect("terminal outcome"),
            timing: RequestTiming::try_new(RequestTimingInput {
                received_at: 1_700_000_000_000,
                total_duration_ms: 9,
                upstream_request_sent_at: None,
                upstream_request_sent_after_ms: None,
                upstream_response_headers_after_ms: None,
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            })
            .expect("timing"),
        })
        .expect("terminal record")
    }

    #[test]
    fn v13_digest_freezes_root_version_and_credential_identity() {
        let record = terminal_record();
        let envelope = EvidenceEnvelopeV13::try_new(
            record.request_id.clone(),
            record.clone(),
            Vec::new(),
            Vec::new(),
        )
        .expect("V13 envelope");
        assert_eq!(envelope.schema_version(), 13);
        let canonical: serde_json::Value =
            serde_json::from_slice(&envelope.canonical_bytes()).expect("canonical JSON");
        assert_eq!(
            canonical["request_record"]["identity"]["api_key"]["version_id"],
            11
        );
        assert_eq!(
            canonical["request_record"]["identity"]["api_key"]["credential_id"],
            12
        );
        assert_eq!(
            canonical["request_record"]["target"]["provider"]["version_id"],
            21
        );
        assert_eq!(
            canonical["request_record"]["target"]["model"]["version_id"],
            31
        );
        assert_eq!(
            canonical["request_record"]["target"]["source"]["version_id"],
            41
        );
        assert_eq!(
            canonical["request_record"]["target"]["source"]["provider_credential"]["id"],
            5
        );

        let mut changed = record;
        changed.target.as_mut().expect("target").model.version_id = 32;
        let changed = EvidenceEnvelopeV13::try_new(
            changed.request_id.clone(),
            changed,
            Vec::new(),
            Vec::new(),
        )
        .expect("changed V13 envelope");
        assert_ne!(envelope.content_sha256(), changed.content_sha256());
    }

    #[test]
    fn v13_digest_covers_initial_manifests_and_excludes_persistence_projections() {
        let record = terminal_record();
        let manifest = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: record.request_id.clone(),
            artifact_kind: ArtifactKindV4::DownstreamRequest,
            failure_code: ArtifactFailureCodeV4::WriterUnavailable,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: Some(19),
            captured_at: record.timing.completed_at,
        })
        .expect("failed Artifact manifest");
        let with_manifest = EvidenceEnvelopeV13::try_new(
            record.request_id.clone(),
            record.clone(),
            Vec::new(),
            vec![manifest],
        )
        .expect("V13 envelope with Artifact");
        let without_manifest =
            EvidenceEnvelopeV13::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .expect("V13 envelope without Artifact");

        assert_ne!(
            with_manifest.content_sha256(),
            without_manifest.content_sha256()
        );
        let canonical = String::from_utf8(with_manifest.canonical_bytes())
            .expect("canonical Evidence is UTF-8 JSON");
        assert!(canonical.contains("artifact_initial_manifests"));
        assert!(!canonical.contains("request_record_id"));
        assert!(!canonical.contains("record_id"));
        assert!(!canonical.contains("object_state"));
    }

    #[test]
    fn frozen_v14_local_operation_has_independently_declared_canonical_bytes() {
        let record = RequestRecord::try_new(RequestRecordInput {
            request_id: RequestRecordId::parse("7a24ee24-6268-47f0-89ce-e76e501ef101").unwrap(),
            client_request_id: None,
            api_key: ApiKeySnapshot {
                id: 1,
                version_id: 11,
                credential_id: 12,
                name: "key-at-auth".into(),
                key_prefix: "cyder-a".into(),
                key_last4: "1234".into(),
            },
            client_ip: None,
            operation: RequestOperation::ModelsList,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode: RequestStreamMode::NonStreaming,
            downstream_method: "GET".into(),
            downstream_request_url: None,
            requested_model_name: None,
            base_requested_model_name: None,
            resolved_patch_suffix: None,
            logical_model: None,
            target: None,
            upstream: None,
            upstream_outcome: UpstreamOutcome::NotDispatched,
            actual_response_mode: ActualResponseMode::NonStreaming,
            downstream_http_status: Some(200),
            outcome: TerminalOutcome::success(ResponseVisibility::HeadersCommitted),
            timing: RequestTiming::try_new(RequestTimingInput {
                received_at: 1_000,
                total_duration_ms: 0,
                upstream_request_sent_at: None,
                upstream_request_sent_after_ms: None,
                upstream_response_headers_after_ms: None,
                upstream_first_body_chunk_after_ms: None,
                first_response_body_after_ms: None,
                first_token_after_ms: None,
                max_upstream_response_idle_ms: None,
            })
            .unwrap(),
        })
        .unwrap();
        let envelope =
            EvidenceEnvelopeV14::try_new(record.request_id.clone(), record, vec![], vec![])
                .unwrap();
        let golden = include_str!("fixtures/local_models_v14.json").trim_end();
        assert_eq!(envelope.canonical_bytes(), golden.as_bytes());
        assert_eq!(envelope.canonical_size_bytes(), golden.len());
        assert_eq!(
            envelope.content_sha256(),
            "b1aab88458cc1f8d19f150f085ba1e3b4557a6113dc88e79c7cf80d4de1f6801"
        );
        assert_eq!(envelope.schema_version(), 14);
    }

    #[test]
    fn legacy_envelope_golden_hashes_remain_stable() {
        let record = terminal_record();
        let v11 = EvidenceEnvelopeV11::try_new(
            record.request_id.clone(),
            record.clone(),
            Vec::new(),
            Vec::new(),
        )
        .expect("V11 envelope");
        let v12 = EvidenceEnvelopeV12::try_new(
            record.request_id.clone(),
            record.clone(),
            Vec::new(),
            Vec::new(),
        )
        .expect("V12 envelope");
        let v13 =
            EvidenceEnvelopeV13::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
                .expect("V13 envelope");
        assert_eq!(
            v11.content_sha256(),
            "39e3413df3b38ee2c8f6da8921c4ce18164b2e7ed4e523eafee93bee2ad4758d"
        );
        assert_eq!(
            v12.content_sha256(),
            "b5d03983201c00cd5f455ef93d02a6a6925c51d5645f4a7769e54135cb613832"
        );
        assert_eq!(
            v13.content_sha256(),
            "1241861167c1c7be4e4b9251a5b20395ecf7ef61bd351492b60a91e4b67c6a93"
        );
    }

    #[test]
    fn v14_carries_missing_usd_capture_and_rejects_available_without_cost() {
        let record = terminal_record();
        let source = crate::cost::UsdSourceCost::try_new(
            crate::cost::UsdCostCoverage::Unknown,
            None,
            None,
            0,
            crate::cost::rating::history::RatingFingerprint::from_bytes([3; 32]),
            [4; 32],
        )
        .unwrap();
        let valuation = crate::cost::UsdValuation::from_source(&source, None).unwrap();
        let capture = crate::cost::UsdInitialCapture::try_new(source, valuation).unwrap();
        let envelope = EvidenceEnvelopeV14::try_new_with_usd_capture(
            record.request_id.clone(),
            record.clone(),
            None,
            None,
            None,
            None,
            None,
            Some(capture),
            Vec::new(),
            Vec::new(),
        )
        .expect("unavailable USD capture should be admitted");
        assert_eq!(envelope.schema_version(), 14);
        let canonical: serde_json::Value =
            serde_json::from_slice(&envelope.canonical_bytes()).expect("V14 JSON");
        assert_eq!(canonical["schema_version"], 14);
        assert_eq!(
            canonical["usd_initial_capture"]["valuation"]["state"],
            "UNAVAILABLE"
        );

        let available_source = crate::cost::UsdSourceCost::try_new(
            crate::cost::UsdCostCoverage::Complete,
            Some(crate::cost::rate_card::CurrencyCode::parse("USD").unwrap()),
            Some(0),
            0,
            crate::cost::rating::history::RatingFingerprint::from_bytes([3; 32]),
            [4; 32],
        )
        .unwrap();
        let available_valuation = crate::cost::UsdValuation::from_source(
            &available_source,
            Some(crate::cost::UsdFxSnapshot::same_currency(0).unwrap()),
        )
        .unwrap();
        let available_capture =
            crate::cost::UsdInitialCapture::try_new(available_source, available_valuation).unwrap();
        assert_eq!(
            EvidenceEnvelopeV14::try_new_with_usd_capture(
                record.request_id.clone(),
                record,
                None,
                None,
                None,
                None,
                None,
                Some(available_capture),
                Vec::new(),
                Vec::new(),
            ),
            Err(EvidenceEnvelopeValidationError::UsdInitialCaptureInvalid)
        );
    }

    #[test]
    fn billing_pricing_time_must_equal_the_dispatch_wall_clock_value() {
        let mut record = terminal_record();
        record.timing = RequestTiming::try_new(RequestTimingInput {
            received_at: 1_700_000_000_000,
            total_duration_ms: 20,
            upstream_request_sent_at: Some(1_700_000_000_007),
            upstream_request_sent_after_ms: Some(5),
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .expect("dispatch timing");
        record.upstream = Some(UpstreamSnapshot {
            method: Some("POST".into()),
            request_url: None,
            http_status: None,
        });
        record.upstream_outcome = UpstreamOutcome::Failed;
        let usage = test_usage_fact_for_record(&record)
            .expect("usage projection")
            .expect("dispatched request usage");
        let context = BillingContextSnapshot {
            schema_version: BILLING_CONTEXT_SCHEMA_VERSION,
            pricing_at: 1_700_000_000_007,
            billing_mode: BillingMode::Free,
            rating_context: None,
            fx: None,
            credit: None,
        };
        assert!(validate_billing_context(&record, Some(&usage), Some(&context), None).is_ok());

        let mut mismatched = context;
        mismatched.pricing_at += 1;
        assert_eq!(
            validate_billing_context(&record, Some(&usage), Some(&mismatched), None),
            Err(EvidenceEnvelopeValidationError::BillingContextInvalid)
        );
    }
}
