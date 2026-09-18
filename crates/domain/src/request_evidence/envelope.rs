//! Independent current evidence. Historical envelopes cannot enter this contract.

use super::{
    ArtifactInitialManifestV4, BillingContextSnapshot, DiagnosticEventV5, DiagnosticTimelineV3,
    RequestRecord, RequestRecordId,
};
use crate::{
    cost::{
        UsdInitialCapture,
        rating::{CostFactDraft, RatingContextSnapshot},
    },
    credit::{
        CreditProjectionMutationDraft, CreditSettlementDraft, CreditTransactionDraft,
        TerminalCreditSettlementDraft,
    },
    usage::UsageFact,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Write;
use thiserror::Error;

mod validation;
pub use validation::{
    build_initial_cost_fact, build_terminal_credit_settlement, rating_request_outcome,
};

pub const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V16: u32 = 16;

/// Mutable construction input only. Admission revalidates all cross-fact ownership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceEnvelopeV16Input {
    pub request_record: RequestRecord,
    pub usage_fact: Option<UsageFact>,
    pub billing_context: Option<BillingContextSnapshot>,
    pub rating_context: Option<RatingContextSnapshot>,
    pub initial_cost_fact: Option<CostFactDraft>,
    pub usd_initial_capture: Option<UsdInitialCapture>,
    pub terminal_credit: Option<TerminalCreditSettlementDraft>,
    pub diagnostic_events: Vec<DiagnosticEventV5>,
    pub artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
}

/// Process-local immutable payload. No deserializer or historical adapter exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceEnvelopeV16 {
    request_record: RequestRecord,
    usage_fact: Option<UsageFact>,
    billing_context: Option<BillingContextSnapshot>,
    rating_context: Option<RatingContextSnapshot>,
    initial_cost_fact: Option<CostFactDraft>,
    usd_initial_capture: Option<UsdInitialCapture>,
    terminal_credit: Option<TerminalCreditSettlementDraft>,
    diagnostic_timeline: DiagnosticTimelineV3,
    artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    canonical_size_bytes: usize,
    content_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum EvidenceEnvelopeValidationError {
    #[error(
        "current evidence requires current channel rules and valid frozen instance policy/selection"
    )]
    GenerationSelectionInvalid,
    #[error("current evidence UsageFact does not match actual dispatch/profile")]
    UsageFactInvalid,
    #[error("current evidence BillingContext does not match frozen dispatch facts")]
    BillingContextInvalid,
    #[error("current evidence RatingContext does not match frozen API/version/pricing identity")]
    RatingContextInvalid,
    #[error("current evidence CostFact does not match deterministic current rating")]
    InitialCostFactInvalid,
    #[error("current evidence terminal credit drafts do not match deterministic settlement")]
    CreditSettlementInvalid,
    #[error("current evidence USD capture does not match current cost/detail/valuation")]
    UsdInitialCaptureInvalid,
    #[error("current evidence diagnostic Timeline is invalid")]
    DiagnosticTimelineInvalid,
    #[error("current evidence diagnostics do not belong to frozen request identities")]
    DiagnosticIdentityInvalid,
    #[error("current evidence Artifact initial manifests are invalid or foreign")]
    ArtifactInitialManifestInvalid,
    #[error("current evidence canonical encoding failed")]
    CanonicalEncodingFailed,
}

impl EvidenceEnvelopeV16 {
    pub fn try_new(
        input: EvidenceEnvelopeV16Input,
    ) -> Result<Self, EvidenceEnvelopeValidationError> {
        validation::validate_generation_selection(&input.request_record)?;
        validation::validate_financial_parts(&input)?;
        let diagnostic_timeline = DiagnosticTimelineV3::from_final_events(
            input.request_record.request_id().clone(),
            input.diagnostic_events,
        )
        .map_err(|_| EvidenceEnvelopeValidationError::DiagnosticTimelineInvalid)?;
        validation::validate_diagnostic_identity(&input.request_record, &diagnostic_timeline)?;
        validation::validate_artifacts(
            input.request_record.request_id(),
            &input.artifact_initial_manifests,
        )?;
        let mut envelope = Self {
            request_record: input.request_record,
            usage_fact: input.usage_fact,
            billing_context: input.billing_context,
            rating_context: input.rating_context,
            initial_cost_fact: input.initial_cost_fact,
            usd_initial_capture: input.usd_initial_capture,
            terminal_credit: input.terminal_credit,
            diagnostic_timeline,
            artifact_initial_manifests: input.artifact_initial_manifests,
            canonical_size_bytes: 0,
            content_sha256: String::new(),
        };
        let mut counter = DigestCountingWriter::default();
        envelope.write_canonical(&mut counter)?;
        (envelope.canonical_size_bytes, envelope.content_sha256) = counter.finish();
        Ok(envelope)
    }

