use std::{
    fmt,
    io::Write,
    sync::{Arc, Mutex},
};

use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    cost::rating::{
        CostFactDraft, RatingContextSnapshot, RatingEngineInput, RatingRequestOutcome,
        RatingStatus, ReportedCostEvidence, rate_cost_fact, rate_model_free_cost_fact,
    },
    credit::{
        CreditProjectionMutationDraft, CreditSettlementDraft, CreditTransactionDraft,
        TerminalCreditSettlementDraft,
    },
    schema::enum_def::{
        ActualResponseMode, BillingMode, DownstreamProtocol, ExecutionStage, ModelKind,
        ProxyErrorCode, RequestOperation, RequestRecordStatus, RequestStreamMode,
        ResponseVisibility, TimeoutPhase, UpstreamOutcome, UpstreamProfileType, UpstreamProtocol,
    },
    service::{
        artifact::{ArtifactInitialManifestV4, ArtifactKindV4, ArtifactOwnershipGuard},
        billing_context::{BILLING_CONTEXT_SCHEMA_VERSION, BillingContextSnapshot},
        runtime::credit::CreditRuntimeLease,
    },
    usage::{UsageBillability, UsageFact, UsageProducerProfile},
};

use super::{
    ApiKeySnapshot, DiagnosticEventKindV3, DiagnosticEventV3, ErrorFacts, MAX_DIAGNOSTIC_EVENTS_V3,
    ModelSnapshot, NormalizedText, ProviderKeySnapshot, ProviderSnapshot, RequestRecord,
    RequestRecordId, RequestTiming, SourceSnapshot, TargetSnapshot, UpstreamSnapshot, UrlSnapshot,
    validate_actual_response,
};

pub(crate) const EVIDENCE_ENVELOPE_SCHEMA_VERSION_V11: u32 = 11;
pub(crate) const MAX_ARTIFACT_INITIAL_MANIFESTS_V4: usize = 4;

/// Immutable, process-local payload admitted by the reliable evidence writer.
///
/// The canonical representation is streamed into a counter and SHA-256. The
/// writer never retains a second full canonical byte buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvidenceEnvelopeV11 {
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
    _artifact_ownership: Vec<ArtifactOwnershipGuard>,
    credit_lease_ownership: Option<CreditLeaseOwnership>,
    canonical_size_bytes: usize,
    content_sha256: String,
    _sealed: (),
}

#[derive(Clone)]
struct CreditLeaseOwnership(Arc<Mutex<Option<CreditRuntimeLease>>>);

impl CreditLeaseOwnership {
    fn new(lease: CreditRuntimeLease) -> Self {
        Self(Arc::new(Mutex::new(Some(lease))))
    }

    fn take(&self) -> Option<CreditRuntimeLease> {
        self.0
            .lock()
            .expect("credit lease ownership lock poisoned")
            .take()
    }
}

impl fmt::Debug for CreditLeaseOwnership {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("CreditLeaseOwnership(..)")
    }
}

