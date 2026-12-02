use super::*;
use cyder_domain::enums::DownstreamProtocol;
use cyder_transform::sensitive_content::restore_response_json;

/// Owned by the existing transport future/worker. Every early return, panic or
/// future abort releases request-local secret state without a cleanup task.
pub(crate) struct SensitiveContentReleaseGuard(pub(crate) Option<Arc<RequestSensitiveContent>>);
impl Drop for SensitiveContentReleaseGuard {
    fn drop(&mut self) {
        if let Some(context) = &self.0 {
            context.release();
        }
    }
}
impl RequestSensitiveContent {
    pub(super) fn take_response_mapping(
        &self,
    ) -> Result<Option<(Arc<RestoreMap>, JsonOutputMode)>, ProxyError> {
        let mut state = self.state.lock().map_err(|_| processing_error())?;
        if state.released {
            return Err(processing_error());
        }
        let status = self
            .evaluation
            .read(|facts| facts.status)
            .map_err(|_| processing_error())?;
        if state.mappings.is_none()
            && !matches!(
                status,
                EvaluationStatus::Disabled | EvaluationStatus::ProviderExcluded
            )
        {
            return Err(processing_error());
        }
        state.snapshot = None;
        state.released = true;
        Ok(state.mappings.take().map(|map| (map, state.mode)))
    }
    pub(crate) async fn restore_body(
        self: &Arc<Self>,
        service: &SensitiveContentService,
        body: Bytes,
        protocol: DownstreamProtocol,
        limit: usize,
        cancel: &ProxyCancellationContext,
        visibility: ResponseVisibility,
    ) -> Result<Bytes, ProxyError> {
        let restoration = self.take_response_mapping()?;
        let Some((mapping, mode)) = restoration else {
            return Ok(body);
        };
        if mapping.is_empty() && mode == JsonOutputMode::Plain {
            return Ok(body);
        }
        let input = body.clone();
        let request_cancel = cancel.clone();
        let result = service
            .run_cpu(move |token| {
                Ok(restore_response_json(
                    protocol,
                    &input,
                    &mapping,
                    mode,
                    TextLimits {
                        max_input_bytes: limit,
                        max_output_bytes: limit,
                    },
                    || token.is_cancelled() || request_cancel.is_cancelled(),
                ))
            })
            .await;
        match result {
            Ok(Ok(restored)) => {
                self.add_restorations(restored.restorations)?;
                Ok(restored.body.map_or(body, |text| {
                    Bytes::copy_from_slice(text.expose().as_bytes())
                }))
            }
            Ok(Err(error)) => Err(self.response_text_failure(error, cancel, visibility)),
            Err(error) => Err(self.response_service_failure(error, cancel, visibility)),
        }
    }
    pub(crate) fn add_restorations(&self, count: u64) -> Result<(), ProxyError> {
        self.evaluation
            .update(|evaluation| {
                evaluation.restorations = evaluation
                    .restorations
                    .checked_add(count)
                    .ok_or_else(processing_error)?;
                Ok(())
            })
            .map_err(|_| processing_error())?
    }
    pub(crate) fn response_text_failure(
        &self,
        error: TextProtectionFailure,
        cancel: &ProxyCancellationContext,
        visibility: ResponseVisibility,
    ) -> ProxyError {
        let (code, reason) = match error.error {
            TextProtectionError::Core(ProcessingError::Cancelled) => {
                return self.response_cancelled(cancel, visibility);
            }
            TextProtectionError::Core(ProcessingError::LimitExceeded(_))
            | TextProtectionError::Access(TextAccessError::JsonDepth) => (
                ProxyErrorCode::SensitiveContentLimitExceeded,
                FailureReason::LimitExceeded,
            ),
            TextProtectionError::Access(_) => (
                ProxyErrorCode::UpstreamResponseError,
                FailureReason::ProcessingFailed,
            ),
            _ => (
                ProxyErrorCode::SensitiveContentProcessingFailed,
                FailureReason::ProcessingFailed,
            ),
        };
        self.response_failed(code, reason, visibility)
    }
    pub(crate) fn response_service_failure(
        &self,
        error: SensitiveContentError,
        cancel: &ProxyCancellationContext,
        visibility: ResponseVisibility,
    ) -> ProxyError {
        let (code, reason) = match error {
            SensitiveContentError::Cancelled => return self.response_cancelled(cancel, visibility),
            SensitiveContentError::Busy => {
                (ProxyErrorCode::SensitiveContentBusy, FailureReason::Busy)
            }
            SensitiveContentError::Unavailable => (
                ProxyErrorCode::SensitiveContentPolicyUnavailable,
                FailureReason::PolicyUnavailable,
            ),
            _ => (
                ProxyErrorCode::SensitiveContentProcessingFailed,
                FailureReason::ProcessingFailed,
            ),
        };
        self.response_failed(code, reason, visibility)
    }
    fn response_cancelled(
        &self,
        cancel: &ProxyCancellationContext,
        visibility: ResponseVisibility,
    ) -> ProxyError {
        let _ = self.evaluation.update(|evaluation| {
            evaluation.status = EvaluationStatus::Cancelled;
            evaluation.failure_reason = None;
        });
        self.release();
        cancel.cancellation_error_now(ExecutionStage::UpstreamResponse, visibility)
    }
    pub(crate) fn response_failed(
        &self,
        code: ProxyErrorCode,
        reason: FailureReason,
        visibility: ResponseVisibility,
    ) -> ProxyError {
        let _ = self.evaluation.update(|evaluation| {
            evaluation.status = EvaluationStatus::Failed;
            evaluation.failure_reason = Some(reason);
        });
        self.release();
        ProxyError::gateway(
            code,
            ExecutionStage::UpstreamResponse,
            visibility,
            None,
            "Sensitive content response restoration failed.",
        )
    }
}
