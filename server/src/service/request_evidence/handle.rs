use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use crate::schema::enum_def::{
    DownstreamProtocol, ExecutionStage, RequestOperation, RequestStreamMode, ResponseVisibility,
};

use super::{
    ApiKeySnapshot, CostSummary, ErrorFacts, EvidenceWriter, ProviderKeySnapshot, RequestRecord,
    RequestRecordId, RequestRecordInput, RequestRecordValidationError, RequestTiming,
    RequestTimingInput, TargetSnapshot, TerminalOutcome, UpstreamSnapshot, UrlSnapshot,
    UsageSummary,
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
    timing: RequestEvidenceTimingFacts,
    usage_summary: Option<UsageSummary>,
    cost_summary: Option<CostSummary>,
}

struct RequestEvidenceInner {
    terminal: AtomicBool,
    draft: Mutex<RequestEvidenceDraft>,
    writer: Arc<EvidenceWriter>,
}

/// Authenticated request-scoped evidence with one terminal freeze/submit edge.
///
/// Clones share the same typed draft and atomic terminal latch. `Drop` performs
/// no I/O; owned proxy cleanup paths must explicitly call one `finish_*` method.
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
    pub(crate) fn try_new(
        writer: Arc<EvidenceWriter>,
        start: RequestEvidenceStart,
    ) -> Result<Self, RequestRecordValidationError> {
        let request_id = RequestRecordId::parse(start.request_id)?;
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
                    timing: RequestEvidenceTimingFacts::default(),
                    usage_summary: None,
                    cost_summary: None,
                }),
                writer,
            }),
        })
    }

    pub(crate) fn request_id(&self) -> String {
        self.lock_draft().request_id.as_str().to_string()
    }

    pub(crate) fn is_terminal(&self) -> bool {
        self.inner.terminal.load(Ordering::Acquire)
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

    pub(crate) fn finish_success(&self, visibility: ResponseVisibility) -> RequestEvidenceFinish {
        self.finish(TerminalOutcome::success(visibility))
    }

    pub(crate) fn finish_error(
        &self,
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> RequestEvidenceFinish {
        match TerminalOutcome::error(stage, visibility, error) {
            Ok(outcome) => self.finish(outcome),
            Err(error) => self.invalid_terminal_outcome(error),
        }
    }

    pub(crate) fn finish_cancelled(
        &self,
        stage: ExecutionStage,
        visibility: ResponseVisibility,
        error: ErrorFacts,
    ) -> RequestEvidenceFinish {
        match TerminalOutcome::cancelled(stage, visibility, error) {
            Ok(outcome) => self.finish(outcome),
            Err(error) => self.invalid_terminal_outcome(error),
        }
    }

    fn finish(&self, outcome: TerminalOutcome) -> RequestEvidenceFinish {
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
            return RequestEvidenceFinish::AlreadyTerminal;
        }

        let draft = self.lock_draft().clone();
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
            Err(error) => return self.invalid_snapshot(error),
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
            outcome,
            timing,
            usage_summary: draft.usage_summary,
            cost_summary: draft.cost_summary,
        };

        match RequestRecord::try_new(input) {
            Ok(record) => {
                if self.inner.writer.submit(record) {
                    RequestEvidenceFinish::Submitted
                } else {
                    RequestEvidenceFinish::WriterRejected
                }
            }
            Err(error) => self.invalid_snapshot(error),
        }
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
        self.invalid_snapshot(error)
    }

    fn invalid_snapshot(&self, error: RequestRecordValidationError) -> RequestEvidenceFinish {
        crate::error_event!(
            "persistence.request_record_freeze_failed",
            request_id = self.request_id(),
            field = error.field,
            reason = error.reason,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        database::{TestDatabase, request_record::RequestRecordRepository},
        schema::enum_def::{ProxyErrorCode, RequestRecordStatus},
        service::request_evidence::normalize_url,
    };
    use tokio::sync::Barrier;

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

    #[tokio::test]
    async fn authenticated_handle_freezes_and_submits_one_terminal_record() {
        let database = TestDatabase::new_sqlite_default("request-evidence-handle.sqlite").await;
        let handle = RequestEvidenceHandle::try_new(
            Arc::new(EvidenceWriter::new(database.runtime())),
            start("9f1cc9e5-12f7-45eb-a020-71a0b742fef9"),
        )
        .expect("handle should construct");

        assert_eq!(
            handle.finish_success(ResponseVisibility::HeadersCommitted),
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
        handle.inner.writer.flush().await;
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
                handle.finish_success(ResponseVisibility::HeadersCommitted)
            })
        };
        let failure = {
            let handle = handle.clone();
            let barrier = Arc::clone(&barrier);
            tokio::spawn(async move {
                barrier.wait().await;
                handle.finish_error(
                    ExecutionStage::DownstreamSend,
                    ResponseVisibility::HeadersCommitted,
                    error_facts(),
                )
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
        handle.inner.writer.flush().await;
        RequestRecordRepository::get_by_request_id(
            &database,
            "af1cc9e5-12f7-45eb-a020-71a0b742fefa",
        )
        .await
        .expect("one competing terminal should persist");
        handle.inner.writer.close_and_drain().await;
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
            handle.finish_error(
                ExecutionStage::DownstreamSend,
                ResponseVisibility::NotVisible,
                error,
            ),
            RequestEvidenceFinish::Submitted
        );
        handle.inner.writer.flush().await;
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

        assert_eq!(
            handle.finish_success(ResponseVisibility::HeadersCommitted),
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
        let handle = RequestEvidenceHandle::try_new(
            Arc::new(EvidenceWriter::new(database.runtime())),
            invalid,
        )
        .expect("handle should construct");

        assert_eq!(
            handle.finish_success(ResponseVisibility::HeadersCommitted),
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
        handle.inner.writer.close_and_drain().await;
    }

    #[tokio::test]
    async fn invalid_timing_freeze_fails_without_relocking_the_draft() {
        let database =
            TestDatabase::new_sqlite_default("request-evidence-invalid-timing.sqlite").await;
        let handle = RequestEvidenceHandle::try_new(
            Arc::new(EvidenceWriter::new(database.runtime())),
            start("df1cc9e5-12f7-45eb-a020-71a0b742fefd"),
        )
        .expect("handle should construct");
        assert!(handle.record_timing(RequestEvidenceTimingFacts {
            first_response_body_after_ms: Some(60_000),
            ..RequestEvidenceTimingFacts::default()
        }));

        assert_eq!(
            handle.finish_error(
                ExecutionStage::DownstreamSend,
                ResponseVisibility::NotVisible,
                error_facts(),
            ),
            RequestEvidenceFinish::InvalidSnapshot
        );
        handle.inner.writer.close_and_drain().await;
    }
}