impl PartialEq for CreditLeaseOwnership {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for CreditLeaseOwnership {}
impl EvidenceEnvelopeV11 {
    #[cfg(test)]
    pub(crate) fn try_new(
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

    #[cfg(test)]
    pub(crate) fn try_new_with_usage_fact(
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
    pub(crate) fn try_new_with_cost_evidence(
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
    pub(crate) fn try_new_with_billing_evidence(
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
            _artifact_ownership: Vec::new(),
            credit_lease_ownership: None,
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

    pub(crate) fn validate_request_parts(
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

    pub(crate) fn request_id(&self) -> &RequestRecordId {
        &self.request_id
    }

    pub(crate) const fn schema_version(&self) -> u32 {
        EVIDENCE_ENVELOPE_SCHEMA_VERSION_V11
    }

    pub(crate) fn request_record(&self) -> &RequestRecord {
        &self.request_record
    }

    pub(crate) fn usage_fact(&self) -> Option<&UsageFact> {
        self.usage_fact.as_ref()
    }

    pub(crate) fn billing_context(&self) -> Option<&BillingContextSnapshot> {
        self.billing_context.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn rating_context(&self) -> Option<&RatingContextSnapshot> {
        self.rating_context.as_ref()
    }

    pub(crate) fn initial_cost_fact(&self) -> Option<&CostFactDraft> {
        self.initial_cost_fact.as_ref()
    }

    pub(crate) fn credit_settlement(&self) -> Option<&CreditSettlementDraft> {
        self.credit_settlement.as_ref()
    }

    pub(crate) fn credit_transaction(&self) -> Option<&CreditTransactionDraft> {
        self.credit_transaction.as_ref()
    }

    pub(crate) fn credit_balance_projection(&self) -> Option<&CreditProjectionMutationDraft> {
        self.credit_balance_projection.as_ref()
    }

    pub(crate) fn reported_cost_evidence(&self) -> Option<&ReportedCostEvidence> {
        self.reported_cost_evidence.as_ref()
    }

    pub(crate) fn diagnostic_events(&self) -> &[DiagnosticEventV3] {
        &self.diagnostic_events
    }

    pub(crate) fn artifact_initial_manifests(&self) -> &[ArtifactInitialManifestV4] {
        &self.artifact_initial_manifests
    }

    pub(crate) fn retain_artifact_ownership(
        mut self,
        ownership: Vec<ArtifactOwnershipGuard>,
    ) -> Self {
        debug_assert!(ownership.iter().all(|guard| {
            self.artifact_initial_manifests
                .iter()
                .any(|manifest| guard.matches(manifest.request_id(), manifest.artifact_kind()))
        }));
        self._artifact_ownership = ownership;
        self
    }

    pub(crate) fn retain_credit_lease(mut self, lease: Option<CreditRuntimeLease>) -> Self {
        self.credit_lease_ownership = lease.map(CreditLeaseOwnership::new);
        self
    }

    pub(crate) fn take_credit_lease(&self) -> Option<CreditRuntimeLease> {
        self.credit_lease_ownership
            .as_ref()
            .and_then(CreditLeaseOwnership::take)
    }

    pub(crate) const fn canonical_size_bytes(&self) -> usize {
        self.canonical_size_bytes
    }

    pub(crate) fn content_sha256(&self) -> &str {
        &self.content_sha256
    }

    #[cfg(test)]
    fn canonical_bytes(&self) -> Vec<u8> {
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

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum EvidenceEnvelopeValidationError {
    #[error("evidence envelope request_id does not match RequestRecord")]
    RequestIdMismatch,
    #[error("evidence envelope RequestRecord actual response facts are invalid")]
    ActualResponseFactsInvalid,
    #[error("evidence envelope UsageFact is incompatible with the immutable request facts")]
    UsageFactInvalid,
    #[error("evidence envelope BillingContext is incompatible with the immutable request facts")]
    BillingContextInvalid,
    #[error("evidence envelope rating context is incompatible with the immutable request facts")]
    RatingContextInvalid,
    #[error("evidence envelope initial CostFact is missing or does not match deterministic rating")]
    InitialCostFactInvalid,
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
        || request_record
            .timing
            .upstream_request_sent_after_ms
            .is_none()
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

    if reported_cost_evidence.is_none() {
        return Err(EvidenceEnvelopeValidationError::ReportedCostEvidenceInvalid);
    }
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

pub(super) fn build_initial_cost_fact(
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

pub(super) fn build_terminal_credit_settlement(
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
        credit.facts.account_id,
        fx.fact_id,
        fx.source_currency.clone(),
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

pub(crate) fn rating_request_outcome(record: &RequestRecord) -> RatingRequestOutcome {
    match record.outcome.status {
        crate::schema::enum_def::RequestRecordStatus::Success => RatingRequestOutcome::Succeeded,
        crate::schema::enum_def::RequestRecordStatus::Cancelled => RatingRequestOutcome::Cancelled,
        crate::schema::enum_def::RequestRecordStatus::Error
            if record.upstream_outcome == UpstreamOutcome::Indeterminate =>
        {
            RatingRequestOutcome::Indeterminate
        }
        crate::schema::enum_def::RequestRecordStatus::Error => RatingRequestOutcome::Failed,
    }
}

#[cfg(test)]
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

#[cfg(test)]
fn test_cost_evidence_for_record(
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
        let pricing_at = request_record.timing.received_at.saturating_add(
            request_record
                .timing
                .upstream_request_sent_after_ms
                .unwrap_or(0),
        );
        Some(
            RatingContextSnapshot::try_new(
                pricing_at,
                target.provider.id,
                target.model.id,
                source.id,
                None,
                None,
                None,
                crate::cost::rating::RatingContextState::MissingBinding,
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
        crate::schema::enum_def::ReportedCostProfile::None,
        crate::cost::rating::ReportedCostState::Absent,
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
                .provider_key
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

impl<'a> From<&'a ProviderKeySnapshot> for CanonicalProviderKeyV11<'a> {
    fn from(value: &'a ProviderKeySnapshot) -> Self {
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
            summary: CanonicalNormalizedTextV11::from(&value.summary),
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
mod tests {
    use super::*;
    use crate::{
        database::request_record::{models_list_record_fixture, success_record_fixture},
        service::artifact::{
            ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
            ArtifactInitialManifestV4, ArtifactKindV4, ArtifactObjectKeyV1,
            ArtifactPartialReasonV4, CompleteArtifactManifestInputV4,
            FailedArtifactManifestInputV4, PartialArtifactManifestInputV4,
        },
        service::request_evidence::{
            DiagnosticCollectorV3, DiagnosticDetailV3, DiagnosticScopeV3,
            ProviderKeySelectedDetailV1, ProviderKeySelectionStrategyV1, TransformIssueDetailV3,
            TransformSegmentSummaryDetailV3, TransformSegmentV3,
        },
        service::transform::{
            TransformAction, TransformFailureOrigin, TransformOutcomeKind, TransformPhase,
            TransformReasonCode, TransformSemanticUnit,
        },
        usage::{
            UsageDetail, UsageEvidenceSource, UsageFinality, UsageMeter, UsageObservation,
            UsageProducerProfile,
        },
    };

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    fn envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
        envelope_with_events(record, Vec::new())
    }

    fn envelope_with_events(
        record: RequestRecord,
        diagnostic_events: Vec<DiagnosticEventV3>,
    ) -> EvidenceEnvelopeV11 {
        EvidenceEnvelopeV11::try_new(
            RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
            record,
            diagnostic_events,
            Vec::new(),
        )
        .expect("fixture should produce a valid envelope")
    }

    fn envelope_with_artifacts(
        record: RequestRecord,
        artifact_initial_manifests: Vec<ArtifactInitialManifestV4>,
    ) -> EvidenceEnvelopeV11 {
        EvidenceEnvelopeV11::try_new(
            RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
            record,
            Vec::new(),
            artifact_initial_manifests,
        )
        .expect("Artifact fixture should produce a valid envelope")
    }

    fn complete_openai_usage_fact(
        uncached_input: i64,
        uncached_source: UsageEvidenceSource,
        finality: UsageFinality,
        include_reasoning_detail: bool,
    ) -> UsageFact {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
        for (meter, quantity, source) in [
            (
                UsageMeter::TokenUncachedInput,
                uncached_input,
                uncached_source,
            ),
            (
                UsageMeter::TokenCacheRead,
                3,
                UsageEvidenceSource::ProviderReported,
            ),
            (
                UsageMeter::TokenOutput,
                5,
                UsageEvidenceSource::ProviderReported,
            ),
            (
                UsageMeter::ImageInputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            ),
            (
                UsageMeter::ImageOutputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            ),
        ] {
            observation
                .observe_meter(meter, quantity, source)
                .expect("complete UsageFact fixture meter should be valid");
        }
        if include_reasoning_detail {
            observation
                .observe_detail(
                    UsageDetail::ReasoningOutputTokens,
                    2,
                    UsageEvidenceSource::ProviderReported,
                )
                .expect("complete UsageFact fixture detail should be valid");
        }
        UsageFact::freeze(observation, finality)
            .expect("complete UsageFact fixture should freeze")
            .fact
    }

    fn complete_manifest(
        request_id: &str,
        artifact_kind: ArtifactKindV4,
        captured_at: i64,
    ) -> ArtifactInitialManifestV4 {
        complete_manifest_with_backend(
            request_id,
            artifact_kind,
            captured_at,
            crate::service::artifact::ArtifactStorageBackendV4::Local,
        )
    }

    fn complete_manifest_with_backend(
        request_id: &str,
        artifact_kind: ArtifactKindV4,
        captured_at: i64,
        storage_backend: crate::service::artifact::ArtifactStorageBackendV4,
    ) -> ArtifactInitialManifestV4 {
        let request_id = RequestRecordId::parse(request_id).expect("request id should parse");
        ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
            object_key: ArtifactObjectKeyV1::for_request(&request_id, artifact_kind),
            request_id,
            artifact_kind,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 11,
            stored_size_bytes: 31,
            content_sha256: "a".repeat(64),
            object_sha256: "b".repeat(64),
            storage_backend,
            captured_at,
        })
        .expect("complete Artifact fixture should be valid")
    }

    fn failed_manifest(
        request_id: &str,
        artifact_kind: ArtifactKindV4,
        captured_at: i64,
    ) -> ArtifactInitialManifestV4 {
        ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: RequestRecordId::parse(request_id).expect("request id should parse"),
            artifact_kind,
            failure_code: ArtifactFailureCodeV4::BodyReadFailed,
            content_type: ArtifactContentTypeV4::Unknown,
            content_encoding: ArtifactContentEncodingV4::Other,
            original_size_bytes: None,
            captured_at,
        })
        .expect("failed Artifact fixture should be valid")
    }

    fn partial_manifest(
        request_id: &str,
        artifact_kind: ArtifactKindV4,
        partial_reason: ArtifactPartialReasonV4,
        captured_at: i64,
    ) -> ArtifactInitialManifestV4 {
        let request_id = RequestRecordId::parse(request_id).expect("request id should parse");
        ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
            object_key: ArtifactObjectKeyV1::for_request(&request_id, artifact_kind),
            request_id,
            artifact_kind,
            partial_reason,
            content_type: ArtifactContentTypeV4::Text,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 7,
            stored_size_bytes: 27,
            content_sha256: "c".repeat(64),
            object_sha256: "d".repeat(64),
            storage_backend: crate::service::artifact::ArtifactStorageBackendV4::Local,
            captured_at,
        })
        .expect("partial Artifact fixture should be valid")
    }

    fn diagnostic_events(governance_first: bool, eligible_count: u32) -> Vec<DiagnosticEventV3> {
        let mut collector = DiagnosticCollectorV3::new(
            RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
        );
        let governance = DiagnosticDetailV3::GovernanceAdmitted;
        let provider_key = DiagnosticDetailV3::ProviderKeySelected(ProviderKeySelectedDetailV1 {
            strategy: ProviderKeySelectionStrategyV1::Queue,
            eligible_count,
            provider_key_id: 17,
        });
        let ordered = if governance_first {
            [governance, provider_key]
        } else {
            [provider_key, governance]
        };
        for (offset, detail) in ordered.into_iter().enumerate() {
            collector
                .try_record(ExecutionStage::Governance, offset as i64, detail)
                .expect("diagnostic fixture should be valid");
        }
        collector.into_events()
    }

    fn transform_events(failure_origin: Option<TransformFailureOrigin>) -> Vec<DiagnosticEventV3> {
        let mut collector = DiagnosticCollectorV3::new(
            RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
        );
        collector
            .record_transform_segment(
                ExecutionStage::Transform,
                9,
                TransformSegmentV3::Request,
                vec![
                    DiagnosticDetailV3::TransformIssueGrouped(TransformIssueDetailV3 {
                        segment: TransformSegmentV3::Request,
                        phase: TransformPhase::RequestDecode,
                        semantic_unit: TransformSemanticUnit::RequestEnvelope,
                        outcome: TransformOutcomeKind::ExplicitReject,
                        action: TransformAction::Reject,
                        reason_code: TransformReasonCode::InvalidProtocolShape,
                        occurrence_count: 1,
                        first_internal_sequence: 1,
                        failure_origin,
                    }),
                    DiagnosticDetailV3::TransformSegmentSummarized(
                        TransformSegmentSummaryDetailV3 {
                            segment: TransformSegmentV3::Request,
                            total_fact_count: 1,
                            internal_retained_count: 1,
                            internal_dropped_count: 0,
                            issue_group_retained_count: 1,
                            omitted_fatal_issue_fact_count: 0,
                            omitted_reject_issue_fact_count: 0,
                            omitted_major_loss_issue_fact_count: 0,
                            omitted_observation_degraded_issue_fact_count: 0,
                            omitted_minor_loss_issue_fact_count: 0,
                            passthrough_count: 0,
                            lossless_count: 0,
                            controlled_loss_minor_count: 0,
                            controlled_loss_major_count: 0,
                            explicit_reject_count: 1,
                            fatal_error_count: 0,
                            observation_degraded_count: 0,
                            highest_outcome: TransformOutcomeKind::ExplicitReject,
                        },
                    ),
                ],
            )
            .expect("Transform digest fixture should be valid");
        collector.into_events()
    }

    #[test]
    fn canonical_v11_zero_artifact_golden_bytes_and_digest_are_stable() {
        let envelope = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_000));
        let bytes = envelope.canonical_bytes();

        assert_eq!(
            std::str::from_utf8(&bytes).expect("canonical JSON should be UTF-8"),
            r#"{"schema_version":11,"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","request_record":{"identity":{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","client_request_id":null,"api_key":{"id":101,"name":"deleted-later-api-key","key_prefix":"cyde","key_last4":"last"},"client_ip":"127.0.0.1"},"request":{"operation":"MODELS_LIST","downstream_protocol":"OPENAI","stream_mode":"NON_STREAMING","downstream_method":"GET","downstream_request_url":{"value":"/ai/openai/v1/models","truncated":false,"original_bytes":20},"requested_model_name":null,"base_requested_model_name":null,"resolved_patch_suffix":null},"target":null,"upstream":null,"outcome":{"status":"SUCCESS","stage":"downstream_send","visibility":"headers_committed","upstream_outcome":"NOT_DISPATCHED","actual_response_mode":"NON_STREAMING","downstream_http_status":200,"error":null},"timing":{"received_at":1700000000000,"completed_at":1700000000025,"total_duration_ms":25,"upstream_request_sent_after_ms":null,"upstream_response_headers_after_ms":null,"upstream_first_body_chunk_after_ms":null,"first_response_body_after_ms":null,"first_token_after_ms":null,"max_upstream_response_idle_ms":null}},"usage_fact":null,"rating_context":null,"cost_fact":null,"credit_settlement":null,"credit_transaction":null,"credit_balance_projection":null,"reported_cost_evidence":null,"diagnostic_events":[],"artifact_initial_manifests":[]}"#
        );
        assert_eq!(
            envelope.content_sha256(),
            "f3898c328b3eed9bc0bb9e0b1cd8507cea97d3401b0104335233788b8dc43eb2"
        );
        assert_eq!(envelope.schema_version(), 11);
        assert!(envelope.diagnostic_events().is_empty());
        assert_eq!(envelope.canonical_size_bytes(), bytes.len());
    }

    #[test]
    fn canonical_v11_usage_fact_presence_quantity_source_and_status_are_digest_sensitive() {
        let record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let request_id = record.request_id.clone();
        let build = |fact| {
            EvidenceEnvelopeV11::try_new_with_usage_fact(
                request_id.clone(),
                record.clone(),
                Some(fact),
                Vec::new(),
                Vec::new(),
            )
            .expect("typed UsageFact should match the OpenAI generation record")
        };

        let baseline = build(complete_openai_usage_fact(
            7,
            UsageEvidenceSource::ProviderReported,
            UsageFinality::Final,
            true,
        ));
        let quantity_changed = build(complete_openai_usage_fact(
            8,
            UsageEvidenceSource::ProviderReported,
            UsageFinality::Final,
            true,
        ));
        let source_changed = build(complete_openai_usage_fact(
            7,
            UsageEvidenceSource::DerivedExact,
            UsageFinality::Final,
            true,
        ));
        let finality_changed = build(complete_openai_usage_fact(
            7,
            UsageEvidenceSource::ProviderReported,
            UsageFinality::NonFinal,
            true,
        ));
        let completeness_changed = build(complete_openai_usage_fact(
            7,
            UsageEvidenceSource::ProviderReported,
            UsageFinality::Final,
            false,
        ));

        assert!(baseline.usage_fact().is_some());
        assert_ne!(baseline.content_sha256(), quantity_changed.content_sha256());
        assert_ne!(baseline.content_sha256(), source_changed.content_sha256());
        assert_ne!(baseline.content_sha256(), finality_changed.content_sha256());
        assert_ne!(
            baseline.content_sha256(),
            completeness_changed.content_sha256()
        );

        assert_eq!(
            EvidenceEnvelopeV11::try_new_with_usage_fact(
                request_id.clone(),
                record,
                None,
                Vec::new(),
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::UsageFactInvalid,
        );
        let models = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        assert_eq!(
            EvidenceEnvelopeV11::try_new_with_usage_fact(
                models.request_id.clone(),
                models,
                baseline.usage_fact().cloned(),
                Vec::new(),
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::UsageFactInvalid,
        );
    }

    #[test]
    fn canonical_v11_model_free_fact_is_explicit_and_has_no_rating_context() {
        let record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let usage = complete_openai_usage_fact(
            7,
            UsageEvidenceSource::ProviderReported,
            UsageFinality::Final,
            true,
        );
        let (_, _, reported) =
            test_cost_evidence_for_record(&record, Some(&usage)).expect("reported fixture");
        let fact = rate_model_free_cost_fact(&usage, rating_request_outcome(&record))
            .expect("FREE CostFact should build");
        let envelope = EvidenceEnvelopeV11::try_new_with_cost_evidence(
            record.request_id.clone(),
            record,
            Some(usage),
            None,
            Some(fact),
            reported,
            Vec::new(),
            Vec::new(),
        )
        .expect("FREE V11 envelope should validate");
        let canonical = String::from_utf8(envelope.canonical_bytes()).unwrap();
        assert!(canonical.contains("\"billing_mode\":\"FREE\""));
        assert!(canonical.contains("\"non_billable_reason\":\"MODEL_FREE\""));
        assert!(canonical.contains("\"status\":\"NOT_BILLABLE\""));
        assert!(canonical.contains("\"rating_context\":null"));
    }

    #[test]
    fn v11_cost_evidence_invariants_and_canonical_order_are_enforced() {
        let record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let usage = complete_openai_usage_fact(
            7,
            UsageEvidenceSource::ProviderReported,
            UsageFinality::Final,
            true,
        );
        let (context, cost, reported) =
            test_cost_evidence_for_record(&record, Some(&usage)).expect("V11 cost fixtures");
        let build = |context, cost, reported| {
            EvidenceEnvelopeV11::try_new_with_cost_evidence(
                record.request_id.clone(),
                record.clone(),
                Some(usage.clone()),
                context,
                cost,
                reported,
                Vec::new(),
                Vec::new(),
            )
        };
        let valid = build(context.clone(), cost.clone(), reported.clone()).unwrap();
        let canonical = String::from_utf8(valid.canonical_bytes()).unwrap();
        let context_position = canonical.find("\"rating_context\":{").unwrap();
        let cost_position = canonical.find("\"cost_fact\":{").unwrap();
        let lines_position = canonical.find("\"lines\":").unwrap();
        let issues_position = canonical.find("\"issues\":").unwrap();
        let reported_position = canonical.find("\"reported_cost_evidence\":{").unwrap();
        assert!(context_position < cost_position);
        assert!(cost_position < lines_position && lines_position < issues_position);
        assert!(issues_position < reported_position);
        assert_eq!(valid.rating_context(), context.as_ref());
        assert_eq!(valid.initial_cost_fact(), cost.as_ref());
        assert_eq!(valid.reported_cost_evidence(), reported.as_ref());

        assert_eq!(
            build(None, cost.clone(), reported.clone()).unwrap_err(),
            EvidenceEnvelopeValidationError::RatingContextInvalid,
        );
        assert_eq!(
            build(context.clone(), None, reported.clone()).unwrap_err(),
            EvidenceEnvelopeValidationError::InitialCostFactInvalid,
        );
        assert_eq!(
            build(context.clone(), cost.clone(), None).unwrap_err(),
            EvidenceEnvelopeValidationError::ReportedCostEvidenceInvalid,
        );

        let mismatched_cost = rate_cost_fact(RatingEngineInput {
            request_outcome: RatingRequestOutcome::Failed,
            usage: &usage,
            context: context.as_ref(),
        })
        .unwrap();
        assert_eq!(
            build(context.clone(), Some(mismatched_cost), reported.clone()).unwrap_err(),
            EvidenceEnvelopeValidationError::InitialCostFactInvalid,
        );

        let changed_reported = ReportedCostEvidence::try_new(
            crate::schema::enum_def::ReportedCostProfile::None,
            crate::cost::rating::ReportedCostState::Absent,
            None,
            None,
            None,
            None,
            None,
            record.timing.completed_at.saturating_sub(1),
        )
        .unwrap();
        let changed = build(context, cost, Some(changed_reported)).unwrap();
        assert_ne!(valid.content_sha256(), changed.content_sha256());
        assert_ne!(valid.canonical_size_bytes(), 0);
        assert_eq!(valid.canonical_size_bytes(), valid.canonical_bytes().len());
    }

    #[test]
    fn v11_not_billable_and_not_dispatched_shapes_are_explicit() {
        let mut count_tokens = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        count_tokens.operation = RequestOperation::CountTokens;
        count_tokens
            .target
            .as_mut()
            .unwrap()
            .source
            .as_mut()
            .unwrap()
            .upstream_protocol = UpstreamProtocol::Gemini;
        let usage = UsageFact::freeze(
            crate::usage::UsageObservation::dispatched(UsageProducerProfile::GeminiCountTokens),
            UsageFinality::Final,
        )
        .unwrap()
        .fact;
        let (context, cost, reported) =
            test_cost_evidence_for_record(&count_tokens, Some(&usage)).unwrap();
        assert!(context.is_none());
        assert_eq!(
            cost.as_ref().unwrap().status(),
            crate::cost::rating::RatingStatus::NotBillable
        );
        let valid = EvidenceEnvelopeV11::try_new_with_cost_evidence(
            count_tokens.request_id.clone(),
            count_tokens.clone(),
            Some(usage.clone()),
            None,
            cost.clone(),
            reported.clone(),
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        assert!(valid.rating_context().is_none());

        let target = count_tokens.target.as_ref().unwrap();
        let source = target.source.as_ref().unwrap();
        let illegal_context = RatingContextSnapshot::try_new(
            count_tokens.timing.received_at,
            target.provider.id,
            target.model.id,
            source.id,
            None,
            None,
            None,
            crate::cost::rating::RatingContextState::MissingBinding,
        )
        .unwrap();
        assert_eq!(
            EvidenceEnvelopeV11::try_new_with_cost_evidence(
                count_tokens.request_id.clone(),
                count_tokens,
                Some(usage),
                Some(illegal_context),
                cost,
                reported,
                Vec::new(),
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::RatingContextInvalid,
        );

        let models = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let stray_reported = ReportedCostEvidence::try_new(
            crate::schema::enum_def::ReportedCostProfile::None,
            crate::cost::rating::ReportedCostState::Absent,
            None,
            None,
            None,
            None,
            None,
            models.timing.completed_at,
        )
        .unwrap();
        assert_eq!(
            EvidenceEnvelopeV11::try_new_with_cost_evidence(
                models.request_id.clone(),
                models,
                None,
                None,
                None,
                Some(stray_reported),
                Vec::new(),
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::InitialCostFactInvalid,
        );
    }

    fn expected_canonical_with_artifacts(artifact_json: &str) -> String {
        let zero = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_000));
        let canonical = String::from_utf8(zero.canonical_bytes()).expect("canonical JSON is UTF-8");
        let prefix = canonical
            .strip_suffix("\"artifact_initial_manifests\":[]}")
            .expect("zero-Artifact canonical fixture has the fixed terminal field");
        format!("{prefix}\"artifact_initial_manifests\":{artifact_json}}}")
    }

    #[test]
    fn canonical_v11_one_complete_artifact_golden_bytes_and_digest_are_stable() {
        let manifest = complete_manifest(
            REQUEST_ID,
            ArtifactKindV4::DownstreamRequest,
            1_700_000_000_030,
        );
        let envelope = envelope_with_artifacts(
            models_list_record_fixture(REQUEST_ID, 1_700_000_000_000),
            vec![manifest],
        );
        let expected_artifacts = concat!(
            r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"DOWNSTREAM_REQUEST","capture_outcome":"COMPLETE","partial_reason":null,"failure_code":null,"body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":"GZIP_V1","content_type":"JSON","content_encoding":"IDENTITY","original_size_bytes":11,"stored_size_bytes":31,"content_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","object_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","storage_backend":"LOCAL","object_key":"objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/downstream-request.body.gz","captured_at":1700000000030}]"#,
        );

        assert_eq!(
            String::from_utf8(envelope.canonical_bytes()).unwrap(),
            expected_canonical_with_artifacts(expected_artifacts),
        );
        assert_eq!(
            envelope.content_sha256(),
            "c218ef2870348a0657afe1e26aba05bea31e3969ab094bba5f2ff883b49cf31c"
        );
        assert_eq!(envelope.artifact_initial_manifests().len(), 1);
    }

    #[test]
    fn canonical_v11_digest_is_storage_backend_sensitive() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let local = envelope_with_artifacts(
            record.clone(),
            vec![complete_manifest_with_backend(
                REQUEST_ID,
                ArtifactKindV4::DownstreamRequest,
                1_700_000_000_030,
                crate::service::artifact::ArtifactStorageBackendV4::Local,
            )],
        );
        let s3 = envelope_with_artifacts(
            record,
            vec![complete_manifest_with_backend(
                REQUEST_ID,
                ArtifactKindV4::DownstreamRequest,
                1_700_000_000_030,
                crate::service::artifact::ArtifactStorageBackendV4::S3,
            )],
        );

        assert_ne!(local.content_sha256(), s3.content_sha256());
        assert!(
            String::from_utf8(s3.canonical_bytes())
                .unwrap()
                .contains("\"storage_backend\":\"S3\"")
        );
    }

    #[test]
    fn canonical_v11_two_mixed_artifact_golden_bytes_and_digest_are_stable() {
        let downstream = failed_manifest(
            REQUEST_ID,
            ArtifactKindV4::DownstreamRequest,
            1_700_000_000_030,
        );
        let upstream = complete_manifest(
            REQUEST_ID,
            ArtifactKindV4::UpstreamRequest,
            1_700_000_000_040,
        );
        let envelope = envelope_with_artifacts(
            models_list_record_fixture(REQUEST_ID, 1_700_000_000_000),
            vec![downstream, upstream],
        );
        let expected_artifacts = concat!(
            r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"DOWNSTREAM_REQUEST","capture_outcome":"FAILED","partial_reason":null,"failure_code":"BODY_READ_FAILED","body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":null,"content_type":"UNKNOWN","content_encoding":"OTHER","original_size_bytes":null,"stored_size_bytes":null,"content_sha256":null,"object_sha256":null,"storage_backend":null,"object_key":null,"captured_at":1700000000030},{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"UPSTREAM_REQUEST","capture_outcome":"COMPLETE","partial_reason":null,"failure_code":null,"body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":"GZIP_V1","content_type":"JSON","content_encoding":"IDENTITY","original_size_bytes":11,"stored_size_bytes":31,"content_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","object_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","storage_backend":"LOCAL","object_key":"objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.body.gz","captured_at":1700000000040}]"#,
        );

        let canonical = String::from_utf8(envelope.canonical_bytes()).unwrap();
        assert_eq!(
            canonical,
            expected_canonical_with_artifacts(expected_artifacts),
        );
        assert_eq!(
            envelope.content_sha256(),
            "ab64aa8d2c411a0523d8634232050386126477d43c7988e84856e0d674f44244"
        );
        for current_state_field in [
            "object_state",
            "object_state_updated_at",
            "last_verified_at",
        ] {
            assert!(!canonical.contains(current_state_field));
        }
    }

    #[test]
    fn canonical_v11_full_diagnostic_and_artifact_golden_is_stable() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let envelope = EvidenceEnvelopeV11::try_new(
            record.request_id.clone(),
            record,
            diagnostic_events(true, 3),
            vec![
                failed_manifest(
                    REQUEST_ID,
                    ArtifactKindV4::DownstreamRequest,
                    1_700_000_000_030,
                ),
                complete_manifest(
                    REQUEST_ID,
                    ArtifactKindV4::UpstreamRequest,
                    1_700_000_000_040,
                ),
            ],
        )
        .expect("full Diagnostic/Artifact Envelope V11 should be valid");
        let expected_diagnostics = concat!(
            r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","sequence":1,"scope":"API_KEY_GOVERNANCE","stage":"governance","kind":"GOVERNANCE_ADMITTED","event_schema_version":3,"occurred_after_ms":0,"summary":{"value":"API Key governance admitted the request.","truncated":false,"original_bytes":40},"detail":{"detail_kind":"GOVERNANCE_ADMITTED"}},{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","sequence":2,"scope":"PROVIDER_KEY","stage":"governance","kind":"PROVIDER_KEY_SELECTED","event_schema_version":3,"occurred_after_ms":1,"summary":{"value":"Selected Provider Key 17 using QUEUE from 3 eligible keys.","truncated":false,"original_bytes":58},"detail":{"detail_kind":"PROVIDER_KEY_SELECTED","detail":{"strategy":"QUEUE","eligible_count":3,"provider_key_id":17}}}]"#,
        );
        let expected_artifacts = concat!(
            r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"DOWNSTREAM_REQUEST","capture_outcome":"FAILED","partial_reason":null,"failure_code":"BODY_READ_FAILED","body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":null,"content_type":"UNKNOWN","content_encoding":"OTHER","original_size_bytes":null,"stored_size_bytes":null,"content_sha256":null,"object_sha256":null,"storage_backend":null,"object_key":null,"captured_at":1700000000030},{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"UPSTREAM_REQUEST","capture_outcome":"COMPLETE","partial_reason":null,"failure_code":null,"body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":"GZIP_V1","content_type":"JSON","content_encoding":"IDENTITY","original_size_bytes":11,"stored_size_bytes":31,"content_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","object_sha256":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","storage_backend":"LOCAL","object_key":"objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-request.body.gz","captured_at":1700000000040}]"#,
        );
        let expected = expected_canonical_with_artifacts(expected_artifacts).replacen(
            "\"diagnostic_events\":[]",
            &format!("\"diagnostic_events\":{expected_diagnostics}"),
            1,
        );

        assert_eq!(
            String::from_utf8(envelope.canonical_bytes()).unwrap(),
            expected
        );
        assert_eq!(
            envelope.content_sha256(),
            "918a06b6d2f925d9e5906b2a58799ef8d8284313d11f95c57d7e0337e4f5eb01"
        );
        assert_eq!(envelope.diagnostic_events().len(), 2);
        assert_eq!(envelope.artifact_initial_manifests().len(), 2);
    }

    #[test]
    fn canonical_v11_partial_reason_is_stable_and_participates_in_the_digest() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let timeout = envelope_with_artifacts(
            record.clone(),
            vec![partial_manifest(
                REQUEST_ID,
                ArtifactKindV4::UpstreamResponse,
                ArtifactPartialReasonV4::Timeout,
                1_700_000_000_050,
            )],
        );
        let expected_artifacts = concat!(
            r#"[{"request_id":"5f1cc9e5-12f7-45eb-a020-71a0b742fef5","artifact_kind":"UPSTREAM_RESPONSE","capture_outcome":"PARTIAL","partial_reason":"TIMEOUT","failure_code":null,"body_representation":"EXACT_APPLICATION_BODY_V1","storage_format":"GZIP_V1","content_type":"TEXT","content_encoding":"IDENTITY","original_size_bytes":7,"stored_size_bytes":27,"content_sha256":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","object_sha256":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","storage_backend":"LOCAL","object_key":"objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/upstream-response.body.gz","captured_at":1700000000050}]"#,
        );
        assert_eq!(
            String::from_utf8(timeout.canonical_bytes()).unwrap(),
            expected_canonical_with_artifacts(expected_artifacts),
        );

        let cancelled = envelope_with_artifacts(
            record,
            vec![partial_manifest(
                REQUEST_ID,
                ArtifactKindV4::UpstreamResponse,
                ArtifactPartialReasonV4::ClientCancelled,
                1_700_000_000_050,
            )],
        );
        assert_ne!(timeout.content_sha256(), cancelled.content_sha256());
        assert_eq!(
            timeout.content_sha256(),
            "ef20e596586a5cdac118a3d989fc0c0082aa39ec68a8be7d092d13c212b38c32"
        );
    }