    pub fn request_id(&self) -> &RequestRecordId {
        self.request_record.request_id()
    }
    pub const fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V16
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
    pub fn rating_context(&self) -> Option<&RatingContextSnapshot> {
        self.rating_context.as_ref()
    }
    pub fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
        self.initial_cost_fact.as_ref()
    }
    pub fn usd_initial_capture(&self) -> Option<&UsdInitialCapture> {
        self.usd_initial_capture.as_ref()
    }
    pub fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
        self.terminal_credit.as_ref().map(|draft| &draft.settlement)
    }
    pub fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
        self.terminal_credit
            .as_ref()
            .and_then(|draft| draft.transaction.as_ref())
    }
    pub fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
        self.terminal_credit.as_ref().map(|draft| &draft.projection)
    }
    pub fn diagnostic_events(&self) -> &[DiagnosticEventV5] {
        self.diagnostic_timeline.events()
    }
    pub fn diagnostic_timeline(&self) -> &DiagnosticTimelineV3 {
        &self.diagnostic_timeline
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

    /// Streams exactly the versioned canonical representation used at admission.
    pub fn write_canonical(
        &self,
        writer: &mut dyn Write,
    ) -> Result<(), EvidenceEnvelopeValidationError> {
        serde_json::to_writer(writer, &CanonicalEnvelopeV16::from(self))
            .map_err(|_| EvidenceEnvelopeValidationError::CanonicalEncodingFailed)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut output = Vec::new();
        self.write_canonical(&mut output)
            .expect("validated current evidence encoding");
        output
    }
}

mod sealed {
    pub trait CurrentPayload {}
}

/// Closed current persistence surface: only validated V16 implements it.
///
/// Frozen V11—V15 remain historical contracts, not current Writer payloads.
/// ```compile_fail
/// use cyder_domain::request_evidence::{EvidenceEnvelopePayload, history::EvidenceEnvelopeV14};
/// fn admit<P: EvidenceEnvelopePayload>(_: &P) {}
/// fn reject_old(old: &EvidenceEnvelopeV14) { admit(old); }
/// ```
/// ```compile_fail
/// use cyder_domain::request_evidence::{EvidenceEnvelopePayload, history::EvidenceEnvelopeV15};
/// fn admit<P: EvidenceEnvelopePayload>(_: &P) {}
/// fn reject_old(old: &EvidenceEnvelopeV15) { admit(old); }
/// ```
/// Callers cannot forge their own implementation to bypass admission.
/// ```compile_fail
/// use cyder_domain::{request_evidence::*, cost::{UsdInitialCapture, rating::*}, credit::*, usage::UsageFact};
/// struct Forged;
/// impl EvidenceEnvelopePayload for Forged {
///     fn request_id(&self) -> &RequestRecordId { panic!() }
///     fn schema_version(&self) -> u32 { 16 }
///     fn request_record(&self) -> &RequestRecord { panic!() }
///     fn usage_fact(&self) -> Option<&UsageFact> { None }
///     fn billing_context(&self) -> Option<&BillingContextSnapshot> { None }
///     fn rating_context(&self) -> Option<&RatingContextSnapshot> { None }
///     fn initial_cost_fact(&self) -> Option<&CostFactDraft> { None }
///     fn usd_initial_capture(&self) -> Option<&UsdInitialCapture> { None }
///     fn credit_settlement(&self) -> Option<&CreditSettlementDraft> { None }
///     fn credit_transaction(&self) -> Option<&CreditTransactionDraft> { None }
///     fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> { None }
///     fn diagnostic_events(&self) -> &[DiagnosticEventV5] { &[] }
///     fn diagnostic_timeline(&self) -> &DiagnosticTimelineV3 { panic!() }
///     fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] { &[] }
///     fn canonical_size_bytes(&self) -> usize { 0 }
///     fn content_sha256(&self) -> &str { "forged" }
///     fn write_canonical(&self, _: &mut dyn std::io::Write) -> Result<(), EvidenceEnvelopeValidationError> { Ok(()) }
/// }
/// ```
pub trait EvidenceEnvelopePayload: sealed::CurrentPayload {
    fn request_id(&self) -> &RequestRecordId;
    fn schema_version(&self) -> u32;
    fn request_record(&self) -> &RequestRecord;
    fn usage_fact(&self) -> Option<&UsageFact>;
    fn billing_context(&self) -> Option<&BillingContextSnapshot>;
    fn rating_context(&self) -> Option<&RatingContextSnapshot>;
    fn initial_cost_fact(&self) -> Option<&CostFactDraft>;
    fn usd_initial_capture(&self) -> Option<&UsdInitialCapture>;
    fn credit_settlement(&self) -> Option<&CreditSettlementDraft>;
    fn credit_transaction(&self) -> Option<&CreditTransactionDraft>;
    fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft>;
    fn diagnostic_events(&self) -> &[DiagnosticEventV5];
    fn diagnostic_timeline(&self) -> &DiagnosticTimelineV3;
    fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4];
    fn canonical_size_bytes(&self) -> usize;
    fn content_sha256(&self) -> &str;
    fn write_canonical(
        &self,
        writer: &mut dyn Write,
    ) -> Result<(), EvidenceEnvelopeValidationError>;
}

