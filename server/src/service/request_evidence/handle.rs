use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use crate::schema::enum_def::{
    ActualResponseMode, DownstreamProtocol, ExecutionStage, RequestOperation, RequestStreamMode,
    ResponseVisibility,
};
use crate::service::artifact::{ArtifactCaptureHandle, ArtifactKindV4};
use crate::service::transform::{TransformFailure, TransformOutcomeSummary};

use super::{
    ApiKeySnapshot, CostSummary, DiagnosticCollectorV2, DiagnosticDetailV2,
    DiagnosticValidationError, ErrorFacts, EvidenceEnvelopeV7, EvidenceEnvelopeValidationError,
    EvidenceErrorCategory, EvidenceFinalizer, EvidenceGapReason, EvidenceWriter,
    FrozenRequestEvidence, ModelSnapshot, PatchConflictDetailV1, PatchEvaluatedDetailV1,
    PatchLayerDetailV1, PatchRuleAppliedDetailV1, PatchRuleOverriddenDetailV1, ProviderKeySnapshot,
    ProviderSnapshot, RequestRecord, RequestRecordId, RequestRecordInput,
    RequestRecordValidationError, RequestTiming, RequestTimingInput, SourceSnapshot,
    TargetSnapshot, TerminalOutcome, TransformSegmentV2, UpstreamSnapshot, UrlSnapshot,
    UsageSummary, envelope_failure, project_transform_segment,
};

#[derive(Debug, Clone)]
pub(crate) struct RequestEvidenceStart {
    pub(crate) request_id: String,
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
    target: Option<TargetSnapshot>,
    upstream: Option<UpstreamSnapshot>,
    actual_response_mode: ActualResponseMode,
    downstream_http_status: Option<u16>,
    actual_response_recorded: bool,
    timing: RequestEvidenceTimingFacts,
    usage_summary: Option<UsageSummary>,
    cost_summary: Option<CostSummary>,
    diagnostics: DiagnosticCollectorV2,
}