    #[test]
    fn canonical_v11_four_artifact_golden_digest_order_and_count_are_stable() {
        let manifests = [
            ArtifactKindV4::DownstreamRequest,
            ArtifactKindV4::UpstreamRequest,
            ArtifactKindV4::UpstreamResponse,
            ArtifactKindV4::DownstreamResponse,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| complete_manifest(REQUEST_ID, kind, 1_700_000_000_030 + index as i64))
        .collect::<Vec<_>>();
        let envelope = envelope_with_artifacts(
            models_list_record_fixture(REQUEST_ID, 1_700_000_000_000),
            manifests,
        );
        let canonical = String::from_utf8(envelope.canonical_bytes()).unwrap();

        assert_eq!(envelope.schema_version(), 11);
        assert_eq!(envelope.artifact_initial_manifests().len(), 4);
        let positions = [
            "\"artifact_kind\":\"DOWNSTREAM_REQUEST\"",
            "\"artifact_kind\":\"UPSTREAM_REQUEST\"",
            "\"artifact_kind\":\"UPSTREAM_RESPONSE\"",
            "\"artifact_kind\":\"DOWNSTREAM_RESPONSE\"",
        ]
        .map(|token| {
            canonical
                .find(token)
                .expect("canonical kind must be present")
        });
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            envelope.content_sha256(),
            "92f12a34029da0a822a4f940a4e566ed49ae660773245982ca035d48dc3bcdcd",
        );
    }

