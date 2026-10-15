//! Conversation-only final-body boundary. Runtime maps and compiled snapshots
//! are request-owned; the separate closed evaluation can later be sealed by
//! the existing Evidence finalizer without retaining any secret-bearing state.
use crate::{
    proxy::{
        ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility,
        cancellation::ProxyCancellationContext,
    },
    service::sensitive_content::{PolicySnapshot, SensitiveContentError, SensitiveContentService},
};
use bytes::Bytes;
#[cfg(test)]
use cyder_domain::request_evidence::RequestRecordId;
use cyder_domain::{
    channel::ChannelApiIdentity,
    enums::DownstreamProtocol,
    sensitive_content::{
        EvaluationStatus, FailureReason, ProcessingError, ProtectionStats, RestoreMap, TextLimits,
    },
};
use cyder_transform::sensitive_content::{
    JsonOutputMode, TextAccessError, TextProtectionError, TextProtectionFailure, json_output_mode,
    protect_request,
};
use serde_json::Value;
use std::{
    io::{self, Write},
    sync::{Arc, Mutex},
};
use zeroize::{Zeroize, Zeroizing};

pub(crate) struct RequestSensitiveContent {
    state: Mutex<SecretState>,
    pub(crate) evaluation: Arc<crate::service::request_evidence::SensitiveEvaluation>,
}
struct SecretState {
    snapshot: Option<Arc<PolicySnapshot>>,
    mappings: Option<Arc<RestoreMap>>,
    mode: JsonOutputMode,
    released: bool,
}
impl std::fmt::Debug for RequestSensitiveContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RequestSensitiveContent")
            .finish_non_exhaustive()
    }
}
impl RequestSensitiveContent {
    #[cfg(test)]
    pub(crate) fn new(request_id: RequestRecordId, user_id: i64, provider_id: i64) -> Arc<Self> {
        Self::from_evaluation(
            Arc::new(crate::service::request_evidence::SensitiveEvaluation::new(
                request_id,
                user_id,
                cyder_domain::enums::RequestOperation::Conversation,
            )),
            provider_id,
        )
        .unwrap()
    }
    pub(crate) fn from_evaluation(
        evaluation: Arc<crate::service::request_evidence::SensitiveEvaluation>,
        provider_id: i64,
    ) -> Result<Arc<Self>, ProxyError> {
        let bound = evaluation
            .update(|facts| {
                if provider_id <= 0
                    || facts.status == EvaluationStatus::NotApplicable
                    || facts.provider_id.is_some_and(|id| id != provider_id)
                {
                    return false;
                }
                facts.provider_id = Some(provider_id);
                true
            })
            .map_err(|_| processing_error())?;
        if !bound {
            return Err(processing_error());
        }
        Ok(Arc::new(Self {
            state: Mutex::new(SecretState {
                snapshot: None,
                mappings: None,
                mode: JsonOutputMode::Plain,
                released: false,
            }),
            evaluation,
        }))
    }
    pub(crate) async fn freeze(
        &self,
        service: &SensitiveContentService,
        cancel: &ProxyCancellationContext,
    ) -> Result<(), ProxyError> {
        let (user_id, provider_id) = self
            .evaluation
            .read(|facts| (facts.user_id, facts.provider_id))
            .map_err(|_| processing_error())?;
        let provider_id = provider_id.ok_or_else(processing_error)?;
        let snapshot = match service.get_snapshot(user_id).await {
            Ok(snapshot) => snapshot,
            Err(error) => return Err(self.service_failure(error, cancel)),
        };
        if snapshot.user_id != user_id {
            return Err(self.service_failure(SensitiveContentError::Unavailable, cancel));
        }
        let status = if !snapshot.compiled.policy().is_enabled() {
            EvaluationStatus::Disabled
        } else if snapshot.compiled.policy().excludes(provider_id) {
            EvaluationStatus::ProviderExcluded
        } else {
            EvaluationStatus::NotEvaluated
        };
        self.evaluation
            .update(|evaluation| {
                evaluation.policy_revision = Some(snapshot.revision);
                evaluation.status = status;
            })
            .map_err(|_| processing_error())?;
        self.state.lock().map_err(|_| processing_error())?.snapshot = Some(snapshot);
        Ok(())
    }
    pub(crate) async fn protect_body(
        self: &Arc<Self>,
        service: &SensitiveContentService,
        body: Value,
        channel_api: ChannelApiIdentity,
        downstream_protocol: DownstreamProtocol,
        max_bytes: usize,
        cancel: &ProxyCancellationContext,
    ) -> Result<Bytes, ProxyError> {
        let body = PrivateJson(body);
        let snapshot = self
            .state
            .lock()
            .map_err(|_| processing_error())?
            .snapshot
            .clone()
            .ok_or_else(processing_error)?;
        let bypass = self
            .evaluation
            .read(|evaluation| {
                matches!(
                    evaluation.status,
                    EvaluationStatus::Disabled | EvaluationStatus::ProviderExcluded
                )
            })
            .map_err(|_| processing_error())?;
        if bypass {
            // Keep the legacy serializer and behavior for disabled/excluded
            // policies; neither a matcher nor a blocking job is admitted.
            return serde_json::to_vec(&body.0)
                .map(Bytes::from)
                .map_err(|_| processing_error());
        }
        let protocol = channel_api
            .definition()
            .map_err(|_| processing_error())?
            .request_contract
            .wire_protocol();
        let context = Arc::clone(self);
        let request_cancel = cancel.clone();
        let result = service
            .run_cpu(move |token| {
                let cancelled = || token.is_cancelled() || request_cancel.is_cancelled();
                let mut body = body;
                let mode = json_output_mode(protocol, &body.0);
                let protected = match protect_request(
                    protocol,
                    &mut body.0,
                    &snapshot.compiled,
                    TextLimits {
                        max_input_bytes: max_bytes,
                        max_output_bytes: max_bytes,
                    },
                    cancelled,
                ) {
                    Ok(result) => result,
                    Err(failure) => return Ok(Err(context.text_failure(failure, &request_cancel))),
                };
                // Record observed matches before a later serialization/cancellation
                // failure can discard the request-owned replacement map.
                context.record(EvaluationStatus::Evaluated, protected.stats.clone(), None)?;
                // Recheck the final borrowed tree after substitution, before
                // serialization, capture, or dispatch. No protocol controls are
                // rewritten here and no payload or validation detail is logged.
                if cyder_transform::validate_final_generation_request_for_downstream(
                    &body.0,
                    downstream_protocol,
                    protocol,
                    &channel_api,
                )
                .is_err()
                {
                    return Ok(Err(context.processing_failure(
                        ProcessingError::Internal,
                        protected.stats,
                        &request_cancel,
                    )));
                }
                let bytes = match serialize_bounded(&body.0, max_bytes, &cancelled) {
                    Ok(bytes) => bytes,
                    Err(error) => {
                        return Ok(Err(context.processing_failure(
                            error,
                            protected.stats,
                            &request_cancel,
                        )));
                    }
                };
                let mut state = match context.state.lock() {
                    Ok(state) => state,
                    Err(_) => return Ok(Err(processing_error())),
                };
                if state.released || cancelled() {
                    return Err(SensitiveContentError::Cancelled);
                }
                state.mappings = Some(Arc::new(protected.restore_map));
                state.mode = mode;
                drop(state);
                Ok(Ok(bytes))
            })
            .await;
        match result {
            Ok(result) => result,
            Err(error) => Err(self.service_failure(error, cancel)),
        }
    }
    fn text_failure(
        &self,
        failure: TextProtectionFailure,
        cancel: &ProxyCancellationContext,
    ) -> ProxyError {
        match failure.error {
            TextProtectionError::Core(error) => {
                self.processing_failure(error, failure.stats, cancel)
            }
            TextProtectionError::Access(error) => {
                let reason = if error == TextAccessError::JsonDepth {
                    FailureReason::LimitExceeded
                } else {
                    FailureReason::ProcessingFailed
                };
                let _ = self.record(EvaluationStatus::Failed, failure.stats, Some(reason));
                self.release();
                gateway(
                    if error == TextAccessError::JsonDepth {
                        ProxyErrorCode::SensitiveContentLimitExceeded
                    } else {
                        ProxyErrorCode::InvalidRequestError
                    },
                    "A supported sensitive content field has invalid JSON or structure.",
                )
            }
        }
    }
    fn processing_failure(
        &self,
        error: ProcessingError,
        stats: ProtectionStats,
        cancel: &ProxyCancellationContext,
    ) -> ProxyError {
        let status = if error == ProcessingError::Blocked {
            EvaluationStatus::Blocked
        } else if error == ProcessingError::Cancelled {
            EvaluationStatus::Cancelled
        } else {
            EvaluationStatus::Failed
        };
        let _ = self.record(status, stats, error.failure_reason());
        self.release();
        match error {
            ProcessingError::Blocked => gateway(
                ProxyErrorCode::SensitiveContentBlocked,
                "Sensitive content policy blocked the final request.",
            ),
            ProcessingError::RuleConflict => gateway(
                ProxyErrorCode::SensitiveContentRuleConflict,
                "Sensitive content rules have crossing matches.",
            ),
            ProcessingError::ReplacementCollision => gateway(
                ProxyErrorCode::SensitiveContentReplacementCollision,
                "Sensitive content mappings have ambiguous targets.",
            ),
            ProcessingError::LimitExceeded(_) => gateway(
                ProxyErrorCode::SensitiveContentLimitExceeded,
                "Sensitive content request processing exceeded a fixed budget.",
            ),
            ProcessingError::Cancelled => cancel.cancellation_error_now(
                ExecutionStage::Materialize,
                ResponseVisibility::NotVisible,
            ),
            ProcessingError::MatcherUnavailable | ProcessingError::Internal => processing_error(),
        }
    }
    fn service_failure(
        &self,
        error: SensitiveContentError,
        cancel: &ProxyCancellationContext,
    ) -> ProxyError {
        let (status, reason, code) = match error {
            SensitiveContentError::Busy => (
                EvaluationStatus::Failed,
                Some(FailureReason::Busy),
                ProxyErrorCode::SensitiveContentBusy,
            ),
            SensitiveContentError::Cancelled => (
                EvaluationStatus::Cancelled,
                None,
                ProxyErrorCode::ClientCancelledError,
            ),
            SensitiveContentError::Unavailable => (
                EvaluationStatus::Failed,
                Some(FailureReason::PolicyUnavailable),
                ProxyErrorCode::SensitiveContentPolicyUnavailable,
            ),
            _ => (
                EvaluationStatus::Failed,
                Some(FailureReason::ProcessingFailed),
                ProxyErrorCode::SensitiveContentProcessingFailed,
            ),
        };
        // A service failure is not a new scan. Preserve any real observations
        // already recorded by the matcher, including on cancellation.
        let _ = self.evaluation.update(|evaluation| {
            evaluation.status = status;
            evaluation.failure_reason = reason;
        });
        self.release();
        if status == EvaluationStatus::Cancelled {
            cancel
                .cancellation_error_now(ExecutionStage::Materialize, ResponseVisibility::NotVisible)
        } else {
            gateway(
                code,
                "Sensitive content request preparation is unavailable.",
            )
        }
    }
    fn record(
        &self,
        status: EvaluationStatus,
        stats: ProtectionStats,
        reason: Option<FailureReason>,
    ) -> Result<(), SensitiveContentError> {
        self.evaluation
            .update(|evaluation| {
                evaluation.status = status;
                evaluation.candidates = stats.candidates;
                evaluation.replacements = stats.replacements;
                evaluation.mappings = stats.mappings;
                evaluation.rules = stats.rules;
                evaluation.failure_reason = reason;
            })
            .map_err(|_| SensitiveContentError::ProcessingFailed)?;
        Ok(())
    }
    pub(crate) fn release(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.released = true;
        state.mappings = None;
        state.snapshot = None;
    }
    #[cfg(test)]
    pub(crate) fn restoration(
        &self,
    ) -> Result<Option<(Arc<RestoreMap>, JsonOutputMode)>, ProxyError> {
        let state = self.state.lock().map_err(|_| processing_error())?;
        Ok(state
            .mappings
            .as_ref()
            .map(|mappings| (Arc::clone(mappings), state.mode)))
    }
}

