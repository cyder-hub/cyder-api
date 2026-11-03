use cyder_domain::request_evidence::{ArtifactKindV4, v22::CapturedUrlV22};
use cyder_domain::user::UserIdentity;
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use tokio::sync::oneshot;

use crate::service::artifact::ArtifactCaptureHandle;
use crate::service::runtime::credit::CreditRuntimeLease;
use cyder_domain::enums::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
    RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamOutcome,
};
use cyder_transform::wire_usage::{
    WireDetail, WireEvidenceSource, WireField, WireFinality, WireIssueReason, WireMeter,
    WireUsageError, WireUsageObservation, WireUsageProfile, WireValue,
};
use cyder_transform::{
    TransformCollectorV23, TransformFailure, TransformOutcomeSummary, TransformRunFactV23,
    TransformSideV23,
};

use super::{
    ApiKeySnapshot, DiagnosticCollectorV5, DiagnosticDetailV5, DiagnosticValidationError,
    ErrorFacts, EvidenceErrorCategory, EvidenceFinalizer, EvidenceGapReason, EvidenceWriter,
    FrozenRequestEvidence, LogicalModelSnapshot, ModelSnapshot, PatchConflictDetailV2,
    PatchEvaluatedDetailV2, PatchLayerDetailV2, PatchRuleAppliedDetailV2,
    PatchRuleOverriddenDetailV2, ProviderSnapshot, RequestCompletionNotifier,
    RequestCompletionPersistence, RequestCompletionReceipt, RequestCompletionReceiver,
    RequestCompletionSubscriptionError, RequestRecordId, RequestRecordInput,
    RequestRecordValidationError, RequestTiming, RequestTimingInput, SelectedChannelApiSnapshot,
    TargetSnapshot, TerminalOutcome, TransformSegmentV3, UpstreamSnapshot,
};
use crate::logging::{RequestCompletionError, RequestCompletionFacts};

#[derive(Debug, Clone)]
pub(crate) enum RequestApiKeyIdentity {
    Current {
        id: i64,
        credential_id: i64,
        name: String,
        key_mask: String,
    },
    #[cfg(test)]
    Historical {
        snapshot: ApiKeySnapshot,
        version_id: i64,
    },
}