    #[test]
    fn artifact_count_identity_order_and_duplicate_are_rejected() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
        let downstream = complete_manifest(
            REQUEST_ID,
            ArtifactKindV4::DownstreamRequest,
            1_700_000_000_030,
        );
        let upstream = failed_manifest(
            REQUEST_ID,
            ArtifactKindV4::UpstreamRequest,
            1_700_000_000_040,
        );

        assert_eq!(
            EvidenceEnvelopeV11::try_new(
                request_id.clone(),
                record.clone(),
                Vec::new(),
                vec![downstream.clone(), downstream.clone()],
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::ArtifactInitialManifestKindDuplicate,
        );
        assert_eq!(
            EvidenceEnvelopeV11::try_new(
                request_id.clone(),
                record.clone(),
                Vec::new(),
                vec![upstream.clone(), downstream.clone()],
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::ArtifactInitialManifestOrderInvalid,
        );
        assert_eq!(
            EvidenceEnvelopeV11::try_new(
                request_id.clone(),
                record.clone(),
                Vec::new(),
                vec![
                    downstream.clone(),
                    upstream.clone(),
                    complete_manifest(
                        REQUEST_ID,
                        ArtifactKindV4::UpstreamResponse,
                        1_700_000_000_050,
                    ),
                    complete_manifest(
                        REQUEST_ID,
                        ArtifactKindV4::DownstreamResponse,
                        1_700_000_000_060,
                    ),
                    downstream,
                ],
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::ArtifactInitialManifestCountTooLarge,
        );

        let wrong_request = failed_manifest(
            "6f1cc9e5-12f7-45eb-a020-71a0b742fef6",
            ArtifactKindV4::DownstreamRequest,
            1_700_000_000_030,
        );
        assert_eq!(
            EvidenceEnvelopeV11::try_new(request_id, record, Vec::new(), vec![wrong_request])
                .unwrap_err(),
            EvidenceEnvelopeValidationError::ArtifactInitialManifestRequestIdMismatch,
        );
    }

    #[test]
    fn invalid_actual_response_facts_are_rejected_before_canonicalization() {
        let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
        for (mode, status) in [
            (ActualResponseMode::NotFormed, Some(200)),
            (ActualResponseMode::NonStreaming, None),
            (ActualResponseMode::Streaming, Some(600)),
        ] {
            let mut record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
            record.actual_response_mode = mode;
            record.downstream_http_status = status;
            assert_eq!(
                EvidenceEnvelopeV11::try_new(request_id.clone(), record, Vec::new(), Vec::new(),)
                    .unwrap_err(),
                EvidenceEnvelopeValidationError::ActualResponseFactsInvalid,
            );
        }
    }

    #[test]
    fn diagnostic_detail_and_sequence_changes_participate_in_the_digest() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let original = envelope_with_events(record.clone(), diagnostic_events(true, 3));
        let changed_detail = envelope_with_events(record.clone(), diagnostic_events(true, 4));
        let changed_sequence = envelope_with_events(record, diagnostic_events(false, 3));

        assert_ne!(original.content_sha256(), changed_detail.content_sha256());
        assert_ne!(original.content_sha256(), changed_sequence.content_sha256());
        assert_eq!(original.diagnostic_events().len(), 2);
        let canonical = String::from_utf8(original.canonical_bytes()).unwrap();
        for database_generated_field in ["request_record_id", "event_id", "persisted_at"] {
            assert!(
                !canonical.contains(database_generated_field),
                "database-generated field leaked into canonical V11: {database_generated_field}"
            );
        }
    }

    #[test]
    fn transform_typed_field_not_present_in_summary_participates_in_the_digest() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let without_origin = envelope_with_events(record.clone(), transform_events(None));
        let with_origin = envelope_with_events(
            record,
            transform_events(Some(TransformFailureOrigin::DownstreamInput)),
        );

        assert_eq!(
            without_origin.diagnostic_events()[0].summary(),
            with_origin.diagnostic_events()[0].summary(),
        );
        assert_ne!(
            without_origin.content_sha256(),
            with_origin.content_sha256(),
            "failure_origin must participate in the canonical V11 digest",
        );
    }

