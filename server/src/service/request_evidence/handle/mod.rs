use cyder_domain::request_evidence::{
    ArtifactKindV4, BillingContextSnapshot, build_initial_cost_fact,
    build_terminal_credit_settlement,
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use crate::service::artifact::ArtifactCaptureHandle;
use crate::service::runtime::credit::CreditRuntimeLease;
use cyder_domain::cost::{
    UsdCostCoverage, UsdFxSnapshot, UsdInitialCapture, UsdSourceCost, UsdValuation,
    rating::{
        OPENROUTER_REPORTED_COST_JSON_PATH, RatingContextSnapshot, RatingStatus,
        ReportedCostEvidence, ReportedCostProfile, ReportedCostState, ReportedCostValidationError,
        encode_cost_fact_detail,
    },
};
use cyder_domain::enums::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
    RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamOutcome,
};
use cyder_domain::usage::{
    UsageDetail, UsageDomainError, UsageEvidenceSource, UsageFact, UsageField, UsageFinality,
    UsageIssueReason, UsageMeter, UsageObservation, UsageProducerProfile, UsageValue,
};
use cyder_transform::{TransformFailure, TransformOutcomeSummary};

use super::{
    ApiKeySnapshot, BillingDecisionDetailV1, BillingDiagnosticReasonV1, DiagnosticCollectorV3,
    DiagnosticDetailV3, DiagnosticValidationError, ErrorFacts, EvidenceEnvelopeV13,
    EvidenceEnvelopeValidationError, EvidenceErrorCategory, EvidenceFinalizer, EvidenceGapReason,
    EvidenceWriter, FrozenRequestEvidence, LogicalModelSnapshot, ModelSnapshot,
    PatchConflictDetailV1, PatchEvaluatedDetailV1, PatchLayerDetailV1, PatchRuleAppliedDetailV1,
    PatchRuleOverriddenDetailV1, ProviderCredentialSnapshot, ProviderSnapshot, RequestRecord,
    RequestRecordId, RequestRecordInput, RequestRecordValidationError, RequestTiming,
    RequestTimingInput, SourceSnapshot, TargetSnapshot, TerminalOutcome, TransformSegmentV3,
    UpstreamSnapshot, UrlSnapshot, envelope_failure, project_transform_segment,
};
use crate::logging::{RequestCompletionError, RequestCompletionFacts};