impl sealed::CurrentPayload for EvidenceEnvelopeV16 {}
impl EvidenceEnvelopePayload for EvidenceEnvelopeV16 {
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
    fn rating_context(&self) -> Option<&RatingContextSnapshot> {
        self.rating_context()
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
    fn diagnostic_events(&self) -> &[DiagnosticEventV5] {
        self.diagnostic_events()
    }
    fn diagnostic_timeline(&self) -> &DiagnosticTimelineV3 {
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
    fn write_canonical(
        &self,
        writer: &mut dyn Write,
    ) -> Result<(), EvidenceEnvelopeValidationError> {
        self.write_canonical(writer)
    }
}

// Explicit declaration order is the V16 canonical contract, independent of V15.
#[derive(Serialize)]
struct CanonicalEnvelopeV16<'a> {
    schema_version: u32,
    request_id: &'a RequestRecordId,
    request_record: &'a RequestRecord,
    usage_fact: Option<&'a UsageFact>,
    billing_context: Option<&'a BillingContextSnapshot>,
    rating_context: Option<&'a RatingContextSnapshot>,
    cost_fact: Option<&'a CostFactDraft>,
    usd_initial_capture: Option<&'a UsdInitialCapture>,
    credit_settlement: Option<&'a CreditSettlementDraft>,
    credit_transaction: Option<&'a CreditTransactionDraft>,
    credit_balance_projection: Option<&'a CreditProjectionMutationDraft>,
    diagnostic_timeline_schema_version: u32,
    diagnostic_timeline_payload: &'a str,
    diagnostic_timeline_digest: String,
    artifact_initial_manifests: &'a [ArtifactInitialManifestV4],
}
impl<'a> From<&'a EvidenceEnvelopeV16> for CanonicalEnvelopeV16<'a> {
    fn from(envelope: &'a EvidenceEnvelopeV16) -> Self {
        Self {
            schema_version: envelope.schema_version(),
            request_id: envelope.request_id(),
            request_record: envelope.request_record(),
            usage_fact: envelope.usage_fact(),
            billing_context: envelope.billing_context(),
            rating_context: envelope.rating_context(),
            cost_fact: envelope.initial_cost_fact(),
            usd_initial_capture: envelope.usd_initial_capture(),
            credit_settlement: envelope.credit_settlement(),
            credit_transaction: envelope.credit_transaction(),
            credit_balance_projection: envelope.credit_balance_projection(),
            diagnostic_timeline_schema_version: envelope.diagnostic_timeline.schema_version(),
            diagnostic_timeline_payload: envelope.diagnostic_timeline.canonical_payload(),
            diagnostic_timeline_digest: envelope.diagnostic_timeline.digest().to_hex(),
            artifact_initial_manifests: envelope.artifact_initial_manifests(),
        }
    }
}

#[derive(Default)]
struct DigestCountingWriter {
    bytes: usize,
    digest: Sha256,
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

#[cfg(test)]
mod tests;