mod response;
pub(crate) use response::SensitiveContentReleaseGuard;
mod stream;
pub(crate) use stream::{RestoredEvents, SensitiveContentStreamRestoration};
fn gateway(code: ProxyErrorCode, message: &'static str) -> ProxyError {
    ProxyError::gateway(
        code,
        ExecutionStage::Materialize,
        ResponseVisibility::NotVisible,
        None,
        message,
    )
}
fn processing_error() -> ProxyError {
    gateway(
        ProxyErrorCode::SensitiveContentProcessingFailed,
        "Sensitive content request preparation failed.",
    )
}
pub(crate) fn missing_user_error() -> ProxyError {
    gateway(
        ProxyErrorCode::SensitiveContentPolicyUnavailable,
        "Authenticated consumption User is unavailable.",
    )
}

struct PrivateJson(Value);
impl Drop for PrivateJson {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
fn wipe(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(values) => values.iter_mut().for_each(wipe),
        Value::Object(map) => {
            for (mut key, mut value) in std::mem::take(map) {
                key.zeroize();
                wipe(&mut value);
            }
        }
        _ => {}
    }
}
fn serialize_bounded(
    value: &Value,
    limit: usize,
    cancel: &dyn Fn() -> bool,
) -> Result<Bytes, ProcessingError> {
    struct Count<'a> {
        bytes: usize,
        limit: usize,
        cancel: &'a dyn Fn() -> bool,
    }
    impl Write for Count<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if (self.cancel)() {
                return Err(io::Error::other("cancelled"));
            }
            self.bytes = self
                .bytes
                .checked_add(bytes.len())
                .filter(|n| *n <= self.limit)
                .ok_or_else(|| io::Error::other("request bound"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count {
        bytes: 0,
        limit,
        cancel,
    };
    serde_json::to_writer(&mut count, value).map_err(|_| {
        if cancel() {
            ProcessingError::Cancelled
        } else {
            ProcessingError::LimitExceeded(cyder_domain::sensitive_content::BudgetKind::OutputBytes)
        }
    })?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(count.bytes));
    serde_json::to_writer(&mut *bytes, value).map_err(|_| ProcessingError::Internal)?;
    if cancel() {
        return Err(ProcessingError::Cancelled);
    }
    Ok(Bytes::from(std::mem::take(&mut *bytes)))
}

#[cfg(test)]
mod tests;