#[derive(Debug, Clone)]
pub(crate) struct RequestEvidenceStart {
    pub(crate) request_id: String,
    pub(crate) observation: Arc<crate::logging::RequestObservationContext>,
    pub(crate) client_request_id: Option<String>,
    pub(crate) api_key: ApiKeySnapshot,
    pub(crate) client_ip: Option<String>,
    pub(crate) operation: RequestOperation,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) stream_mode: RequestStreamMode,
    pub(crate) downstream_method: String,
    pub(crate) downstream_request_url: Option<UrlSnapshot>,
    pub(crate) received_at: i64,
    pub(crate) received_instant: Instant,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RequestEvidenceTimingFacts {
    pub(crate) upstream_request_sent_at: Option<i64>,
    pub(crate) upstream_request_sent_after_ms: Option<i64>,
    pub(crate) upstream_response_headers_after_ms: Option<i64>,
    pub(crate) upstream_first_body_chunk_after_ms: Option<i64>,
    pub(crate) first_response_body_after_ms: Option<i64>,
    pub(crate) first_token_after_ms: Option<i64>,
    pub(crate) max_upstream_response_idle_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestEvidenceFinish {
    Submitted,
    WriterRejected,
    AlreadyTerminal,
    InvalidSnapshot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RequestEvidenceStreamingResponseCommit {
    Committed,
    Rejected,
}

#[derive(Debug, Clone)]
struct RequestEvidenceDraft {
    request_id: RequestRecordId,
    client_request_id: Option<String>,
    api_key: ApiKeySnapshot,
    client_ip: Option<String>,
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    stream_mode: RequestStreamMode,
    downstream_method: String,
    downstream_request_url: Option<UrlSnapshot>,
    received_at: i64,
    received_instant: Instant,
    requested_model_name: Option<String>,
    base_requested_model_name: Option<String>,
    resolved_patch_suffix: Option<String>,
    logical_model: Option<LogicalModelSnapshot>,
    target: Option<TargetSnapshot>,
    upstream: Option<UpstreamSnapshot>,
    upstream_outcome: UpstreamOutcome,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<u16>,
    actual_response_recorded: bool,
    timing: RequestEvidenceTimingFacts,
    usage_observation: Option<UsageObservation>,
    usage_finality: UsageFinality,
    reported_cost_profile: Option<ReportedCostProfile>,
    reported_cost_observation: Option<ReportedCostEvidence>,
    rating_context_frozen: bool,
    rating_context: Option<RatingContextSnapshot>,
    billing_context_frozen: bool,
    billing_context: Option<BillingContextSnapshot>,
    usd_dispatch_frozen: bool,
    usd_fx: Option<UsdFxSnapshot>,
    usd_fx_lookup_failed: bool,
    diagnostics: DiagnosticCollectorV3,
}

fn build_usd_initial_capture(
    initial_cost_fact: Option<&cyder_domain::cost::rating::CostFactDraft>,
    billing_context: Option<&BillingContextSnapshot>,
    usd_fx: Option<&UsdFxSnapshot>,
    usd_fx_lookup_failed: bool,
) -> Option<UsdInitialCapture> {
    let Some(fact) = initial_cost_fact else {
        return None;
    };
    let detail = encode_cost_fact_detail(fact).ok()?;
    let money = fact.calculated().or_else(|| fact.known_subtotal());
    let currency = money.map(|money| money.currency.clone()).or_else(|| {
        fact.context()
            .and_then(|context| context.version())
            .map(|version| version.currency().clone())
    });
    let source = UsdSourceCost::try_new(
        match fact.status() {
            RatingStatus::Rated => UsdCostCoverage::Complete,
            RatingStatus::PartiallyRated => UsdCostCoverage::Partial,
            RatingStatus::RatingFailed if money.is_some() => UsdCostCoverage::Partial,
            RatingStatus::Unrated | RatingStatus::RatingFailed | RatingStatus::NotBillable => {
                UsdCostCoverage::Unknown
            }
        },
        currency,
        money.map(|money| money.amount_picos),
        fact.context()
            .map(|context| context.pricing_at())
            .or_else(|| billing_context.map(|context| context.pricing_at))
            .unwrap_or(0),
        fact.input_fingerprint(),
        *detail.digest().as_bytes(),
    )
    .ok()?;
    let valuation = match (source.amount_picos(), usd_fx, usd_fx_lookup_failed) {
        (Some(_), Some(fx), _) => UsdValuation::from_source(&source, Some(fx.clone())),
        (Some(_), None, true) => UsdValuation::unavailable_due_to_fx_failure(&source),
        (None, _, _) => UsdValuation::from_source(&source, None),
        (_, None, _) => UsdValuation::from_source(&source, None),
    }
    .ok()?;
    UsdInitialCapture::try_new(source, valuation).ok()
}

struct RequestEvidenceInner {
    terminal: AtomicBool,
    observation: Arc<crate::logging::RequestObservationContext>,
    draft: Mutex<RequestEvidenceDraft>,
    artifact_captures: Mutex<ArtifactCaptureSlots>,
    credit_lease: Mutex<Option<CreditRuntimeLease>>,
    writer: Arc<EvidenceWriter>,
    finalizer: Arc<EvidenceFinalizer>,
}

#[derive(Default)]
struct ArtifactCaptureSlots {
    downstream_request: Option<ArtifactCaptureHandle>,
    upstream_request: Option<ArtifactCaptureHandle>,
    upstream_response: Option<ArtifactCaptureHandle>,
    downstream_response: Option<ArtifactCaptureHandle>,
}

impl ArtifactCaptureSlots {
    fn insert(&mut self, kind: ArtifactKindV4, handle: ArtifactCaptureHandle) -> bool {
        let slot = match kind {
            ArtifactKindV4::DownstreamRequest => &mut self.downstream_request,
            ArtifactKindV4::UpstreamRequest => &mut self.upstream_request,
            ArtifactKindV4::UpstreamResponse => &mut self.upstream_response,
            ArtifactKindV4::DownstreamResponse => &mut self.downstream_response,
        };
        if slot.is_some() {
            return false;
        }
        *slot = Some(handle);
        true
    }

    #[cfg(test)]
    fn take(&mut self, kind: ArtifactKindV4) -> Option<ArtifactCaptureHandle> {
        match kind {
            ArtifactKindV4::DownstreamRequest => self.downstream_request.take(),
            ArtifactKindV4::UpstreamRequest => self.upstream_request.take(),
            ArtifactKindV4::UpstreamResponse => self.upstream_response.take(),
            ArtifactKindV4::DownstreamResponse => self.downstream_response.take(),
        }
    }

    fn into_ordered(self) -> Vec<ArtifactCaptureHandle> {
        [
            self.downstream_request,
            self.upstream_request,
            self.upstream_response,
            self.downstream_response,
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn can_insert_streaming_response(&self) -> bool {
        self.upstream_response.is_none() && self.downstream_response.is_none()
    }

    fn insert_streaming_response(
        &mut self,
        upstream_response: ArtifactCaptureHandle,
        downstream_response: ArtifactCaptureHandle,
    ) {
        debug_assert!(self.can_insert_streaming_response());
        self.upstream_response = Some(upstream_response);
        self.downstream_response = Some(downstream_response);
    }
}

/// Authenticated request-scoped evidence with one terminal freeze/submit edge.
///
/// Clones share the same typed draft and atomic terminal latch. Ordinary async
/// owners only schedule bounded finalization, never waiting for Artifact or
/// database persistence. `Drop` performs no I/O; synchronous cleanup freezes
/// once and hands the owned evidence to the same supervised finalizer.
#[derive(Clone)]
pub(crate) struct RequestEvidenceHandle {
    inner: Arc<RequestEvidenceInner>,
}

impl std::fmt::Debug for RequestEvidenceHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "RequestEvidenceHandle({}, terminal={})",
            self.request_id(),
            self.is_terminal()
        )
    }
}

impl RequestEvidenceHandle {
    #[cfg(test)]
    pub(crate) fn try_new(
        writer: Arc<EvidenceWriter>,
        start: RequestEvidenceStart,
    ) -> Result<Self, RequestRecordValidationError> {
        let finalizer = Arc::new(EvidenceFinalizer::new(Arc::clone(&writer), 1_024));
        Self::try_new_with_finalizer(writer, finalizer, start)
    }

    pub(crate) fn try_new_supervised(
        writer: Arc<EvidenceWriter>,
        finalizer: Arc<EvidenceFinalizer>,
        start: RequestEvidenceStart,
    ) -> Result<Self, RequestRecordValidationError> {
        Self::try_new_with_finalizer(writer, finalizer, start)
    }

    fn try_new_with_finalizer(
        writer: Arc<EvidenceWriter>,
        finalizer: Arc<EvidenceFinalizer>,
        start: RequestEvidenceStart,
    ) -> Result<Self, RequestRecordValidationError> {
        debug_assert_eq!(start.request_id, start.observation.request_id());
        let request_id = RequestRecordId::parse(start.request_id)?;
        let diagnostics = DiagnosticCollectorV3::new(request_id.clone());
        Ok(Self {
            inner: Arc::new(RequestEvidenceInner {
                terminal: AtomicBool::new(false),
                observation: start.observation,
                draft: Mutex::new(RequestEvidenceDraft {
                    request_id,
                    client_request_id: start.client_request_id,
                    api_key: start.api_key,
                    client_ip: start.client_ip,
                    operation: start.operation,
                    downstream_protocol: start.downstream_protocol,
                    stream_mode: start.stream_mode,
                    downstream_method: start.downstream_method,
                    downstream_request_url: start.downstream_request_url,
                    received_at: start.received_at,
                    received_instant: start.received_instant,
                    requested_model_name: None,
                    base_requested_model_name: None,
                    resolved_patch_suffix: None,
                    logical_model: None,
                    target: None,
                    upstream: None,
                    upstream_outcome: UpstreamOutcome::NotDispatched,
                    actual_response_mode: ActualResponseMode::NotFormed,
                    downstream_http_status: None,
                    actual_response_recorded: false,
                    timing: RequestEvidenceTimingFacts::default(),
                    usage_observation: None,
                    usage_finality: UsageFinality::NonFinal,
                    reported_cost_profile: None,
                    reported_cost_observation: None,
                    rating_context_frozen: false,
                    rating_context: None,
                    billing_context_frozen: false,
                    billing_context: None,
                    usd_dispatch_frozen: false,
                    usd_fx: None,
                    usd_fx_lookup_failed: false,
                    diagnostics,
                }),
                artifact_captures: Mutex::new(ArtifactCaptureSlots::default()),
                credit_lease: Mutex::new(None),
                writer,
                finalizer,
            }),
        })
    }

    pub(crate) fn request_id(&self) -> String {
        self.lock_draft().request_id.as_str().to_string()
    }

    pub(crate) fn observation(&self) -> Arc<crate::logging::RequestObservationContext> {
        Arc::clone(&self.inner.observation)
    }

    pub(crate) fn is_terminal(&self) -> bool {
        self.inner.terminal.load(Ordering::Acquire)
    }

    pub(crate) fn request_record_id(&self) -> RequestRecordId {
        self.lock_draft().request_id.clone()
    }

    pub(crate) fn record_artifact_capture(
        &self,
        kind: ArtifactKindV4,
        handle: ArtifactCaptureHandle,
    ) -> bool {
        if self.is_terminal() {
            return false;
        }
        let mut captures = self
            .inner
            .artifact_captures
            .lock()
            .expect("request Artifact capture slots lock poisoned");
        if self.is_terminal() {
            return false;
        }
        captures.insert(kind, handle)
    }

    /// Atomically records actual STREAMING response facts and both response
    /// Artifact handles before the guarded stream worker is released.
    pub(crate) fn commit_streaming_response(
        &self,
        downstream_http_status: u16,
        upstream_response: ArtifactCaptureHandle,
        downstream_response: ArtifactCaptureHandle,
    ) -> RequestEvidenceStreamingResponseCommit {
        if cyder_domain::request_evidence::validate_actual_response(
            ActualResponseMode::Streaming,
            Some(downstream_http_status),
        )
        .is_err()
            || upstream_response.artifact_kind() != ArtifactKindV4::UpstreamResponse
            || downstream_response.artifact_kind() != ArtifactKindV4::DownstreamResponse
            || self.is_terminal()
        {
            return RequestEvidenceStreamingResponseCommit::Rejected;
        }

        // Lock ordering is draft -> captures. `freeze` uses the same ordering
        // without holding both locks at once; ordinary slot insertion never
        // acquires the draft lock.
        let mut draft = self.lock_draft();
        let mut captures = self
            .inner
            .artifact_captures
            .lock()
            .expect("request Artifact capture slots lock poisoned");
        if self.is_terminal()
            || draft.actual_response_recorded
            || !captures.can_insert_streaming_response()
        {
            return RequestEvidenceStreamingResponseCommit::Rejected;
        }

        draft.actual_response_mode = ActualResponseMode::Streaming;
        draft.downstream_http_status = Some(downstream_http_status);
        draft.actual_response_recorded = true;
        captures.insert_streaming_response(upstream_response, downstream_response);
        RequestEvidenceStreamingResponseCommit::Committed
    }

    #[cfg(test)]
    pub(crate) fn take_artifact_capture_for_test(
        &self,
        kind: ArtifactKindV4,
    ) -> Option<ArtifactCaptureHandle> {
        self.inner
            .artifact_captures
            .lock()
            .expect("request Artifact capture slots lock poisoned")
            .take(kind)
    }

    #[cfg(test)]
    pub(crate) fn has_artifact_capture_for_test(&self, kind: ArtifactKindV4) -> bool {
        let captures = self
            .inner
            .artifact_captures
            .lock()
            .expect("request Artifact capture slots lock poisoned");
        match kind {
            ArtifactKindV4::DownstreamRequest => captures.downstream_request.is_some(),
            ArtifactKindV4::UpstreamRequest => captures.upstream_request.is_some(),
            ArtifactKindV4::UpstreamResponse => captures.upstream_response.is_some(),
            ArtifactKindV4::DownstreamResponse => captures.downstream_response.is_some(),
        }
    }

    pub(crate) fn record_stream_mode(&self, stream_mode: RequestStreamMode) -> bool {
        self.mutate(|draft| {
            if draft.stream_mode == stream_mode {
                return true;
            }
            if draft.stream_mode != RequestStreamMode::Unknown {
                return false;
            }
            draft.stream_mode = stream_mode;
            true
        })
    }

    pub(crate) fn record_actual_response(
        &self,
        mode: ActualResponseMode,
        downstream_http_status: Option<u16>,
    ) -> bool {
        if cyder_domain::request_evidence::validate_actual_response(mode, downstream_http_status)
            .is_err()
        {
            return false;
        }
        self.mutate(|draft| {
            if draft.actual_response_recorded {
                return draft.actual_response_mode == mode
                    && draft.downstream_http_status == downstream_http_status;
            }
            draft.actual_response_mode = mode;
            draft.downstream_http_status = downstream_http_status;
            draft.actual_response_recorded = true;
            true
        })
    }

    pub(crate) fn record_requested_model(
        &self,
        requested_model_name: &str,
        base_requested_model_name: &str,
        resolved_patch_suffix: Option<&str>,
    ) -> bool {
        self.mutate(|draft| {
            if let Some(existing) = &draft.requested_model_name {
                if existing != requested_model_name {
                    return false;
                }
                draft.base_requested_model_name = Some(base_requested_model_name.to_string());
                draft.resolved_patch_suffix = resolved_patch_suffix.map(str::to_string);
                return true;
            }
            draft.requested_model_name = Some(requested_model_name.to_string());
            draft.base_requested_model_name = Some(base_requested_model_name.to_string());
            draft.resolved_patch_suffix = resolved_patch_suffix.map(str::to_string);
            true
        })
    }

    pub(crate) fn record_target(&self, target: TargetSnapshot) -> bool {
        self.mutate(|draft| {
            if draft.target.is_some() {
                return false;
            }
            draft.target = Some(target);
            true
        })
    }

    pub(crate) fn record_logical_model(&self, logical_model: LogicalModelSnapshot) -> bool {
        if logical_model.validate().is_err() {
            return false;
        }
        self.mutate(|draft| match &draft.logical_model {
            Some(existing) => existing == &logical_model,
            None => {
                draft.logical_model = Some(logical_model);
                true
            }
        })
    }

    pub(crate) fn record_target_identity(
        &self,
        provider: ProviderSnapshot,
        model: ModelSnapshot,
    ) -> bool {
        self.mutate(|draft| {
            if draft.target.is_some() {
                return false;
            }
            draft.target = Some(TargetSnapshot {
                provider,
                model,
                source: None,
            });
            true
        })
    }

    pub(crate) fn record_source(&self, source: SourceSnapshot) -> bool {
        self.mutate(|draft| {
            let Some(target) = draft.target.as_mut() else {
                return false;
            };
            if target.source.is_some() {
                return false;
            }
            target.source = Some(source);
            true
        })
    }

    pub(crate) fn record_provider_credential(
        &self,
        provider_credential: ProviderCredentialSnapshot,
    ) -> bool {
        self.mutate(|draft| {
            let Some(source) = draft
                .target
                .as_mut()
                .and_then(|target| target.source.as_mut())
            else {
                return false;
            };
            if source.provider_credential.is_some() {
                return false;
            }
            source.provider_credential = Some(provider_credential);
            true
        })
    }

    pub(crate) fn record_upstream_request(
        &self,
        method: Option<String>,
        request_url: Option<UrlSnapshot>,
    ) -> bool {
        self.mutate(|draft| {
            if draft.upstream.is_some() {
                return false;
            }
            draft.upstream = Some(UpstreamSnapshot {
                method,
                request_url,
                http_status: None,
            });
            true
        })
    }

    pub(crate) fn record_upstream_status(&self, http_status: u16) -> bool {
        self.mutate(|draft| {
            let Some(upstream) = draft.upstream.as_mut() else {
                return false;
            };
            if upstream.http_status.is_some() {
                return false;
            }
            upstream.http_status = Some(http_status);
            true
        })
    }

    pub(crate) fn record_timing(&self, timing: RequestEvidenceTimingFacts) -> bool {
        self.mutate(|draft| {
            if draft.timing != RequestEvidenceTimingFacts::default() {
                return false;
            }
            draft.timing = timing;
            true
        })
    }

    pub(crate) fn begin_usage_observation(
        &self,
        profile: UsageProducerProfile,
        input_image_count: i64,
    ) -> Result<bool, UsageDomainError> {
        if input_image_count < 0 {
            return Err(UsageDomainError::NegativeQuantity(input_image_count));
        }
        if self.is_terminal() {
            return Ok(false);
        }
        let mut draft = self.lock_draft();
        if self.is_terminal() || draft.usage_observation.is_some() {
            return Ok(false);
        }
        let expected_profile = draft
            .target
            .as_ref()
            .and_then(|target| target.source.as_ref())
            .and_then(|source| {
                UsageProducerProfile::for_request(source.upstream_protocol, draft.operation).ok()
            });
        if expected_profile != Some(profile) {
            return Ok(false);
        }
        let mut observation = UsageObservation::dispatched(profile);
        observation.observe_meter(
            UsageMeter::ImageInputCount,
            input_image_count,
            UsageEvidenceSource::DerivedExact,
        )?;
        draft.usage_observation = Some(observation);
        draft.usage_finality = UsageFinality::NonFinal;
        draft.upstream_outcome = UpstreamOutcome::Indeterminate;
        Ok(true)
    }

    pub(crate) fn begin_reported_cost_observation(&self, profile: ReportedCostProfile) -> bool {
        self.mutate(|draft| {
            if draft.reported_cost_profile.is_some() || draft.reported_cost_observation.is_some() {
                return false;
            }
            draft.reported_cost_profile = Some(profile);
            true
        })
    }

    pub(crate) fn freeze_rating_context(&self, context: Option<RatingContextSnapshot>) -> bool {
        self.mutate(|draft| {
            if draft.rating_context_frozen {
                return false;
            }
            draft.rating_context_frozen = true;
            draft.rating_context = context;
            true
        })
    }

    pub(crate) fn freeze_billing_context(&self, context: BillingContextSnapshot) -> bool {
        self.mutate(|draft| {
            if draft.billing_context_frozen {
                return false;
            }
            draft.billing_context_frozen = true;
            draft.billing_context = Some(context);
            true
        })
    }

    pub(crate) fn freeze_usd_dispatch_context(
        &self,
        usd_fx: Option<UsdFxSnapshot>,
        lookup_failed: bool,
    ) -> bool {
        self.mutate(|draft| {
            if draft.usd_dispatch_frozen {
                return false;
            }
            draft.usd_dispatch_frozen = true;
            draft.usd_fx = usd_fx;
            draft.usd_fx_lookup_failed = lookup_failed;
            true
        })
    }

    pub(crate) fn attach_credit_lease(&self, lease: CreditRuntimeLease) -> bool {
        if self.is_terminal() {
            return false;
        }
        let mut slot = self
            .inner
            .credit_lease
            .lock()
            .expect("request credit lease lock poisoned");
        if self.is_terminal() || slot.is_some() {
            return false;
        }
        *slot = Some(lease);
        true
    }

    #[cfg(test)]
    pub(crate) fn rating_context_snapshot(&self) -> (bool, Option<RatingContextSnapshot>) {
        let draft = self.lock_draft();
        (draft.rating_context_frozen, draft.rating_context.clone())
    }

    pub(crate) fn apply_reported_cost_observation(&self, evidence: &ReportedCostEvidence) -> bool {
        self.mutate(|draft| {
            if draft.reported_cost_profile != Some(evidence.profile())
                || draft.reported_cost_observation.is_some()
            {
                return false;
            }
            draft.reported_cost_observation = Some(evidence.clone());
            true
        })
    }

    #[cfg(test)]
    pub(crate) fn reported_cost_observation_snapshot(
        &self,
    ) -> (Option<ReportedCostProfile>, Option<ReportedCostEvidence>) {
        let draft = self.lock_draft();
        (
            draft.reported_cost_profile,
            draft.reported_cost_observation.clone(),
        )
    }

    pub(crate) fn observe_usage_meter(
        &self,
        meter: UsageMeter,
        quantity: i64,
        source: UsageEvidenceSource,
    ) -> Result<bool, UsageDomainError> {
        self.mutate_usage_observation(|observation| {
            observation.observe_meter(meter, quantity, source)
        })
    }

    #[cfg(test)]
    pub(crate) fn observe_usage_detail(
        &self,
        detail: UsageDetail,
        quantity: i64,
        source: UsageEvidenceSource,
    ) -> Result<bool, UsageDomainError> {
        self.mutate_usage_observation(|observation| {
            observation.observe_detail(detail, quantity, source)
        })
    }

    pub(crate) fn apply_usage_observation(
        &self,
        observed: &UsageObservation,
    ) -> Result<bool, UsageDomainError> {
        let replace_snapshot = matches!(
            observed.profile(),
            UsageProducerProfile::ResponsesGeneration
                | UsageProducerProfile::AnthropicGeneration
                | UsageProducerProfile::GeminiGeneration
        );
        self.mutate_usage_observation(|current| {
            if current.profile() != observed.profile() {
                return Err(UsageDomainError::ProducerProfileMismatch {
                    expected: current.profile(),
                    observed: observed.profile(),
                });
            }
            for meter in UsageMeter::ALL {
                if let UsageValue::Known { quantity, source } = observed.meters().get(meter) {
                    if replace_snapshot {
                        replace_snapshot_field(
                            current,
                            UsageField::Meter(meter),
                            quantity.get(),
                            source,
                        )?;
                    } else {
                        merge_observed_field(
                            current,
                            UsageField::Meter(meter),
                            quantity.get(),
                            source,
                        )?;
                    }
                }
            }
            for detail in UsageDetail::ALL {
                if let UsageValue::Known { quantity, source } = observed.details().get(detail) {
                    if replace_snapshot {
                        replace_snapshot_field(
                            current,
                            UsageField::Detail(detail),
                            quantity.get(),
                            source,
                        )?;
                    } else {
                        merge_observed_field(
                            current,
                            UsageField::Detail(detail),
                            quantity.get(),
                            source,
                        )?;
                    }
                }
            }
            for issue in observed.issues() {
                for field in issue.affected_fields.fields() {
                    current.degrade(field, issue.reason)?;
                }
            }
            Ok(())
        })
    }

    fn mutate_usage_observation(
        &self,
        mutate: impl FnOnce(&mut UsageObservation) -> Result<(), UsageDomainError>,
    ) -> Result<bool, UsageDomainError> {
        if self.is_terminal() {
            return Ok(false);
        }
        let mut draft = self.lock_draft();
        if self.is_terminal() {
            return Ok(false);
        }
        let Some(observation) = draft.usage_observation.as_mut() else {
            return Ok(false);
        };
        mutate(observation)?;
        Ok(true)
    }

    pub(crate) fn record_upstream_outcome(&self, outcome: UpstreamOutcome) -> bool {
        self.record_upstream_outcome_with_usage_finality(outcome, true)
    }

    pub(crate) fn record_upstream_outcome_preserving_usage_finality(
        &self,
        outcome: UpstreamOutcome,
    ) -> bool {
        self.record_upstream_outcome_with_usage_finality(outcome, false)
    }

    pub(crate) fn mark_usage_final(&self) -> bool {
        self.mutate(|draft| {
            if draft.usage_observation.is_none() || draft.usage_finality == UsageFinality::Final {
                return false;
            }
            draft.usage_finality = UsageFinality::Final;
            true
        })
    }

    fn record_upstream_outcome_with_usage_finality(
        &self,
        outcome: UpstreamOutcome,
        usage_is_final: bool,
    ) -> bool {
        if outcome == UpstreamOutcome::NotDispatched {
            return false;
        }
        self.mutate(|draft| {
            if !matches!(
                draft.upstream_outcome,
                UpstreamOutcome::NotDispatched | UpstreamOutcome::Indeterminate
            ) {
                return false;
            }
            draft.upstream_outcome = outcome;
            if usage_is_final
                && matches!(
                    outcome,
                    UpstreamOutcome::Succeeded | UpstreamOutcome::Failed
                )
                && draft.usage_observation.is_some()
            {
                draft.usage_finality = UsageFinality::Final;
            }
            true
        })
    }

    pub(crate) fn record_diagnostic(
        &self,
        stage: ExecutionStage,
        detail: DiagnosticDetailV3,
    ) -> Result<bool, DiagnosticValidationError> {
        if self.is_terminal() {
            return Ok(false);
        }
        let mut draft = self.lock_draft();
        if self.is_terminal() {
            return Ok(false);
        }
        let occurred_after_ms = draft
            .received_instant
            .elapsed()
            .as_millis()
            .min(i64::MAX as u128) as i64;
        draft
            .diagnostics
            .try_record(stage, occurred_after_ms, detail)
    }

    pub(crate) fn record_patch_diagnostics<L, C, A, O>(
        &self,
        evaluation: PatchEvaluatedDetailV1,
        layers: L,
        conflicts: C,
        applied: A,
        overridden: O,
    ) -> Result<bool, DiagnosticValidationError>
    where
        L: IntoIterator<Item = PatchLayerDetailV1>,
        C: IntoIterator<Item = PatchConflictDetailV1>,
        A: IntoIterator<Item = PatchRuleAppliedDetailV1>,
        O: IntoIterator<Item = PatchRuleOverriddenDetailV1>,
    {
        if self.is_terminal() {
            return Ok(false);
        }
        let mut draft = self.lock_draft();
        if self.is_terminal() {
            return Ok(false);
        }
        let occurred_after_ms = draft
            .received_instant
            .elapsed()
            .as_millis()
            .min(i64::MAX as u128) as i64;
        draft.diagnostics.try_record(
            ExecutionStage::Patch,
            occurred_after_ms,
            DiagnosticDetailV3::PatchEvaluated(evaluation),
        )?;
        for layer in layers {
            draft.diagnostics.try_record(
                ExecutionStage::Patch,
                occurred_after_ms,
                DiagnosticDetailV3::PatchLayer(layer),
            )?;
        }
        draft.diagnostics.record_patch_details(
            ExecutionStage::Patch,
            occurred_after_ms,
            conflicts,
            applied,
            overridden,
        )?;
        Ok(true)
    }

    pub(crate) fn record_transform_diagnostics(
        &self,
        segment: TransformSegmentV3,
        protocols_share_wire_format: bool,
        summary: &TransformOutcomeSummary,
        failure: Option<&TransformFailure>,
    ) -> Result<bool, DiagnosticValidationError> {
        if self.is_terminal() {
            return Ok(false);
        }
        let details =
            project_transform_segment(segment, protocols_share_wire_format, summary, failure)?;
        if details.is_empty() {
            return Ok(true);
        }
        let mut draft = self.lock_draft();
        if self.is_terminal() {
            return Ok(false);
        }
        let occurred_after_ms = draft
            .received_instant
            .elapsed()
            .as_millis()
            .min(i64::MAX as u128) as i64;
        draft.diagnostics.record_transform_segment(
            ExecutionStage::Transform,
            occurred_after_ms,
            segment,
            details,
        )
    }

    #[cfg(test)]
    pub(crate) fn finish_success(&self, visibility: ResponseVisibility) -> RequestEvidenceFinish {
        self.finish_detached(TerminalOutcome::success(visibility))
    }

    pub(crate) async fn finish_success_async(
        &self,
        visibility: ResponseVisibility,
    ) -> RequestEvidenceFinish {
        self.finish_async(TerminalOutcome::success(visibility), || {})
            .await
    }

    pub(crate) async fn finish_success_async_with_terminal_hook(
        &self,
        visibility: ResponseVisibility,
        on_terminal: impl FnOnce(),
    ) -> RequestEvidenceFinish {
        self.finish_async(TerminalOutcome::success(visibility), on_terminal)
            .await
    }

    pub(crate) fn finish_error(
        &self,
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> RequestEvidenceFinish {
        match TerminalOutcome::error(stage, visibility, error) {
            Ok(outcome) => self.finish_detached(outcome),
            Err(error) => self.invalid_terminal_outcome(error),
        }
    }

    pub(crate) async fn finish_error_async(
        &self,
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> RequestEvidenceFinish {
        self.finish_error_async_with_terminal_hook(stage, visibility, error, || {})
            .await
    }

    pub(crate) async fn finish_error_async_with_terminal_hook(
        &self,
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
        on_terminal: impl FnOnce(),
    ) -> RequestEvidenceFinish {
        match TerminalOutcome::error(stage, visibility, error) {
            Ok(outcome) => self.finish_async(outcome, on_terminal).await,
            Err(error) => {
                let finish = self.invalid_terminal_outcome(error);
                if finish != RequestEvidenceFinish::AlreadyTerminal {
                    on_terminal();
                }
                finish
            }
        }
    }

    pub(crate) fn finish_cancelled(
        &self,
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> RequestEvidenceFinish {
        match TerminalOutcome::cancelled(stage, visibility, error) {
            Ok(outcome) => self.finish_detached(outcome),
            Err(error) => self.invalid_terminal_outcome(error),
        }
    }

    pub(crate) async fn finish_cancelled_async(
        &self,
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> RequestEvidenceFinish {
        self.finish_cancelled_async_with_terminal_hook(stage, visibility, error, || {})
            .await
    }

    pub(crate) async fn finish_cancelled_async_with_terminal_hook(
        &self,
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
        on_terminal: impl FnOnce(),
    ) -> RequestEvidenceFinish {
        match TerminalOutcome::cancelled(stage, visibility, error) {
            Ok(outcome) => self.finish_async(outcome, on_terminal).await,
            Err(error) => {
                let finish = self.invalid_terminal_outcome(error);
                if finish != RequestEvidenceFinish::AlreadyTerminal {
                    on_terminal();
                }
                finish
            }
        }
    }

    pub(crate) fn finish_invalid_snapshot(
        &self,
        field: &'static str,
        reason: &'static str,
    ) -> RequestEvidenceFinish {
        self.invalid_terminal_outcome(RequestRecordValidationError { field, reason })
    }

    async fn finish_async(
        &self,
        outcome: TerminalOutcome,
        on_terminal: impl FnOnce(),
    ) -> RequestEvidenceFinish {
        let frozen = match self.freeze(outcome) {
            Ok(frozen) => frozen,
            Err(finish) => {
                if finish != RequestEvidenceFinish::AlreadyTerminal {
                    on_terminal();
                }
                return finish;
            }
        };
        on_terminal();
        self.inner.finalizer.submit(frozen)
    }

    fn finish_detached(&self, outcome: TerminalOutcome) -> RequestEvidenceFinish {
        let frozen = match self.freeze(outcome) {
            Ok(frozen) => frozen,
            Err(finish) => return finish,
        };
        self.inner.finalizer.submit(frozen)
    }

    fn freeze(
        &self,
        outcome: TerminalOutcome,
    ) -> Result<FrozenRequestEvidence, RequestEvidenceFinish> {
        if self
            .inner
            .terminal
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            crate::debug_event!(
                "persistence.request_record_already_terminal",
                request_id = self.request_id(),
            );
            return Err(RequestEvidenceFinish::AlreadyTerminal);
        }

        let credit_lease = self
            .inner
            .credit_lease
            .lock()
            .expect("request credit lease lock poisoned")
            .take();

        let terminal_stage = outcome.stage;
        let draft = self.lock_draft().clone();
        let mut diagnostics = draft.diagnostics.clone();
        let request_id = draft.request_id.clone();
        let total_duration_ms = draft
            .received_instant
            .elapsed()
            .as_millis()
            .min(i64::MAX as u128) as i64;
        self.inner
            .observation
            .complete(&completion_facts_from_evidence(
                &draft,
                &outcome,
                total_duration_ms,
            ));
        let timing = match RequestTiming::try_new(RequestTimingInput {
            received_at: draft.received_at,
            total_duration_ms,
            upstream_request_sent_at: draft.timing.upstream_request_sent_at,
            upstream_request_sent_after_ms: draft.timing.upstream_request_sent_after_ms,
            upstream_response_headers_after_ms: draft.timing.upstream_response_headers_after_ms,
            upstream_first_body_chunk_after_ms: draft.timing.upstream_first_body_chunk_after_ms,
            first_response_body_after_ms: draft.timing.first_response_body_after_ms,
            first_token_after_ms: draft.timing.first_token_after_ms,
            max_upstream_response_idle_ms: draft.timing.max_upstream_response_idle_ms,
        }) {
            Ok(timing) => timing,
            Err(error) => return Err(self.invalid_snapshot(&request_id, error)),
        };
        let completed_at = timing.completed_at;
        let input = RequestRecordInput {
            request_id: draft.request_id,
            client_request_id: draft.client_request_id,
            api_key: draft.api_key,
            client_ip: draft.client_ip,
            operation: draft.operation,
            downstream_protocol: draft.downstream_protocol,
            stream_mode: draft.stream_mode,
            downstream_method: draft.downstream_method,
            downstream_request_url: draft.downstream_request_url,
            requested_model_name: draft.requested_model_name,
            base_requested_model_name: draft.base_requested_model_name,
            resolved_patch_suffix: draft.resolved_patch_suffix,
            logical_model: draft.logical_model,
            target: draft.target,
            upstream: draft.upstream,
            upstream_outcome: if timing.upstream_request_sent_after_ms.is_some()
                && draft.upstream_outcome == UpstreamOutcome::NotDispatched
            {
                UpstreamOutcome::Indeterminate
            } else {
                draft.upstream_outcome
            },
            actual_response_mode: draft.actual_response_mode,
            downstream_http_status: draft.downstream_http_status,
            outcome,
            timing,
        };

        let record = RequestRecord::try_new(input)
            .map_err(|error| self.invalid_snapshot(&request_id, error))?;
        let usage_fact = match draft.usage_observation {
            Some(mut observation) => {
                for field in UsageField::ALL {
                    let value = match field {
                        UsageField::Meter(meter) => observation.meters().get(meter),
                        UsageField::Detail(detail) => observation.details().get(detail),
                    };
                    let already_diagnosed = observation
                        .issues()
                        .iter()
                        .any(|issue| issue.affected_fields.contains(field));
                    if value == UsageValue::Unavailable && !already_diagnosed {
                        observation
                            .degrade(field, UsageIssueReason::TerminalUsageNotObserved)
                            .map_err(|error| self.invalid_usage(&request_id, error))?;
                    }
                }
                let frozen = UsageFact::freeze(observation, draft.usage_finality)
                    .map_err(|error| self.invalid_usage(&request_id, error))?;
                for issue in frozen.issues {
                    diagnostics
                        .try_record(
                            terminal_stage,
                            total_duration_ms,
                            DiagnosticDetailV3::UsageObservationDegraded(
                                super::UsageObservationDegradedDetailV1 {
                                    reason: issue.reason,
                                    affected_fields: issue.affected_fields,
                                },
                            ),
                        )
                        .map_err(|error| self.invalid_diagnostic(&request_id, error))?;
                }
                Some(frozen.fact)
            }
            None => None,
        };
        let reported_cost_evidence =
            match (draft.reported_cost_profile, draft.reported_cost_observation) {
                (_, Some(evidence)) if evidence.profile() != ReportedCostProfile::None => {
                    Some(evidence)
                }
                (_, Some(_)) | (Some(ReportedCostProfile::None), None) | (None, None) => None,
                (Some(profile), None) => {
                    let path = (profile == ReportedCostProfile::OpenrouterUsageCostUsd)
                        .then(|| OPENROUTER_REPORTED_COST_JSON_PATH.to_string());
                    Some(
                        ReportedCostEvidence::try_new(
                            profile,
                            ReportedCostState::Absent,
                            None,
                            None,
                            path,
                            None,
                            None,
                            completed_at,
                        )
                        .map_err(|error| self.invalid_reported_cost(&request_id, error))?,
                    )
                }
            };
        let initial_cost_fact = build_initial_cost_fact(
            &record,
            usage_fact.as_ref(),
            draft.billing_context.as_ref(),
            draft.rating_context.as_ref(),
        )
        .map_err(|error| self.invalid_envelope(&request_id, error))?;
        let usd_initial_capture = build_usd_initial_capture(
            initial_cost_fact.as_ref(),
            draft.billing_context.as_ref(),
            draft.usd_fx.as_ref(),
            draft.usd_fx_lookup_failed,
        );
        let terminal_credit = build_terminal_credit_settlement(
            draft.billing_context.as_ref(),
            initial_cost_fact.as_ref(),
        )
        .map_err(|error| self.invalid_envelope(&request_id, error))?;
        if terminal_credit
            .as_ref()
            .is_some_and(|draft| draft.is_unknown())
        {
            diagnostics
                .try_record(
                    terminal_stage,
                    total_duration_ms,
                    DiagnosticDetailV3::BillingDecision(BillingDecisionDetailV1 {
                        reason: BillingDiagnosticReasonV1::SettlementUnknown,
                    }),
                )
                .map_err(|error| self.invalid_diagnostic(&request_id, error))?;
        }
        let diagnostic_events = diagnostics.into_events();
        EvidenceEnvelopeV13::validate_request_parts(
            &request_id,
            &record,
            usage_fact.as_ref(),
            &diagnostic_events,
        )
        .map_err(|error| self.invalid_envelope(&request_id, error))?;
        let artifact_captures = std::mem::take(
            &mut *self
                .inner
                .artifact_captures
                .lock()
                .expect("request Artifact capture slots lock poisoned"),
        )
        .into_ordered();
        Ok(FrozenRequestEvidence {
            request_id,
            request_record: record,
            usage_fact,
            billing_context: draft.billing_context,
            rating_context: draft.rating_context,
            initial_cost_fact,
            usd_initial_capture,
            reported_cost_evidence,
            diagnostic_events,
            artifact_captures,
            credit_lease,
        })
    }

    fn invalid_terminal_outcome(
        &self,
        error: RequestRecordValidationError,
    ) -> RequestEvidenceFinish {
        if self
            .inner
            .terminal
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return RequestEvidenceFinish::AlreadyTerminal;
        }
        let request_id = self.lock_draft().request_id.clone();
        self.complete_invalid_terminal_snapshot();
        drop(
            self.inner
                .credit_lease
                .lock()
                .expect("request credit lease lock poisoned")
                .take(),
        );
        self.invalid_snapshot(&request_id, error)
    }

    fn complete_invalid_terminal_snapshot(&self) {
        let draft = self.lock_draft().clone();
        let duration_ms = draft
            .received_instant
            .elapsed()
            .as_millis()
            .min(i64::MAX as u128) as i64;
        self.inner.observation.complete(&RequestCompletionFacts {
            request_status: RequestRecordStatus::Error,
            stage: ExecutionStage::DownstreamSend,
            duration_ms,
            downstream_protocol: draft.downstream_protocol,
            operation: Some(draft.operation),
            requested_response_mode: Some(draft.stream_mode),
            actual_response_mode: Some(draft.actual_response_mode),
            downstream_http_status: draft.downstream_http_status,
            response_visibility: None,
            upstream_protocol: evidence_upstream_protocol(&draft),
            error_code: Some(RequestCompletionError::Proxy(ProxyErrorCode::ServerError)),
        });
    }

    fn invalid_snapshot(
        &self,
        request_id: &RequestRecordId,
        error: RequestRecordValidationError,
    ) -> RequestEvidenceFinish {
        crate::error_event!(
            "persistence.request_record_freeze_failed",
            request_id = request_id.as_str(),
            field = error.field,
            reason = error.reason,
        );
        let sequence = self.inner.writer.allocate_submission_sequence();
        self.inner.writer.complete_freeze_gap(
            sequence,
            request_id,
            EvidenceGapReason::FreezeInvalid,
            EvidenceErrorCategory::Validation,
        );
        RequestEvidenceFinish::InvalidSnapshot
    }

    fn invalid_envelope(
        &self,
        request_id: &RequestRecordId,
        error: EvidenceEnvelopeValidationError,
    ) -> RequestEvidenceFinish {
        let (reason, category) = envelope_failure(&error);
        crate::error_event!(
            "persistence.request_record_freeze_failed",
            request_id = request_id.as_str(),
            field = "envelope",
            reason = reason.as_str(),
        );
        let sequence = self.inner.writer.allocate_submission_sequence();
        self.inner
            .writer
            .complete_freeze_gap(sequence, request_id, reason, category);
        RequestEvidenceFinish::InvalidSnapshot
    }

    fn invalid_usage(
        &self,
        request_id: &RequestRecordId,
        error: UsageDomainError,
    ) -> RequestEvidenceFinish {
        self.invalid_domain_snapshot(request_id, "usage_fact", &error.to_string())
    }

    fn invalid_reported_cost(
        &self,
        request_id: &RequestRecordId,
        error: ReportedCostValidationError,
    ) -> RequestEvidenceFinish {
        self.invalid_domain_snapshot(request_id, "reported_cost_evidence", &error.to_string())
    }

    fn invalid_diagnostic(
        &self,
        request_id: &RequestRecordId,
        error: DiagnosticValidationError,
    ) -> RequestEvidenceFinish {
        self.invalid_domain_snapshot(request_id, "diagnostic", &error.to_string())
    }

    fn invalid_domain_snapshot(
        &self,
        request_id: &RequestRecordId,
        field: &'static str,
        reason: &str,
    ) -> RequestEvidenceFinish {
        crate::error_event!(
            "persistence.request_record_freeze_failed",
            request_id = request_id.as_str(),
            field = field,
            reason = reason,
        );
        let sequence = self.inner.writer.allocate_submission_sequence();
        self.inner.writer.complete_freeze_gap(
            sequence,
            request_id,
            EvidenceGapReason::FreezeInvalid,
            EvidenceErrorCategory::Validation,
        );
        RequestEvidenceFinish::InvalidSnapshot
    }

    fn mutate(&self, update: impl FnOnce(&mut RequestEvidenceDraft) -> bool) -> bool {
        if self.is_terminal() {
            return false;
        }
        let mut draft = self.lock_draft();
        if self.is_terminal() {
            return false;
        }
        update(&mut draft)
    }

    fn lock_draft(&self) -> std::sync::MutexGuard<'_, RequestEvidenceDraft> {
        self.inner
            .draft
            .lock()
            .expect("request evidence draft lock poisoned")
    }
}

fn completion_facts_from_evidence(
    draft: &RequestEvidenceDraft,
    outcome: &TerminalOutcome,
    duration_ms: i64,
) -> RequestCompletionFacts {
    RequestCompletionFacts {
        request_status: outcome.status,
        stage: outcome.stage,
        duration_ms,
        downstream_protocol: draft.downstream_protocol,
        operation: Some(draft.operation),
        requested_response_mode: Some(draft.stream_mode),
        actual_response_mode: Some(draft.actual_response_mode),
        downstream_http_status: draft.downstream_http_status,
        response_visibility: Some(outcome.visibility),
        upstream_protocol: evidence_upstream_protocol(draft),
        error_code: outcome
            .error
            .as_ref()
            .map(|error| RequestCompletionError::Proxy(error.code)),
    }
}

fn evidence_upstream_protocol(
    draft: &RequestEvidenceDraft,
) -> Option<cyder_domain::enums::UpstreamProtocol> {
    draft
        .target
        .as_ref()
        .and_then(|target| target.source.as_ref())
        .map(|source| source.upstream_protocol)
}

fn merge_observed_field(
    current: &mut UsageObservation,
    field: UsageField,
    quantity: i64,
    source: UsageEvidenceSource,
) -> Result<(), UsageDomainError> {
    let observed = match field {
        UsageField::Meter(meter) => current.observe_meter(meter, quantity, source),
        UsageField::Detail(detail) => current.observe_detail(detail, quantity, source),
    };
    match observed {
        Ok(()) => Ok(()),
        Err(UsageDomainError::ObservationConflict {
            existing, observed, ..
        }) => {
            let reason = match (existing.quantity(), observed.quantity()) {
                (Some(existing), Some(observed)) if observed < existing => {
                    UsageIssueReason::SnapshotRegression
                }
                _ => UsageIssueReason::ComponentConflict,
            };
            current.degrade(field, reason)
        }
        Err(error) => Err(error),
    }
}

fn replace_snapshot_field(
    current: &mut UsageObservation,
    field: UsageField,
    quantity: i64,
    source: UsageEvidenceSource,
) -> Result<(), UsageDomainError> {
    if current.issues().iter().any(|issue| {
        issue.reason == UsageIssueReason::SnapshotRegression
            && issue.affected_fields.contains(field)
    }) {
        return Ok(());
    }
    let observed = match field {
        UsageField::Meter(meter) => current.replace_meter(meter, quantity, source),
        UsageField::Detail(detail) => current.replace_detail(detail, quantity, source),
    };
    match observed {
        Ok(()) => Ok(()),
        Err(UsageDomainError::ObservationConflict { .. }) => {
            current.degrade(field, UsageIssueReason::SnapshotRegression)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