    #[test]
    fn maximum_event_and_text_bounds_use_the_single_pass_size_and_digest_writer() {
        let target = "x".repeat(super::super::MAX_DIAGNOSTIC_TEXT_BYTES_V1 + 1);
        let events = DiagnosticCollectorV3::full_contract_for_test(
            RequestRecordId::parse(REQUEST_ID).unwrap(),
            &target,
        )
        .into_events();
        assert_eq!(events.len(), MAX_DIAGNOSTIC_EVENTS_V3);
        assert_eq!(
            events.last().unwrap().kind(),
            DiagnosticEventKindV3::CollectionTruncated
        );

        let envelope = envelope_with_events(
            success_record_fixture(REQUEST_ID, 1_700_000_000_000),
            events,
        );
        assert!(
            envelope.canonical_size_bytes() > 32 * super::super::MAX_DIAGNOSTIC_TEXT_BYTES_V1,
            "the bounded full-contract fixture should still exercise a large canonical payload",
        );
        assert_eq!(envelope.content_sha256().len(), 64);
        assert!(
            envelope.canonical_size_bytes() < 268_435_456,
            "the bounded full V11 fixture must fit the default writer byte budget",
        );

        let source = include_str!("envelope.rs");
        let constructor = source
            .split("pub(crate) fn try_new(")
            .nth(1)
            .expect("V11 constructor should exist")
            .split("pub(crate) fn request_id")
            .next()
            .expect("constructor should precede accessors");
        assert!(constructor.contains("serde_json::to_writer"));
        assert!(!constructor.contains("serde_json::to_vec"));
    }