impl RequestApiKeyIdentity {
    fn into_snapshot(self) -> ApiKeySnapshot {
        match self {
            Self::Current {
                id,
                credential_id,
                name,
                key_mask,
            } => ApiKeySnapshot {
                id,
                credential_id,
                name,
                key_mask,
            },
            #[cfg(test)]
            Self::Historical { snapshot, .. } => snapshot,
        }
    }
    #[cfg(test)]
    fn source_version_id(&self) -> Option<i64> {
        match self {
            Self::Historical { version_id, .. } => Some(*version_id),
            Self::Current { .. } => None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RequestEvidenceStart {
    pub(crate) request_id: String,
    pub(crate) observation: Arc<crate::logging::RequestObservationContext>,
    pub(crate) client_request_id: Option<String>,
    pub(crate) api_key: RequestApiKeyIdentity,
    pub(crate) user_identity: Option<UserIdentity>,
    pub(crate) client_ip: Option<String>,
    pub(crate) operation: RequestOperation,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) stream_mode: RequestStreamMode,
    pub(crate) downstream_method: String,
    pub(crate) downstream_request_url: Option<CapturedUrlV22>,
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
    api_key: RequestApiKeyIdentity,
    user_identity: Option<UserIdentity>,
    client_ip: Option<String>,
    operation: RequestOperation,
    downstream_protocol: DownstreamProtocol,
    stream_mode: RequestStreamMode,
    downstream_method: String,
    downstream_request_url: Option<CapturedUrlV22>,
    received_at: i64,
    received_instant: Instant,
    requested_model_name: Option<String>,
    base_requested_model_name: Option<String>,
    resolved_patch_suffix: Option<String>,
    logical_model: Option<LogicalModelSnapshot>,
    target: Option<TargetSnapshot>,
    upstream: Option<UpstreamSnapshot>,
    upstream_request_url: Option<CapturedUrlV22>,
    patch: Option<cyder_domain::request_evidence::v22::PatchV22>,
    upstream_outcome: UpstreamOutcome,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<u16>,
    actual_response_recorded: bool,
    timing: RequestEvidenceTimingFacts,
    usage_observation: Option<WireUsageObservation>,
    native_usage_components: BTreeMap<u16, cyder_domain::usage::v2::UsageComponentObservation>,
    usage_finality: WireFinality,
    dispatch_pricing: Option<super::dispatch_pricing::FrozenEvidencePricing>,
    #[cfg(test)]
    billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
    is_diagnostic: bool,
    #[cfg(test)]
    source_diagnostic_context: Option<cyder_domain::model_diagnostics::DiagnosticRequestContext>,
    diagnostics: DiagnosticCollectorV5,
    request_transform: TransformCollectorV23,
    response_transform: TransformCollectorV23,
}

fn unentered_transform(side: TransformSideV23) -> TransformCollectorV23 {
    let mut collector = TransformCollectorV23::new(side);
    collector.record_run_fact(TransformRunFactV23::NotExecuted);
    collector
}

struct RequestEvidenceInner {
    terminal: AtomicBool,
    observation: Arc<crate::logging::RequestObservationContext>,
    draft: Mutex<RequestEvidenceDraft>,
    artifact_captures: Mutex<ArtifactCaptureSlots>,
    credit_lease: Mutex<Option<CreditRuntimeLease>>,
    writer: Arc<EvidenceWriter>,
    finalizer: Arc<EvidenceFinalizer>,
    completion: Mutex<RequestCompletionSlot>,
    sensitive_evaluation: Option<Arc<super::SensitiveEvaluation>>,
}

#[derive(Default)]
struct RequestCompletionSlot {
    subscribed: bool,
    sender: Option<oneshot::Sender<RequestCompletionReceipt>>,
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
        let diagnostics = DiagnosticCollectorV5::new(request_id.clone());
        let sensitive_evaluation = start.user_identity.as_ref().map(|identity| {
            Arc::new(super::SensitiveEvaluation::new(
                request_id.clone(),
                identity.user_id(),
                start.operation,
            ))
        });
        Ok(Self {
            inner: Arc::new(RequestEvidenceInner {
                terminal: AtomicBool::new(false),
                observation: start.observation,
                draft: Mutex::new(RequestEvidenceDraft {
                    request_id,
                    client_request_id: start.client_request_id,
                    api_key: start.api_key,
                    user_identity: start.user_identity,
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
                    upstream_request_url: None,
                    patch: None,
                    upstream_outcome: UpstreamOutcome::NotDispatched,
                    actual_response_mode: ActualResponseMode::NotFormed,
                    downstream_http_status: None,
                    actual_response_recorded: false,
                    timing: RequestEvidenceTimingFacts::default(),
                    usage_observation: None,
                    native_usage_components: BTreeMap::new(),
                    usage_finality: WireFinality::NonFinal,
                    dispatch_pricing: None,
                    #[cfg(test)]
                    billing_profiles: Vec::new(),
                    is_diagnostic: false,
                    #[cfg(test)]
                    source_diagnostic_context: None,
                    diagnostics,
                    request_transform: unentered_transform(TransformSideV23::Request),
                    response_transform: unentered_transform(TransformSideV23::Response),
                }),
                artifact_captures: Mutex::new(ArtifactCaptureSlots::default()),
                credit_lease: Mutex::new(None),
                writer,
                finalizer,
                completion: Mutex::new(RequestCompletionSlot::default()),
                sensitive_evaluation,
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
    /// Includes the authenticated consumption User, including diagnostics.
    /// This collector never contains a policy, plaintext or a restore map.
    pub(crate) fn sensitive_evaluation(&self) -> Option<Arc<super::SensitiveEvaluation>> {
        self.inner.sensitive_evaluation.clone()
    }

    pub(crate) fn mark_diagnostic_request(
        &self,
        request_id: &RequestRecordId,
        selection: &cyder_domain::request_evidence::DiagnosticApiSelectionProof,
    ) -> bool {
        self.mutate(|draft| {
            if draft.is_diagnostic
                || RequestRecordId::parse(request_id.as_str()).is_err()
                || request_id != &draft.request_id
                || selection.operation() != draft.operation
                || selection.is_stream() != (draft.stream_mode == RequestStreamMode::Streaming)
            {
                return false;
            }
            draft.is_diagnostic = true;
            true
        })
    }

    // Source16 persistence fixtures retain the original immutable context.
    #[cfg(test)]
    pub(crate) fn bind_source_diagnostic_context(
        &self,
        context: cyder_domain::model_diagnostics::DiagnosticRequestContext,
    ) -> bool {
        if !self.mark_diagnostic_request(context.request_id(), context.selection()) {
            return false;
        }
        self.mutate(|draft| {
            draft.source_diagnostic_context = Some(context);
            true
        })
    }

    pub(crate) fn subscribe_completion_receipt(
        &self,
    ) -> Result<RequestCompletionReceiver, RequestCompletionSubscriptionError> {
        if !self.lock_draft().is_diagnostic {
            return Err(RequestCompletionSubscriptionError::NotDiagnostic);
        }
        let mut slot = self
            .inner
            .completion
            .lock()
            .expect("request completion slot lock poisoned");
        if self.is_terminal() {
            return Err(RequestCompletionSubscriptionError::AlreadyTerminal);
        }
        if slot.subscribed {
            return Err(RequestCompletionSubscriptionError::AlreadySubscribed);
        }
        let (sender, receiver) = oneshot::channel();
        slot.subscribed = true;
        slot.sender = Some(sender);
        Ok(RequestCompletionReceiver::new(receiver))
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
                channel_api: None,
            });
            true
        })
    }

    pub(crate) fn record_channel_api(&self, channel_api: SelectedChannelApiSnapshot) -> bool {
        self.mutate(|draft| {
            let Some(target) = draft.target.as_mut() else {
                return false;
            };
            if target.channel_api.is_some() {
                return false;
            }
            if channel_api.identity().provider_id() != target.provider.id
                || channel_api.identity().provider_version_id() != target.provider.version_id
                || channel_api.identity().model_id() != target.model.id
                || channel_api.identity().model_version_id() != target.model.version_id
            {
                return false;
            }
            target.channel_api = Some(channel_api);
            true
        })
    }

    pub(crate) fn record_upstream_request(
        &self,
        method: Option<String>,
        request_url: Option<CapturedUrlV22>,
    ) -> bool {
        self.mutate(|draft| {
            if draft.upstream.is_some() {
                return false;
            }
            draft.upstream_request_url = request_url.clone();
            draft.upstream = Some(UpstreamSnapshot {
                method,
                request_url: request_url
                    .as_ref()
                    .and_then(|url| super::normalize_url(url.as_str())),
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

    #[cfg(test)]
    pub(crate) fn begin_usage_observation(
        &self,
        profile: WireUsageProfile,
        input_image_count: i64,
    ) -> Result<bool, WireUsageError> {
        if input_image_count < 0 {
            return Err(WireUsageError::NegativeQuantity(input_image_count));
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
            .and_then(|target| target.channel_api.as_ref())
            .and_then(|channel_api| {
                WireUsageProfile::for_channel_api(&channel_api.identity().api()).ok()
            });
        if expected_profile != Some(profile) {
            return Ok(false);
        }
        let mut observation = WireUsageObservation::dispatched(profile);
        observation.observe_meter(
            WireMeter::ImageInputCount,
            input_image_count,
            WireEvidenceSource::DerivedExact,
        )?;
        draft.usage_observation = Some(observation);
        draft.usage_finality = WireFinality::NonFinal;
        draft.upstream_outcome = UpstreamOutcome::Indeterminate;
        Ok(true)
    }

    pub(crate) fn begin_dispatch_evidence(
        &self,
        pricing: impl Into<super::dispatch_pricing::FrozenEvidencePricing>,
        #[cfg(test)] billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
        profile: WireUsageProfile,
        input_image_count: i64,
        credit_lease: Option<CreditRuntimeLease>,
    ) -> Result<bool, WireUsageError> {
        let pricing = pricing.into();
        if input_image_count < 0 {
            return Err(WireUsageError::NegativeQuantity(input_image_count));
        }
        if self.is_terminal() {
            return Ok(false);
        }
        let mut lease_slot = self
            .inner
            .credit_lease
            .lock()
            .expect("request credit lease lock poisoned");
        let mut draft = self.lock_draft();
        let expected_profile = draft
            .target
            .as_ref()
            .and_then(|target| target.channel_api.as_ref())
            .and_then(|channel_api| {
                WireUsageProfile::for_channel_api(&channel_api.identity().api()).ok()
            });
        if self.is_terminal()
            || draft.dispatch_pricing.is_some()
            || draft.usage_observation.is_some()
            || expected_profile != Some(profile)
            || (credit_lease.is_some() && lease_slot.is_some())
            || pricing.requires_credit_lease() != credit_lease.is_some()
        {
            return Ok(false);
        }
        let mut observation = WireUsageObservation::dispatched(profile);
        observation.observe_meter(
            WireMeter::ImageInputCount,
            input_image_count,
            WireEvidenceSource::DerivedExact,
        )?;
        draft.dispatch_pricing = Some(pricing);
        #[cfg(test)]
        {
            draft.billing_profiles = billing_profiles;
        }
        draft.usage_observation = Some(observation);
        draft.usage_finality = WireFinality::NonFinal;
        draft.upstream_outcome = UpstreamOutcome::Indeterminate;
        *lease_slot = credit_lease;
        Ok(true)
    }

    #[cfg(test)]
    pub(crate) fn freeze_dispatch_pricing(
        &self,
        pricing: impl Into<super::dispatch_pricing::FrozenEvidencePricing>,
        #[cfg(test)] billing_profiles: Vec<cyder_database::terminal_v17::BillingProfileSnapshotV17>,
    ) -> bool {
        let pricing = pricing.into();
        self.mutate(|draft| {
            if draft.dispatch_pricing.is_some() {
                return false;
            }
            draft.dispatch_pricing = Some(pricing);
            #[cfg(test)]
            {
                draft.billing_profiles = billing_profiles;
            }
            true
        })
    }

    pub(crate) fn usage_component_identity(
        &self,
        component_id: u16,
    ) -> Option<cyder_domain::usage::v2::UsageComponentIdentity> {
        self.lock_draft()
            .dispatch_pricing
            .as_ref()?
            .identity(component_id)
            .cloned()
    }

    pub(crate) fn component_image_spec(
        &self,
        component_id: u16,
    ) -> Option<cyder_domain::usage::v2::ImageSpec> {
        self.lock_draft()
            .dispatch_pricing
            .as_ref()?
            .known_facts()
            .iter()
            .find(|fact| fact.component_id == component_id)
            .and_then(|fact| fact.image_spec.clone())
    }

    pub(crate) fn apply_native_usage_component(
        &self,
        component: cyder_domain::usage::v2::UsageComponentObservation,
    ) -> bool {
        self.mutate(|draft| {
            let component_id = component.identity().component_id;
            let identity_matches = draft
                .dispatch_pricing
                .as_ref()
                .and_then(|pricing| pricing.identity(component_id))
                .is_some_and(|expected| expected == component.identity());
            if !identity_matches || draft.native_usage_components.contains_key(&component_id) {
                return false;
            }
            draft
                .native_usage_components
                .insert(component_id, component);
            true
        })
    }

    #[cfg(test)]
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

    pub(crate) fn observe_usage_meter(
        &self,
        meter: WireMeter,
        quantity: i64,
        source: WireEvidenceSource,
    ) -> Result<bool, WireUsageError> {
        self.mutate_usage_observation(|observation| {
            observation.observe_meter(meter, quantity, source)
        })
    }

    #[cfg(test)]
    pub(crate) fn observe_usage_detail(
        &self,
        detail: WireDetail,
        quantity: i64,
        source: WireEvidenceSource,
    ) -> Result<bool, WireUsageError> {
        self.mutate_usage_observation(|observation| {
            observation.observe_detail(detail, quantity, source)
        })
    }

    pub(crate) fn apply_usage_observation(
        &self,
        observed: &WireUsageObservation,
    ) -> Result<bool, WireUsageError> {
        self.mutate_usage_observation(|current| merge_usage_observation(current, observed))
    }

    fn mutate_usage_observation(
        &self,
        mutate: impl FnOnce(&mut WireUsageObservation) -> Result<(), WireUsageError>,
    ) -> Result<bool, WireUsageError> {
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
            if draft.usage_observation.is_none() || draft.usage_finality == WireFinality::Final {
                return false;
            }
            draft.usage_finality = WireFinality::Final;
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
                draft.usage_finality = WireFinality::Final;
            }
            true
        })
    }

    pub(crate) fn record_diagnostic(
        &self,
        stage: ExecutionStage,
        detail: DiagnosticDetailV5,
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

    pub(crate) fn record_patch_evaluation_v22(
        &self,
        patch: cyder_domain::request_evidence::v22::PatchV22,
    ) -> bool {
        self.mutate(|draft| match &draft.patch {
            Some(existing) => existing == &patch,
            None => {
                draft.patch = Some(patch);
                true
            }
        })
    }

    pub(crate) fn record_patch_application_v22(
        &self,
        result: cyder_domain::request_evidence::v22::PatchApplicationResultV22,
        failed_rule: Option<cyder_domain::request_evidence::v22::PatchRuleReferenceV22>,
    ) -> bool {
        use cyder_domain::request_evidence::v22::PatchApplicationResultV22::*;
        self.mutate(|draft| {
            let Some(patch) = draft.patch.as_mut() else {
                return false;
            };
            let Some(plan) = patch.planned_rules.as_ref() else {
                return false;
            };
            if patch.evaluation_issue.is_some()
                || failed_rule.is_some_and(|r| !plan.contains(&r))
                || failed_rule.is_some() && result != Failed
                || plan.is_empty() != (result == NotNeeded)
                || !matches!(result, Applied | Failed | NotNeeded)
                || !matches!(patch.result, NotApplied | NotNeeded)
            {
                return false;
            }
            patch.result = result;
            patch.failed_rule = failed_rule;
            true
        })
    }

    pub(crate) fn record_patch_diagnostics<L, C, A, O>(
        &self,
        evaluation: PatchEvaluatedDetailV2,
        layers: L,
        conflicts: C,
        applied: A,
        overridden: O,
    ) -> Result<bool, DiagnosticValidationError>
    where
        L: IntoIterator<Item = PatchLayerDetailV2>,
        C: IntoIterator<Item = PatchConflictDetailV2>,
        A: IntoIterator<Item = PatchRuleAppliedDetailV2>,
        O: IntoIterator<Item = PatchRuleOverriddenDetailV2>,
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
            DiagnosticDetailV5::PatchEvaluated(evaluation),
        )?;
        for layer in layers {
            draft.diagnostics.try_record(
                ExecutionStage::Patch,
                occurred_after_ms,
                DiagnosticDetailV5::PatchLayer(layer),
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

    pub(crate) fn record_transform_run_fact(
        &self,
        side: TransformSideV23,
        fact: TransformRunFactV23,
    ) {
        let mut draft = self.lock_draft();
        if self.is_terminal() {
            return;
        }
        let collector = match side {
            TransformSideV23::Request => &mut draft.request_transform,
            TransformSideV23::Response => &mut draft.response_transform,
        };
        collector.record_run_fact(fact);
    }

    pub(crate) fn record_transform_diagnostics(
        &self,
        segment: TransformSegmentV3,
        _protocols_share_wire_format: bool,
        summary: &TransformOutcomeSummary,
        _failure: Option<&TransformFailure>,
    ) -> Result<bool, DiagnosticValidationError> {
        #[cfg(test)]
        if self.lock_draft().api_key.source_version_id().is_some() {
            return self.record_legacy_transform_diagnostics(
                segment,
                _protocols_share_wire_format,
                summary,
                _failure,
            );
        }
        let mut draft = self.lock_draft();
        if self.is_terminal() {
            return Ok(false);
        }
        let side = match segment {
            TransformSegmentV3::Request => TransformSideV23::Request,
            TransformSegmentV3::NonStreamResponse | TransformSegmentV3::StreamResponse => {
                TransformSideV23::Response
            }
        };
        let mut collector = summary.collector_v23(side).clone();
        if let Some(failure) = _failure {
            if failure.reason_code
                != cyder_domain::request_evidence::TransformReasonCode::UpstreamApplicationFailed
            {
                collector.record_run_fact(match failure.origin {
                    cyder_domain::request_evidence::TransformFailureOrigin::DownstreamInput
                    | cyder_domain::request_evidence::TransformFailureOrigin::TargetCapability => {
                        TransformRunFactV23::Rejected
                    }
                    _ => TransformRunFactV23::Error,
                });
            }
        }
        if !collector.has_run_fact() {
            return Ok(true);
        }
        #[cfg(test)]
        if self.inner.writer.transform_collection_failure_for_test() {
            collector.mark_unavailable(cyder_domain::request_evidence::v23::DiagnosticUnavailableReasonV23::CollectionFailed);
        }
        match side {
            TransformSideV23::Request => draft.request_transform = collector,
            TransformSideV23::Response => draft.response_transform = collector,
        }
        Ok(true)
    }

    #[cfg(test)]
    fn record_legacy_transform_diagnostics(
        &self,
        segment: TransformSegmentV3,
        protocols_share_wire_format: bool,
        summary: &TransformOutcomeSummary,
        failure: Option<&TransformFailure>,
    ) -> Result<bool, DiagnosticValidationError> {
        if self.is_terminal() {
            return Ok(false);
        }
        let details = super::project_transform_segment(
            segment,
            protocols_share_wire_format,
            summary,
            failure,
        )?;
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

        let draft = self.lock_draft().clone();
        let sensitive_content_summary = self
            .inner
            .sensitive_evaluation
            .as_ref()
            .map(|evaluation| {
                evaluation.seal(
                    outcome.status,
                    draft.target.as_ref().map(|target| target.provider.id),
                )
            })
            .transpose()
            .map_err(|_| {
                self.invalid_domain_snapshot(
                    &draft.request_id,
                    "sensitive_content_summary",
                    "invalid safe evaluation",
                )
            })?
            .flatten();
        let terminal_stage = outcome.stage;
        let completion = self.take_completion_notifier(
            &draft.request_id,
            outcome.status,
            outcome.stage,
            draft.timing.upstream_request_sent_after_ms.is_some(),
        );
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
        #[cfg(test)]
        let source_api_key_version_id = draft.api_key.source_version_id();
        #[cfg(test)]
        let native_capture = source_api_key_version_id.is_none();
        #[cfg(not(test))]
        let native_capture = true;
        let input = RequestRecordInput {
            request_id: draft.request_id,
            client_request_id: draft.client_request_id,
            api_key: draft.api_key.into_snapshot(),
            client_ip: draft.client_ip,
            operation: draft.operation,
            downstream_protocol: draft.downstream_protocol,
            stream_mode: draft.stream_mode,
            downstream_method: draft.downstream_method,
            downstream_request_url: draft
                .downstream_request_url
                .as_ref()
                .and_then(|url| super::normalize_url(url.as_str())),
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

        let record = input;
        let wire_usage_observation = match draft.usage_observation {
            Some(mut observation) => {
                for field in WireField::ALL {
                    let value = match field {
                        WireField::Meter(meter) => observation.meters().get(meter),
                        WireField::Detail(detail) => observation.details().get(detail),
                    };
                    let already_diagnosed = observation
                        .issues()
                        .iter()
                        .any(|issue| issue.affected_fields.contains(field));
                    if value == WireValue::Unavailable && !already_diagnosed {
                        observation
                            .degrade(field, WireIssueReason::TerminalUsageNotObserved)
                            .map_err(|error| self.invalid_usage(&request_id, error))?;
                    }
                }
                let mut aggregated_usage_issues = std::collections::BTreeMap::new();
                for issue in observation.issues() {
                    let reason = cyder_transform::wire_usage::issue_reason_v2(issue.reason);
                    let quantity_key = issue
                        .affected_fields
                        .fields()
                        .find_map(cyder_transform::wire_usage::field_quantity_key);
                    aggregated_usage_issues
                        .entry(reason)
                        .and_modify(|existing| {
                            if *existing != quantity_key {
                                *existing = None;
                            }
                        })
                        .or_insert(quantity_key);
                }
                for (reason, quantity_key) in aggregated_usage_issues {
                    let result = diagnostics.try_record(
                        terminal_stage,
                        total_duration_ms,
                        DiagnosticDetailV5::UsageObservationDegraded(
                            super::UsageObservationDegradedDetailV1 {
                                reason,
                                quantity_key,
                            },
                        ),
                    );
                    if let Err(error) = result {
                        if !native_capture {
                            return Err(self.invalid_diagnostic(&request_id, error));
                        }
                        cyder_tools::log::warn!(
                            "request diagnostics degraded: request_id={} reason=usage_observation_collection_failed",
                            request_id.as_str()
                        );
                    }
                }
                Some(observation)
            }
            None => None,
        };
        let dispatched = record.timing.upstream_request_sent_after_ms.is_some();
        let usage_fact = match draft.dispatch_pricing.as_ref().filter(|_| dispatched) {
            Some(pricing) => {
                #[cfg(not(test))]
                let project = super::project_request_usage_fact_v24;
                #[cfg(test)]
                let project = if native_capture {
                    super::project_request_usage_fact_v24
                } else {
                    super::project_request_usage_v2
                };
                project(
                    wire_usage_observation.as_ref(),
                    draft.usage_finality,
                    &pricing.identities(),
                    draft.native_usage_components.into_values().collect(),
                    record.outcome.status == RequestRecordStatus::Success,
                    record.actual_response_mode != ActualResponseMode::NotFormed,
                )
                .map_err(|error| self.invalid_usage_projection(&request_id, error))?
            }
            None => cyder_domain::usage::v2::RequestUsageFact::not_applicable(),
        };
        let native = if native_capture {
            Some(super::terminal_v24::NativeCaptureV24 {
                request_source: if draft.is_diagnostic {
                    cyder_domain::request_evidence::v23::RequestSourceV23::AdminDiagnostic
                } else {
                    cyder_domain::request_evidence::v23::RequestSourceV23::Standard
                },
                downstream_url: draft.downstream_request_url,
                upstream_url: draft.upstream_request_url,
                patch: draft.patch,
                request_transform_status: draft.request_transform.status(),
                response_transform_status: draft.response_transform.status(),
                diagnostic: Some(cyder_domain::request_evidence::v23::DiagnosticV23 {
                    request: draft.request_transform.finish().diagnostic,
                    response: draft.response_transform.finish().diagnostic,
                }),
                producer_profile: usage_fact
                    .components()
                    .first()
                    .map(|c| c.producer_profile()),
                usage: cyder_domain::usage::v24::normalize_request_usage_v24(&usage_fact).map_err(
                    |_| self.invalid_usage_projection(&request_id, "invalid native usage"),
                )?,
                ..Default::default()
            })
        } else {
            None
        };
        let diagnostic_events = diagnostics.into_events();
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
            #[cfg(test)]
            source_api_key_version_id,
            user_identity: draft.user_identity,
            #[cfg(test)]
            usage_fact,
            native,
            diagnostic_events,
            artifact_captures,
            credit_lease,
            dispatch_pricing: draft.dispatch_pricing,
            #[cfg(test)]
            billing_profiles: draft.billing_profiles,
            #[cfg(test)]
            diagnostic_context: draft.source_diagnostic_context,
            sensitive_content_summary,
            completion,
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
        let completion = self.take_completion_notifier(
            &request_id,
            RequestRecordStatus::Error,
            ExecutionStage::DownstreamSend,
            false,
        );
        self.complete_invalid_terminal_snapshot();
        drop(
            self.inner
                .credit_lease
                .lock()
                .expect("request credit lease lock poisoned")
                .take(),
        );
        let finish = self.invalid_snapshot(&request_id, error);
        if let Some(completion) = completion {
            completion.complete(RequestCompletionPersistence::Failed {
                reason: EvidenceGapReason::FreezeInvalid,
                error_category: Some(EvidenceErrorCategory::Validation),
            });
        }
        finish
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
        #[cfg(test)]
        eprintln!(
            "test request snapshot rejected: field={} reason={}",
            error.field, error.reason
        );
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

    fn invalid_usage(
        &self,
        request_id: &RequestRecordId,
        error: WireUsageError,
    ) -> RequestEvidenceFinish {
        self.invalid_domain_snapshot(request_id, "usage_fact", &error.to_string())
    }

    fn invalid_usage_projection(
        &self,
        request_id: &RequestRecordId,
        error: &'static str,
    ) -> RequestEvidenceFinish {
        self.invalid_domain_snapshot(request_id, "usage_v2", error)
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
        #[cfg(test)]
        eprintln!("test domain snapshot rejected: field={field} reason={reason}");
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

    fn take_completion_notifier(
        &self,
        request_id: &RequestRecordId,
        request_status: RequestRecordStatus,
        terminal_stage: ExecutionStage,
        dispatched: bool,
    ) -> Option<RequestCompletionNotifier> {
        self.inner
            .completion
            .lock()
            .expect("request completion slot lock poisoned")
            .sender
            .take()
            .map(|sender| {
                RequestCompletionNotifier::new(
                    sender,
                    request_id.clone(),
                    request_status,
                    terminal_stage,
                    dispatched,
                )
            })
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
        .and_then(|target| target.channel_api.as_ref())
        .map(|channel_api| channel_api.identity().request_contract().wire_protocol())
}

fn merge_usage_observation(
    current: &mut WireUsageObservation,
    observed: &WireUsageObservation,
) -> Result<(), WireUsageError> {
    let replace_snapshot = matches!(
        observed.profile(),
        WireUsageProfile::ResponsesConversation
            | WireUsageProfile::AnthropicConversation
            | WireUsageProfile::GeminiConversation
            | WireUsageProfile::DeepseekChatConversation
            | WireUsageProfile::DeepseekResponsesConversation
            | WireUsageProfile::DeepseekMessagesConversation
            | WireUsageProfile::ClinepassChatConversation
            | WireUsageProfile::CliproxyapiChatConversation
            | WireUsageProfile::CliproxyapiResponsesConversation
            | WireUsageProfile::CliproxyapiMessagesConversation
            | WireUsageProfile::CliproxyapiGeminiConversation
            | WireUsageProfile::SiliconflowChatConversation
            | WireUsageProfile::SiliconflowMessagesConversation
            | WireUsageProfile::OpenrouterChatConversation
            | WireUsageProfile::OpenrouterResponsesConversation
            | WireUsageProfile::OpenrouterMessagesConversation
            | WireUsageProfile::OpencodeZenChatConversation
            | WireUsageProfile::OpencodeZenResponsesConversation
            | WireUsageProfile::OpencodeZenMessagesConversation
            | WireUsageProfile::OpencodeZenGeminiConversation
            | WireUsageProfile::OpencodeGoChatConversation
            | WireUsageProfile::OpencodeGoResponsesConversation
            | WireUsageProfile::OpencodeGoMessagesConversation
            | WireUsageProfile::OpencodeGoGeminiConversation
            | WireUsageProfile::CommandCodeChatConversation
            | WireUsageProfile::CommandCodeResponsesConversation
            | WireUsageProfile::CommandCodeMessagesConversation
    );
    if current.profile() != observed.profile() {
        return Err(WireUsageError::ProducerProfileMismatch {
            expected: current.profile(),
            observed: observed.profile(),
        });
    }
    for meter in WireMeter::ALL {
        if let WireValue::Known { quantity, source } = observed.meters().get(meter) {
            if replace_snapshot {
                replace_snapshot_field(current, WireField::Meter(meter), quantity.get(), source)?;
            } else {
                merge_observed_field(current, WireField::Meter(meter), quantity.get(), source)?;
            }
        }
    }
    for detail in WireDetail::ALL {
        if let WireValue::Known { quantity, source } = observed.details().get(detail) {
            if replace_snapshot {
                replace_snapshot_field(current, WireField::Detail(detail), quantity.get(), source)?;
            } else {
                merge_observed_field(current, WireField::Detail(detail), quantity.get(), source)?;
            }
        }
    }
    for issue in observed.issues() {
        for field in issue.affected_fields.fields() {
            current.degrade(field, issue.reason)?;
        }
    }
    Ok(())
}

fn merge_observed_field(
    current: &mut WireUsageObservation,
    field: WireField,
    quantity: i64,
    source: WireEvidenceSource,
) -> Result<(), WireUsageError> {
    let observed = match field {
        WireField::Meter(meter) => current.observe_meter(meter, quantity, source),
        WireField::Detail(detail) => current.observe_detail(detail, quantity, source),
    };
    match observed {
        Ok(()) => Ok(()),
        Err(WireUsageError::ObservationConflict {
            existing, observed, ..
        }) => {
            let reason = match (existing.quantity(), observed.quantity()) {
                (Some(existing), Some(observed)) if observed < existing => {
                    WireIssueReason::SnapshotRegression
                }
                _ => WireIssueReason::ComponentConflict,
            };
            current.degrade(field, reason)
        }
        Err(error) => Err(error),
    }
}

fn replace_snapshot_field(
    current: &mut WireUsageObservation,
    field: WireField,
    quantity: i64,
    source: WireEvidenceSource,
) -> Result<(), WireUsageError> {
    if current.issues().iter().any(|issue| {
        issue.reason == WireIssueReason::SnapshotRegression && issue.affected_fields.contains(field)
    }) {
        return Ok(());
    }
    let observed = match field {
        WireField::Meter(meter) => current.replace_meter(meter, quantity, source),
        WireField::Detail(detail) => current.replace_detail(detail, quantity, source),
    };
    match observed {
        Ok(()) => Ok(()),
        Err(WireUsageError::ObservationConflict { .. }) => {
            current.degrade(field, WireIssueReason::SnapshotRegression)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