struct RequestEvidenceInner {
    terminal: AtomicBool,
    draft: Mutex<RequestEvidenceDraft>,
    artifact_captures: Mutex<ArtifactCaptureSlots>,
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
        let request_id = RequestRecordId::parse(start.request_id)?;
        let diagnostics = DiagnosticCollectorV2::new(request_id.clone());
        Ok(Self {
            inner: Arc::new(RequestEvidenceInner {
                terminal: AtomicBool::new(false),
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
                    target: None,
                    upstream: None,
                    actual_response_mode: ActualResponseMode::NotFormed,
                    downstream_http_status: None,
                    actual_response_recorded: false,
                    timing: RequestEvidenceTimingFacts::default(),
                    usage_summary: None,
                    cost_summary: None,
                    diagnostics,
                }),
                artifact_captures: Mutex::new(ArtifactCaptureSlots::default()),
                writer,
                finalizer,
            }),
        })
    }

    pub(crate) fn request_id(&self) -> String {
        self.lock_draft().request_id.as_str().to_string()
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
        if super::validate_actual_response(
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
        if super::validate_actual_response(mode, downstream_http_status).is_err() {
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

    pub(crate) fn record_provider_key(&self, provider_key: ProviderKeySnapshot) -> bool {
        self.mutate(|draft| {
            let Some(source) = draft
                .target
                .as_mut()
                .and_then(|target| target.source.as_mut())
            else {
                return false;
            };
            if source.provider_key.is_some() {
                return false;
            }
            source.provider_key = Some(provider_key);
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

    pub(crate) fn record_summaries(
        &self,
        usage_summary: Option<UsageSummary>,
        cost_summary: Option<CostSummary>,
    ) -> bool {
        self.mutate(|draft| {
            if draft.usage_summary.is_some() || draft.cost_summary.is_some() {
                return false;
            }
            draft.usage_summary = usage_summary;
            draft.cost_summary = cost_summary;
            true
        })
    }

    pub(crate) fn record_diagnostic(
        &self,
        stage: ExecutionStage,
        detail: DiagnosticDetailV2,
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
            DiagnosticDetailV2::PatchEvaluated(evaluation),
        )?;
        for layer in layers {
            draft.diagnostics.try_record(
                ExecutionStage::Patch,
                occurred_after_ms,
                DiagnosticDetailV2::PatchLayer(layer),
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
        segment: TransformSegmentV2,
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

        let draft = self.lock_draft().clone();
        let diagnostic_events = draft.diagnostics.clone().into_events();
        let request_id = draft.request_id.clone();
        let total_duration_ms = draft
            .received_instant
            .elapsed()
            .as_millis()
            .min(i64::MAX as u128) as i64;
        let timing = match RequestTiming::try_new(RequestTimingInput {
            received_at: draft.received_at,
            total_duration_ms,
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
            target: draft.target,
            upstream: draft.upstream,
            actual_response_mode: draft.actual_response_mode,
            downstream_http_status: draft.downstream_http_status,
            outcome,
            timing,
            usage_summary: draft.usage_summary,
            cost_summary: draft.cost_summary,
        };

        let record = RequestRecord::try_new(input)
            .map_err(|error| self.invalid_snapshot(&request_id, error))?;
        EvidenceEnvelopeV7::validate_frozen_parts(&request_id, &record, &diagnostic_events)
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
            diagnostic_events,
            artifact_captures,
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
        self.invalid_snapshot(&request_id, error)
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        config::{DatabaseIoConfig, EvidenceWriterConfig},
        database::{
            TestDatabase, error::PersistenceError, request_record::RequestRecordRepository,
            runtime::DatabaseWorkload,
        },
        schema::enum_def::{ProxyErrorCode, RequestRecordStatus},
        service::artifact::{
            ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
            ArtifactInitialManifestV4, FailedArtifactManifestInputV4,
        },
        service::request_evidence::{
            AclDecisionDetailV1, AclEffectV1, DiagnosticDetailV2, DiagnosticEventKindV2,
            normalize_url,
        },
        service::transform::{
            TransformAction, TransformDiagnosticCollector, TransformDiagnosticFact,
            TransformFailureOrigin, TransformOutcomeKind, TransformPhase, TransformReasonCode,
            TransformSemanticUnit, transform_failure,
        },
    };
    use tokio::sync::{Barrier, Notify};

    fn start(request_id: &str) -> RequestEvidenceStart {
        RequestEvidenceStart {
            request_id: request_id.to_string(),
            client_request_id: Some("client-1".to_string()),
            api_key: ApiKeySnapshot {
                id: 1,
                name: "test key".to_string(),
                key_prefix: "cyde".to_string(),
                key_last4: "last".to_string(),
            },
            client_ip: Some("127.0.0.1".to_string()),
            operation: RequestOperation::ModelsList,
            downstream_protocol: DownstreamProtocol::Openai,
            stream_mode: RequestStreamMode::NonStreaming,
            downstream_method: "GET".to_string(),
            downstream_request_url: normalize_url("/ai/openai/v1/models"),
            received_at: 1_700_000_000_000,
            received_instant: Instant::now(),
        }
    }

    fn error_facts() -> ErrorFacts {
        ErrorFacts::try_new(
            ProxyErrorCode::ServerError,
            500,
            None,
            None,
            "Internal server error.",
        )
        .expect("error facts should be valid")
    }

    fn ready_artifact_handle(request_id: &str, kind: ArtifactKindV4) -> ArtifactCaptureHandle {
        ArtifactCaptureHandle::ready(artifact_manifest(request_id, kind))
    }

    fn artifact_manifest(request_id: &str, kind: ArtifactKindV4) -> ArtifactInitialManifestV4 {
        ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: RequestRecordId::parse(request_id).unwrap(),
            artifact_kind: kind,
            failure_code: ArtifactFailureCodeV4::WriterUnavailable,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: Some(2),
            captured_at: 1_700_000_000_010,
        })
        .unwrap()
    }

    async fn wait_for_writer_snapshot(
        writer: &EvidenceWriter,
        predicate: impl Fn(&super::super::EvidenceWriterSnapshot) -> bool,
    ) {
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                if predicate(&writer.snapshot()) {
                    return;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("writer snapshot condition should become true");
    }

    #[tokio::test]
    async fn authenticated_handle_freezes_and_submits_one_terminal_record() {
        let database = TestDatabase::new_sqlite_default("request-evidence-handle.sqlite").await;
        let handle = RequestEvidenceHandle::try_new(
            Arc::new(EvidenceWriter::new(database.runtime())),
            start("9f1cc9e5-12f7-45eb-a020-71a0b742fef9"),
        )
        .expect("handle should construct");
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));

        assert_eq!(
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );
        assert_eq!(
            handle.finish_error(
                ExecutionStage::DownstreamSend,
                ResponseVisibility::HeadersCommitted,
                error_facts(),
            ),
            RequestEvidenceFinish::AlreadyTerminal
        );
        let _ = handle.inner.writer.flush().await;
        let row = RequestRecordRepository::get_by_request_id(
            &database,
            "9f1cc9e5-12f7-45eb-a020-71a0b742fef9",
        )
        .await
        .expect("terminal RequestRecord should persist");
        assert_eq!(row.status, RequestRecordStatus::Success);
        handle.inner.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn actual_response_facts_are_valid_idempotent_and_independent_from_request_intent() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-actual-response.sqlite").await;
        let handle = RequestEvidenceHandle::try_new(
            Arc::new(EvidenceWriter::new(database.runtime())),
            start("7f1cc9e5-12f7-45eb-a020-71a0b742fef7"),
        )
        .expect("handle should construct");

        assert!(!handle.record_actual_response(ActualResponseMode::NotFormed, Some(204)));
        assert!(!handle.record_actual_response(ActualResponseMode::NonStreaming, None));
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(204)));
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(204)));
        assert!(!handle.record_actual_response(ActualResponseMode::Streaming, Some(204)));
        assert_eq!(
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );
        handle.inner.writer.flush().await.unwrap();
        let row = RequestRecordRepository::get_by_request_id(
            &database,
            "7f1cc9e5-12f7-45eb-a020-71a0b742fef7",
        )
        .await
        .expect("actual response facts should persist");
        assert_eq!(row.stream_mode, RequestStreamMode::NonStreaming);
        assert_eq!(row.actual_response_mode, ActualResponseMode::NonStreaming);
        assert_eq!(row.downstream_http_status, Some(204));
        handle.inner.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn request_artifact_slots_accept_each_kind_once_without_cloning_handles() {
        let database = TestDatabase::new_sqlite_default("request-artifact-slots.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef8";
        let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
            .expect("handle should construct");

        assert!(handle.record_artifact_capture(
            ArtifactKindV4::DownstreamRequest,
            ready_artifact_handle(request_id, ArtifactKindV4::DownstreamRequest),
        ));
        assert!(!handle.record_artifact_capture(
            ArtifactKindV4::DownstreamRequest,
            ready_artifact_handle(request_id, ArtifactKindV4::DownstreamRequest),
        ));
        assert!(handle.record_artifact_capture(
            ArtifactKindV4::UpstreamRequest,
            ready_artifact_handle(request_id, ArtifactKindV4::UpstreamRequest),
        ));
        assert!(handle.record_artifact_capture(
            ArtifactKindV4::UpstreamResponse,
            ready_artifact_handle(request_id, ArtifactKindV4::UpstreamResponse),
        ));
        assert!(handle.record_artifact_capture(
            ArtifactKindV4::DownstreamResponse,
            ready_artifact_handle(request_id, ArtifactKindV4::DownstreamResponse),
        ));

        for kind in [
            ArtifactKindV4::DownstreamRequest,
            ArtifactKindV4::UpstreamRequest,
            ArtifactKindV4::UpstreamResponse,
            ArtifactKindV4::DownstreamResponse,
        ] {
            let manifest = handle
                .take_artifact_capture_for_test(kind)
                .expect("typed slot should contain its handle")
                .resolve()
                .await
                .unwrap();
            assert_eq!(manifest.artifact_kind(), kind);
        }
        assert!(
            handle
                .take_artifact_capture_for_test(ArtifactKindV4::DownstreamRequest)
                .is_none()
        );
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn streaming_response_commit_atomically_records_facts_and_both_handles_once() {
        let database =
            TestDatabase::new_sqlite_default("streaming-response-atomic-commit.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let request_id = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";
        let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
            .expect("handle should construct");

        assert_eq!(
            handle.commit_streaming_response(
                200,
                ready_artifact_handle(request_id, ArtifactKindV4::UpstreamResponse),
                ready_artifact_handle(request_id, ArtifactKindV4::DownstreamResponse),
            ),
            RequestEvidenceStreamingResponseCommit::Committed
        );
        assert!(handle.has_artifact_capture_for_test(ArtifactKindV4::UpstreamResponse));
        assert!(handle.has_artifact_capture_for_test(ArtifactKindV4::DownstreamResponse));
        assert!(handle.record_actual_response(ActualResponseMode::Streaming, Some(200)));

        assert_eq!(
            handle.commit_streaming_response(
                200,
                ready_artifact_handle(request_id, ArtifactKindV4::UpstreamResponse),
                ready_artifact_handle(request_id, ArtifactKindV4::DownstreamResponse),
            ),
            RequestEvidenceStreamingResponseCommit::Rejected
        );
        for kind in [
            ArtifactKindV4::UpstreamResponse,
            ArtifactKindV4::DownstreamResponse,
        ] {
            let manifest = handle
                .take_artifact_capture_for_test(kind)
                .expect("original atomically committed handle must remain")
                .resolve()
                .await
                .unwrap();
            assert_eq!(manifest.artifact_kind(), kind);
        }

        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn streaming_response_commit_rejection_never_partially_mutates_facts_or_slots() {
        let database =
            TestDatabase::new_sqlite_default("streaming-response-atomic-reject.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));

        let occupied_id = "4f1cc9e5-12f7-45eb-a020-71a0b742fef4";
        let occupied = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(occupied_id))
            .expect("handle should construct");
        assert!(occupied.record_artifact_capture(
            ArtifactKindV4::UpstreamResponse,
            ready_artifact_handle(occupied_id, ArtifactKindV4::UpstreamResponse),
        ));
        assert_eq!(
            occupied.commit_streaming_response(
                200,
                ready_artifact_handle(occupied_id, ArtifactKindV4::UpstreamResponse),
                ready_artifact_handle(occupied_id, ArtifactKindV4::DownstreamResponse),
            ),
            RequestEvidenceStreamingResponseCommit::Rejected
        );
        assert!(!occupied.has_artifact_capture_for_test(ArtifactKindV4::DownstreamResponse));
        assert!(occupied.record_actual_response(ActualResponseMode::NotFormed, None));

        let wrong_kind_id = "3f1cc9e5-12f7-45eb-a020-71a0b742fef3";
        let wrong_kind = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(wrong_kind_id))
            .expect("handle should construct");
        assert_eq!(
            wrong_kind.commit_streaming_response(
                200,
                ready_artifact_handle(wrong_kind_id, ArtifactKindV4::DownstreamRequest),
                ready_artifact_handle(wrong_kind_id, ArtifactKindV4::DownstreamResponse),
            ),
            RequestEvidenceStreamingResponseCommit::Rejected
        );
        assert!(!wrong_kind.has_artifact_capture_for_test(ArtifactKindV4::UpstreamResponse));
        assert!(!wrong_kind.has_artifact_capture_for_test(ArtifactKindV4::DownstreamResponse));
        assert!(wrong_kind.record_actual_response(ActualResponseMode::NotFormed, None));

        let terminal_id = "2f1cc9e5-12f7-45eb-a020-71a0b742fef2";
        let terminal = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(terminal_id))
            .expect("handle should construct");
        assert_eq!(
            terminal
                .finish_error_async(
                    ExecutionStage::DownstreamSend,
                    ResponseVisibility::NotVisible,
                    error_facts(),
                )
                .await,
            RequestEvidenceFinish::Submitted
        );
        assert_eq!(
            terminal.commit_streaming_response(
                200,
                ready_artifact_handle(terminal_id, ArtifactKindV4::UpstreamResponse),
                ready_artifact_handle(terminal_id, ArtifactKindV4::DownstreamResponse),
            ),
            RequestEvidenceStreamingResponseCommit::Rejected
        );
        assert!(!terminal.has_artifact_capture_for_test(ArtifactKindV4::UpstreamResponse));
        assert!(!terminal.has_artifact_capture_for_test(ArtifactKindV4::DownstreamResponse));

        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn terminal_hook_and_response_finish_before_ordered_artifact_finalization() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-artifact-finalization.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef7";
        let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
            .expect("handle should construct");
        let downstream_manifest = artifact_manifest(request_id, ArtifactKindV4::DownstreamRequest);
        let upstream_manifest = artifact_manifest(request_id, ArtifactKindV4::UpstreamRequest);
        let (downstream_completion, downstream_capture) =
            ArtifactCaptureHandle::pending(downstream_manifest.clone());
        let (upstream_completion, upstream_capture) =
            ArtifactCaptureHandle::pending(upstream_manifest.clone());
        assert!(
            handle.record_artifact_capture(ArtifactKindV4::DownstreamRequest, downstream_capture,)
        );
        assert!(handle.record_artifact_capture(ArtifactKindV4::UpstreamRequest, upstream_capture,));
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
        let terminal_hook_called = Arc::new(AtomicBool::new(false));

        let finish = tokio::time::timeout(Duration::from_millis(50), {
            let terminal_hook_called = Arc::clone(&terminal_hook_called);
            handle.finish_success_async_with_terminal_hook(
                ResponseVisibility::HeadersCommitted,
                move || terminal_hook_called.store(true, Ordering::Release),
            )
        })
        .await
        .expect("terminal completion must not wait for Artifact handles");

        assert_eq!(finish, RequestEvidenceFinish::Submitted);
        assert!(terminal_hook_called.load(Ordering::Acquire));
        assert_eq!(writer.snapshot().finalizations_active, 1);
        assert_eq!(writer.snapshot().enqueued, 0);
        upstream_completion
            .complete(upstream_manifest)
            .expect("upstream completion should remain owned");
        tokio::task::yield_now().await;
        assert_eq!(
            writer.snapshot().enqueued,
            0,
            "canonical DownstreamRequest ordering must keep finalization pending"
        );
        downstream_completion
            .complete(downstream_manifest)
            .expect("downstream completion should remain owned");

        writer
            .flush()
            .await
            .expect("finalized Envelope should flush");
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            database.runtime().as_ref(),
            request_id,
        )
        .await
        .expect("persisted Artifact manifests should query");
        assert_eq!(artifacts.len(), 2);
        assert_eq!(
            artifacts[0].initial_manifest.artifact_kind(),
            ArtifactKindV4::DownstreamRequest
        );
        assert_eq!(
            artifacts[1].initial_manifest.artifact_kind(),
            ArtifactKindV4::UpstreamRequest
        );
        assert_eq!(writer.snapshot().finalizations_active, 0);
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn finalizer_shutdown_freezes_unresolved_capture_as_shutdown_interrupted() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-finalizer-shutdown.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let finalizer = Arc::new(EvidenceFinalizer::new(Arc::clone(&writer), 2));
        let request_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef6";
        let handle = RequestEvidenceHandle::try_new_supervised(
            Arc::clone(&writer),
            Arc::clone(&finalizer),
            start(request_id),
        )
        .expect("handle should construct");
        let fallback = artifact_manifest(request_id, ArtifactKindV4::DownstreamRequest);
        let (_completion, capture) = ArtifactCaptureHandle::pending(fallback);
        assert!(handle.record_artifact_capture(ArtifactKindV4::DownstreamRequest, capture));
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
        assert_eq!(
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );

        tokio::time::timeout(Duration::from_millis(50), finalizer.close_and_drain())
            .await
            .expect("finalizer shutdown must bound unresolved handles");
        writer
            .flush()
            .await
            .expect("shutdown manifest should flush");
        let artifacts = RequestRecordRepository::get_artifacts_by_request_id(
            database.runtime().as_ref(),
            request_id,
        )
        .await
        .expect("shutdown Artifact manifest should query");
        assert_eq!(artifacts.len(), 1);
        assert_eq!(
            artifacts[0].initial_manifest.failure_code(),
            Some(ArtifactFailureCodeV4::ShutdownInterrupted)
        );
        assert!(!finalizer.snapshot().accepting);
        assert_eq!(finalizer.snapshot().active, 0);
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn finalizer_capacity_is_bounded_and_rejection_becomes_an_evidence_gap() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-finalizer-capacity.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let finalizer = Arc::new(EvidenceFinalizer::new(Arc::clone(&writer), 1));
        let first_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef4";
        let second_id = "8f1cc9e5-12f7-45eb-a020-71a0b742fef5";
        let first = RequestEvidenceHandle::try_new_supervised(
            Arc::clone(&writer),
            Arc::clone(&finalizer),
            start(first_id),
        )
        .unwrap();
        let second = RequestEvidenceHandle::try_new_supervised(
            Arc::clone(&writer),
            Arc::clone(&finalizer),
            start(second_id),
        )
        .unwrap();
        let fallback = artifact_manifest(first_id, ArtifactKindV4::DownstreamRequest);
        let (_completion, capture) = ArtifactCaptureHandle::pending(fallback);
        assert!(first.record_artifact_capture(ArtifactKindV4::DownstreamRequest, capture));
        assert!(first.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
        assert!(second.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));

        assert_eq!(
            first
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );
        assert_eq!(
            second
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::WriterRejected
        );
        assert_eq!(finalizer.snapshot().active, 1);
        assert_eq!(finalizer.snapshot().rejected, 1);

        finalizer.close_and_drain().await;
        writer
            .flush()
            .await
            .expect("accepted finalization should flush");
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.finalizations_high_water, 1);
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::AdmissionTaskUnavailable],
            1
        );
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn request_fatal_is_persisted_once_and_terminal_or_duplicate_mutation_is_ignored() {
        let database = TestDatabase::new_sqlite_default("request-transform-fatal.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let request_id = "901cc9e5-12f7-45eb-a020-71a0b742fef9";
        let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
            .expect("handle should construct");
        let failure = transform_failure(
            TransformFailureOrigin::InternalInvariant,
            TransformPhase::RequestEncode,
            TransformSemanticUnit::RequestEnvelope,
            TransformReasonCode::TargetSerializeFailed,
            None,
        );

        assert!(
            handle
                .record_transform_diagnostics(
                    TransformSegmentV2::Request,
                    false,
                    &failure.summary,
                    Some(&failure),
                )
                .expect("fatal request evidence should be valid")
        );
        assert!(
            !handle
                .record_transform_diagnostics(
                    TransformSegmentV2::Request,
                    false,
                    &failure.summary,
                    Some(&failure),
                )
                .expect("duplicate request segment should be a no-op")
        );
        assert_eq!(
            handle
                .finish_error_async(
                    ExecutionStage::Transform,
                    ResponseVisibility::NotVisible,
                    error_facts(),
                )
                .await,
            RequestEvidenceFinish::Submitted,
        );
        assert!(
            !handle
                .record_transform_diagnostics(
                    TransformSegmentV2::Request,
                    false,
                    &failure.summary,
                    Some(&failure),
                )
                .expect("terminal mutation should be a no-op")
        );

        writer
            .flush()
            .await
            .expect("fatal RequestRecord should flush");
        let timeline =
            RequestRecordRepository::get_diagnostics_by_request_id(&database, request_id)
                .await
                .expect("fatal request diagnostics should reconstruct");
        assert_eq!(timeline.events.len(), 2);
        let DiagnosticDetailV2::TransformIssueGrouped(issue) = &timeline.events[0].detail else {
            panic!("fatal request should persist an Issue first");
        };
        assert_eq!(issue.segment, TransformSegmentV2::Request);
        assert_eq!(issue.outcome, TransformOutcomeKind::FatalError);
        assert_eq!(issue.action, TransformAction::Terminate);
        assert_eq!(
            issue.failure_origin,
            Some(TransformFailureOrigin::InternalInvariant),
        );
        assert!(matches!(
            timeline.events[1].detail,
            DiagnosticDetailV2::TransformSegmentSummarized(_)
        ));
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn non_stream_loss_segment_is_persisted_once_and_frozen_at_terminal() {
        let database = TestDatabase::new_sqlite_default("non-stream-transform-loss.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let request_id = "911cc9e5-12f7-45eb-a020-71a0b742fef9";
        let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
            .expect("handle should construct");
        let mut collector = TransformDiagnosticCollector::default();
        for (outcome, semantic_unit, reason_code) in [
            (
                TransformOutcomeKind::ControlledLossMinor,
                TransformSemanticUnit::ReasoningContent,
                TransformReasonCode::UnsupportedReasoning,
            ),
            (
                TransformOutcomeKind::ControlledLossMajor,
                TransformSemanticUnit::ToolResult,
                TransformReasonCode::DeterministicTextDowngrade,
            ),
        ] {
            collector.record(TransformDiagnosticFact {
                sequence: 0,
                phase: TransformPhase::ResponseDecode,
                semantic_unit,
                outcome,
                action: TransformAction::Drop,
                reason_code,
                safe_summary: None,
            });
        }
        let summary = collector.into_summary();

        assert!(
            handle
                .record_transform_diagnostics(
                    TransformSegmentV2::NonStreamResponse,
                    false,
                    &summary,
                    None,
                )
                .expect("non-stream response loss evidence should be valid")
        );
        assert!(
            !handle
                .record_transform_diagnostics(
                    TransformSegmentV2::NonStreamResponse,
                    false,
                    &summary,
                    None,
                )
                .expect("duplicate non-stream response segment should be a no-op")
        );
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
        assert_eq!(
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted,
        );
        assert!(
            !handle
                .record_transform_diagnostics(
                    TransformSegmentV2::NonStreamResponse,
                    false,
                    &summary,
                    None,
                )
                .expect("terminal mutation should be a no-op")
        );

        writer.flush().await.expect("RequestRecord should flush");
        let timeline =
            RequestRecordRepository::get_diagnostics_by_request_id(&database, request_id)
                .await
                .expect("non-stream response diagnostics should reconstruct");
        assert_eq!(timeline.events.len(), 3);
        let issues = timeline
            .events
            .iter()
            .filter_map(|event| match &event.detail {
                DiagnosticDetailV2::TransformIssueGrouped(issue) => Some(issue),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|issue| {
            issue.segment == TransformSegmentV2::NonStreamResponse && issue.failure_origin.is_none()
        }));
        assert!(
            issues
                .iter()
                .any(|issue| issue.outcome == TransformOutcomeKind::ControlledLossMinor)
        );
        assert!(
            issues
                .iter()
                .any(|issue| issue.outcome == TransformOutcomeKind::ControlledLossMajor)
        );
        let DiagnosticDetailV2::TransformSegmentSummarized(segment) = &timeline.events[2].detail
        else {
            panic!("non-stream response segment must end with a Summary")
        };
        assert_eq!(segment.segment, TransformSegmentV2::NonStreamResponse);
        assert_eq!(
            segment.highest_outcome,
            TransformOutcomeKind::ControlledLossMajor
        );
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn non_stream_typed_fatal_origins_reconstruct_without_payload() {
        let database = TestDatabase::new_sqlite_default("non-stream-transform-fatal.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let cases = [
            (
                "921cc9e5-12f7-45eb-a020-71a0b742fef9",
                TransformFailureOrigin::UpstreamPayload,
                TransformPhase::ResponseDecode,
                TransformReasonCode::SourceDecodeFailed,
            ),
            (
                "931cc9e5-12f7-45eb-a020-71a0b742fef9",
                TransformFailureOrigin::TargetEncoding,
                TransformPhase::ResponseEncode,
                TransformReasonCode::TargetEncodeFailed,
            ),
            (
                "941cc9e5-12f7-45eb-a020-71a0b742fef9",
                TransformFailureOrigin::InternalInvariant,
                TransformPhase::ResponseEncode,
                TransformReasonCode::TargetSerializeFailed,
            ),
        ];

        for (request_id, origin, phase, reason_code) in cases {
            let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
                .expect("handle should construct");
            let failure = transform_failure(
                origin,
                phase,
                TransformSemanticUnit::ResponseEnvelope,
                reason_code,
                None,
            );
            assert!(
                handle
                    .record_transform_diagnostics(
                        TransformSegmentV2::NonStreamResponse,
                        false,
                        &failure.summary,
                        Some(&failure),
                    )
                    .expect("typed response failure evidence should be valid")
            );
            assert_eq!(
                handle
                    .finish_error_async(
                        ExecutionStage::Transform,
                        ResponseVisibility::NotVisible,
                        error_facts(),
                    )
                    .await,
                RequestEvidenceFinish::Submitted,
            );
        }

        writer.flush().await.expect("RequestRecords should flush");
        for (request_id, expected_origin, _, _) in cases {
            let timeline =
                RequestRecordRepository::get_diagnostics_by_request_id(&database, request_id)
                    .await
                    .expect("typed response failure diagnostics should reconstruct");
            assert_eq!(timeline.events.len(), 2);
            let DiagnosticDetailV2::TransformIssueGrouped(issue) = &timeline.events[0].detail
            else {
                panic!("typed response failure must persist an Issue")
            };
            assert_eq!(issue.segment, TransformSegmentV2::NonStreamResponse);
            assert_eq!(issue.outcome, TransformOutcomeKind::FatalError);
            assert_eq!(issue.action, TransformAction::Terminate);
            assert_eq!(issue.failure_origin, Some(expected_origin));
        }
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn competing_terminal_owners_submit_exactly_once() {
        let database = TestDatabase::new_sqlite_default("request-evidence-race.sqlite").await;
        let handle = RequestEvidenceHandle::try_new(
            Arc::new(EvidenceWriter::new(database.runtime())),
            start("af1cc9e5-12f7-45eb-a020-71a0b742fefa"),
        )
        .expect("handle should construct");
        let barrier = Arc::new(Barrier::new(3));
        let success = {
            let handle = handle.clone();
            let barrier = Arc::clone(&barrier);
            tokio::spawn(async move {
                barrier.wait().await;
                handle
                    .finish_success_async(ResponseVisibility::HeadersCommitted)
                    .await
            })
        };
        let failure = {
            let handle = handle.clone();
            let barrier = Arc::clone(&barrier);
            tokio::spawn(async move {
                barrier.wait().await;
                handle
                    .finish_error_async(
                        ExecutionStage::DownstreamSend,
                        ResponseVisibility::HeadersCommitted,
                        error_facts(),
                    )
                    .await
            })
        };
        barrier.wait().await;
        let outcomes = [success.await.unwrap(), failure.await.unwrap()];
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| **outcome == RequestEvidenceFinish::Submitted)
                .count(),
            1
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| **outcome == RequestEvidenceFinish::AlreadyTerminal)
                .count(),
            1
        );
        let _ = handle.inner.writer.flush().await;
        RequestRecordRepository::get_by_request_id(
            &database,
            "af1cc9e5-12f7-45eb-a020-71a0b742fefa",
        )
        .await
        .expect("one competing terminal should persist");
        handle.inner.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn diagnostic_mutation_is_bounded_by_the_shared_terminal_freeze() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-diagnostic-terminal.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let handle = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            start("a01cc9e5-12f7-45eb-a020-71a0b742fef0"),
        )
        .expect("handle should construct");

        assert!(
            handle
                .record_diagnostic(
                    ExecutionStage::Authentication,
                    DiagnosticDetailV2::AclAllowed(AclDecisionDetailV1::default(
                        AclEffectV1::Allow,
                    )),
                )
                .expect("typed diagnostic should be valid")
        );
        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
        assert_eq!(
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );
        assert!(
            !handle
                .record_diagnostic(
                    ExecutionStage::Governance,
                    DiagnosticDetailV2::GovernanceAdmitted,
                )
                .expect("post-terminal mutation should be a no-op")
        );

        let events = handle.lock_draft().diagnostics.clone().into_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].sequence(), 1);
        assert!(events[0].occurred_after_ms() >= 0);
        assert_eq!(events[0].kind(), DiagnosticEventKindV2::AclAllowed);
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn downstream_construction_failure_persists_structured_terminal_record() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-downstream-send.sqlite").await;
        let handle = RequestEvidenceHandle::try_new(
            Arc::new(EvidenceWriter::new(database.runtime())),
            start("b01cc9e5-12f7-45eb-a020-71a0b742fef0"),
        )
        .expect("handle should construct");
        let error = ErrorFacts::try_new(
            ProxyErrorCode::DownstreamSendError,
            500,
            None,
            None,
            "The gateway could not construct the downstream response.",
        )
        .expect("downstream construction error should be valid");

        assert_eq!(
            handle
                .finish_error_async(
                    ExecutionStage::DownstreamSend,
                    ResponseVisibility::NotVisible,
                    error,
                )
                .await,
            RequestEvidenceFinish::Submitted
        );
        let _ = handle.inner.writer.flush().await;
        let row = RequestRecordRepository::get_by_request_id(
            &database,
            "b01cc9e5-12f7-45eb-a020-71a0b742fef0",
        )
        .await
        .expect("downstream construction failure should persist");
        assert_eq!(row.status, RequestRecordStatus::Error);
        assert_eq!(row.terminal_stage, ExecutionStage::DownstreamSend);
        assert_eq!(row.visibility, ResponseVisibility::NotVisible);
        assert_eq!(row.error_code.as_deref(), Some("downstream_send_error"));
        assert!(row.provider_id.is_none());
        assert!(row.upstream_request_url.is_none());
        assert!(row.total_tokens.is_none());
        assert!(row.estimated_cost_nanos.is_none());
        handle.inner.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn writer_failure_has_no_result_channel_back_into_the_terminal_owner() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-writer-failure.sqlite").await;
        let runtime = database.runtime();
        let writer = Arc::new(EvidenceWriter::new(Arc::clone(&runtime)));
        let handle = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            start("bf1cc9e5-12f7-45eb-a020-71a0b742fefb"),
        )
        .expect("handle should construct");
        runtime.close_and_drain().await;

        assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
        assert_eq!(
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted,
            "the proxy owner observes only queue acceptance, never a DB result"
        );
        writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn invalid_snapshot_is_terminal_and_never_retried() {
        let database = TestDatabase::new_sqlite_default("request-evidence-invalid.sqlite").await;
        let mut invalid = start("cf1cc9e5-12f7-45eb-a020-71a0b742fefc");
        invalid.operation = RequestOperation::Generation;
        invalid.stream_mode = RequestStreamMode::Unknown;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let handle = RequestEvidenceHandle::try_new(Arc::clone(&writer), invalid)
            .expect("handle should construct");

        assert_eq!(
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::InvalidSnapshot
        );
        assert_eq!(
            handle.finish_error(
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                error_facts(),
            ),
            RequestEvidenceFinish::AlreadyTerminal
        );
        let report = writer.close_and_drain().await;
        assert_eq!(report.gaps, 1);
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.gap_total, 1);
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::FreezeInvalid],
            1
        );
        assert_eq!(snapshot.recent_gaps.len(), 1);
        assert_eq!(
            snapshot.recent_gaps[0].error_category,
            Some(EvidenceErrorCategory::Validation)
        );
    }

    #[tokio::test]
    async fn invalid_diagnostic_envelope_becomes_a_typed_freeze_gap() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-invalid-diagnostic.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let handle = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            start("ce1cc9e5-12f7-45eb-a020-71a0b742fefc"),
        )
        .expect("handle should construct");
        assert!(
            handle
                .record_diagnostic(
                    ExecutionStage::Authentication,
                    DiagnosticDetailV2::AclAllowed(AclDecisionDetailV1::default(
                        AclEffectV1::Allow,
                    )),
                )
                .expect("typed diagnostic should be valid")
        );
        handle
            .lock_draft()
            .diagnostics
            .set_event_sequence_for_test(0, 2);

        assert_eq!(
            handle
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::InvalidSnapshot
        );
        assert_eq!(
            handle.finish_error(
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                error_facts(),
            ),
            RequestEvidenceFinish::AlreadyTerminal
        );
        let report = writer.close_and_drain().await;
        assert_eq!(report.gaps, 1);
        let snapshot = writer.snapshot();
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::FreezeInvalid],
            1
        );
        assert_eq!(
            snapshot.recent_gaps[0].error_category,
            Some(EvidenceErrorCategory::Validation)
        );
        assert!(
            RequestRecordRepository::get_by_request_id(
                &database,
                "ce1cc9e5-12f7-45eb-a020-71a0b742fefc",
            )
            .await
            .is_err(),
            "invalid diagnostics must not fabricate a fallback record"
        );
    }

    #[tokio::test]
    async fn invalid_timing_freeze_fails_without_relocking_the_draft() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-invalid-timing.sqlite").await;
        let writer = Arc::new(EvidenceWriter::new(database.runtime()));
        let handle = RequestEvidenceHandle::try_new(
            Arc::clone(&writer),
            start("df1cc9e5-12f7-45eb-a020-71a0b742fefd"),
        )
        .expect("handle should construct");
        assert!(handle.record_timing(RequestEvidenceTimingFacts {
            first_response_body_after_ms: Some(60_000),
            ..RequestEvidenceTimingFacts::default()
        }));

        assert_eq!(
            handle
                .finish_error_async(
                    ExecutionStage::DownstreamSend,
                    ResponseVisibility::NotVisible,
                    error_facts(),
                )
                .await,
            RequestEvidenceFinish::InvalidSnapshot
        );
        writer.close_and_drain().await;
        let snapshot = writer.snapshot();
        assert_eq!(snapshot.gap_total, 1);
        assert_eq!(
            snapshot.gaps_by_reason[&EvidenceGapReason::FreezeInvalid],
            1
        );
        assert_eq!(
            snapshot.recent_gaps[0].error_category,
            Some(EvidenceErrorCategory::Validation)
        );
    }

    #[tokio::test]
    async fn terminal_paths_share_bounded_admission_without_waiting_for_database() {
        let database = TestDatabase::new_sqlite(
            "request-evidence-bounded-admission.sqlite",
            1,
            DatabaseIoConfig {
                max_waiters: 1,
                queue_wait_timeout_seconds: 1,
                operation_deadline_seconds: 3,
                sqlite_busy_timeout_seconds: 1,
            },
        )
        .await;
        let runtime = database.runtime();
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let holder = {
            let runtime = Arc::clone(&runtime);
            let started = Arc::clone(&started);
            let release = Arc::clone(&release);
            tokio::spawn(async move {
                runtime
                    .run(DatabaseWorkload::Foreground, move |_connection| {
                        Box::pin(async move {
                            started.notify_one();
                            release.notified().await;
                            Ok::<(), PersistenceError>(())
                        })
                    })
                    .await
            })
        };
        started.notified().await;

        let writer = Arc::new(EvidenceWriter::with_config(
            Arc::clone(&runtime),
            EvidenceWriterConfig {
                queue_capacity: 1,
                max_admission_waiters: 1,
                admission_wait_timeout_ms: 5_000,
                max_buffered_bytes: 1024 * 1024,
                ..EvidenceWriterConfig::default()
            },
        ));
        let handles = [
            "e0000000-0000-4000-8000-000000000001",
            "e0000000-0000-4000-8000-000000000002",
            "e0000000-0000-4000-8000-000000000003",
            "e0000000-0000-4000-8000-000000000004",
        ]
        .map(|request_id| {
            RequestEvidenceHandle::try_new(Arc::clone(&writer), start(request_id))
                .expect("handle should construct")
        });
        for handle in &handles {
            assert!(handle.record_actual_response(ActualResponseMode::NonStreaming, Some(200)));
        }

        assert_eq!(
            handles[0]
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted,
            "ordinary completion returns after admission while DB remains blocked"
        );
        wait_for_writer_snapshot(&writer, |snapshot| snapshot.in_flight == 1).await;
        assert_eq!(
            handles[1]
                .finish_success_async(ResponseVisibility::HeadersCommitted)
                .await,
            RequestEvidenceFinish::Submitted
        );
        let waiting = {
            let handle = handles[2].clone();
            tokio::spawn(async move {
                handle
                    .finish_success_async(ResponseVisibility::HeadersCommitted)
                    .await
            })
        };
        wait_for_writer_snapshot(&writer, |snapshot| snapshot.admission_waiters == 1).await;

        assert_eq!(
            handles[3].finish_success(ResponseVisibility::HeadersCommitted),
            RequestEvidenceFinish::Submitted,
            "the detached Drop-compatible path must return after supervised finalization scheduling"
        );
        wait_for_writer_snapshot(&writer, |snapshot| {
            snapshot
                .gaps_by_reason
                .get(&EvidenceGapReason::AdmissionWaitersFull)
                == Some(&1)
        })
        .await;
        let saturated = writer.snapshot();
        assert_eq!(saturated.in_flight, 1);
        assert_eq!(saturated.queue_depth, 1);
        assert_eq!(saturated.admission_waiters, 1);
        assert_eq!(saturated.enqueued, 2);
        assert_eq!(
            saturated.gaps_by_reason[&EvidenceGapReason::AdmissionWaitersFull],
            1
        );
        assert!(saturated.buffered_bytes <= saturated.max_buffered_bytes);

        release.notify_one();
        holder.await.unwrap().unwrap();
        assert_eq!(waiting.await.unwrap(), RequestEvidenceFinish::Submitted);
        let report = writer.close_and_drain().await;
        assert_eq!(report.inserted, 3);
        assert_eq!(report.gaps, 1);
        let drained = writer.snapshot();
        assert_eq!(drained.queue_depth, 0);
        assert_eq!(drained.admission_waiters, 0);
        assert_eq!(drained.in_flight, 0);
        assert_eq!(drained.buffered_bytes, 0);
    }
}