    #[test]
    fn invalid_diagnostic_identity_sequence_version_mapping_and_count_are_rejected() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
        let valid = diagnostic_events(true, 3);

        let mut wrong_request = valid.clone();
        wrong_request[0].set_request_id_for_test(
            RequestRecordId::parse("6f1cc9e5-12f7-45eb-a020-71a0b742fef6").unwrap(),
        );
        assert_eq!(
            EvidenceEnvelopeV11::try_new(
                request_id.clone(),
                record.clone(),
                wrong_request,
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::DiagnosticEventRequestIdMismatch
        );

        let mut wrong_sequence = valid.clone();
        wrong_sequence[0].set_sequence_for_test(2);
        assert_eq!(
            EvidenceEnvelopeV11::try_new(
                request_id.clone(),
                record.clone(),
                wrong_sequence,
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::DiagnosticEventSequenceInvalid
        );

        let mut wrong_version = valid.clone();
        wrong_version[0].set_schema_version_for_test(1);
        assert_eq!(
            EvidenceEnvelopeV11::try_new(
                request_id.clone(),
                record.clone(),
                wrong_version,
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::UnsupportedDiagnosticEventVersion
        );

        let mut wrong_mapping = valid.clone();
        wrong_mapping[0].set_scope_for_test(DiagnosticScopeV3::Source);
        assert_eq!(
            EvidenceEnvelopeV11::try_new(
                request_id.clone(),
                record.clone(),
                wrong_mapping,
                Vec::new(),
            )
            .unwrap_err(),
            EvidenceEnvelopeValidationError::DiagnosticEventMappingInvalid
        );

        let too_many = vec![valid[0].clone(); MAX_DIAGNOSTIC_EVENTS_V3 + 1];
        assert_eq!(
            EvidenceEnvelopeV11::try_new(request_id, record, too_many, Vec::new()).unwrap_err(),
            EvidenceEnvelopeValidationError::DiagnosticEventCountTooLarge
        );
    }

    #[test]
    fn request_id_mismatch_is_rejected() {
        let record = models_list_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let error = EvidenceEnvelopeV11::try_new(
            RequestRecordId::parse("6f1cc9e5-12f7-45eb-a020-71a0b742fef6").unwrap(),
            record,
            Vec::new(),
            Vec::new(),
        )
        .unwrap_err();
        assert_eq!(error, EvidenceEnvelopeValidationError::RequestIdMismatch);
    }

    #[test]
    fn persisted_fact_changes_the_digest() {
        let original = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_000));
        let changed = envelope(models_list_record_fixture(REQUEST_ID, 1_700_000_000_001));
        assert_ne!(original.content_sha256(), changed.content_sha256());
    }

    #[test]
    fn every_persisted_fact_group_participates_in_the_digest() {
        let original = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
        let original_digest = envelope(original.clone()).content_sha256().to_string();
        let mutations: Vec<Box<dyn Fn(&mut RequestRecord)>> = vec![
            Box::new(|record| record.api_key.name.push_str("-changed")),
            Box::new(|record| record.downstream_method = "PUT".to_string()),
            Box::new(|record| {
                record
                    .target
                    .as_mut()
                    .unwrap()
                    .provider
                    .name
                    .push_str("-changed")
            }),
            Box::new(|record| record.upstream.as_mut().unwrap().http_status = Some(201)),
            Box::new(|record| record.outcome.visibility = ResponseVisibility::BodyStarted),
            Box::new(|record| record.actual_response_mode = ActualResponseMode::Streaming),
            Box::new(|record| record.downstream_http_status = Some(201)),
            Box::new(|record| record.timing.max_upstream_response_idle_ms = Some(11)),
        ];

        for mutate in mutations {
            let mut changed = original.clone();
            mutate(&mut changed);
            assert_ne!(
                envelope(changed).content_sha256(),
                original_digest,
                "a persisted fact group was omitted from canonical V11"
            );
        }
    }
}
