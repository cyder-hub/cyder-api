//! A durable read barrier followed by observable server-side body consumption.
//! No Secret, body bytes, headers or free-form errors enter the audit record.

use std::{
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
};

use axum::{
    body::{Body, BodyDataStream, Bytes, HttpBody},
    response::Response,
};
use cyder_domain::operation_audit::{
    AuditSummary, OperationKind, OperationLinks, OperationPhase, OperationResult, OperationTarget,
};
use futures::Stream;

use super::{
    OperationAuditService, OperationAuditServiceError, OperationProgress, VerifiedOperationActor,
};

pub(crate) struct SensitiveAccess<T> {
    pub(crate) value: T,
    pub(crate) guard: SensitiveAccessGuard,
}

/// An unconsumed response, including HEAD, is cancelled. Completion means that
/// the server yielded all response bytes; it never proves delivery or reading.
pub(crate) struct SensitiveAccessGuard {
    service: Arc<OperationAuditService>,
    progress: Option<OperationProgress>,
}

impl OperationAuditService {
    pub(crate) async fn start_sensitive_access(
        self: &Arc<Self>,
        actor: &VerifiedOperationActor,
        kind: OperationKind,
        target: OperationTarget,
        revision: Option<i64>,
        links: OperationLinks,
    ) -> Result<SensitiveAccessGuard, OperationAuditServiceError> {
        let operation = self.prepare(
            actor,
            kind,
            target,
            AuditSummary::Access {},
            revision,
            links,
        )?;
        let progress = self.begin(operation, OperationPhase::ReadStarted).await?;
        actor.mark_command_started();
        Ok(SensitiveAccessGuard {
            service: Arc::clone(self),
            progress: Some(progress),
        })
    }
}

impl SensitiveAccessGuard {
    #[cfg(test)]
    pub(super) fn operation_id(&self) -> cyder_domain::operation_audit::OperationId {
        self.progress.as_ref().unwrap().operation().id()
    }
    pub(crate) fn protect(self, response: Response) -> Response {
        self.protect_inner(response, None)
    }

    pub(crate) fn protect_verified(
        self,
        response: Response,
        verified: Arc<AtomicBool>,
    ) -> Response {
        self.protect_inner(response, Some(verified))
    }

    fn protect_inner(self, response: Response, verified: Option<Arc<AtomicBool>>) -> Response {
        let (parts, body) = response.into_parts();
        let expected = body.size_hint().exact().or_else(|| {
            parts
                .headers
                .get(axum::http::header::CONTENT_LENGTH)?
                .to_str()
                .ok()?
                .parse()
                .ok()
        });
        Response::from_parts(
            parts,
            Body::from_stream(AuditedStream {
                inner: body.into_data_stream(),
                guard: Some(self),
                expected,
                emitted: 0,
                verified,
            }),
        )
    }

    pub(crate) async fn interrupt(mut self, result: OperationResult) {
        if let Some(progress) = self.progress.take() {
            append(
                &self.service,
                progress,
                OperationPhase::ReadInterrupted,
                result,
            )
            .await;
        }
    }

    fn finish(mut self, phase: OperationPhase, result: OperationResult) {
        if let Some(progress) = self.progress.take() {
            let service = Arc::clone(&self.service);
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    append(&service, progress, phase, result).await;
                });
            }
        }
    }
}

impl Drop for SensitiveAccessGuard {
    fn drop(&mut self) {
        if let Some(progress) = self.progress.take() {
            let service = Arc::clone(&self.service);
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn(async move {
                    append(
                        &service,
                        progress,
                        OperationPhase::ReadInterrupted,
                        OperationResult::Cancelled,
                    )
                    .await;
                });
            }
        }
    }
}

async fn append(
    service: &OperationAuditService,
    progress: OperationProgress,
    phase: OperationPhase,
    result: OperationResult,
) {
    if service
        .append_known(&progress, phase, result, None)
        .await
        .is_err()
    {
        crate::warn_event!(
            "operation_audit.sensitive_result_append_failed",
            operation_id = progress.operation().id().get()
        );
    }
}

struct AuditedStream {
    inner: BodyDataStream,
    guard: Option<SensitiveAccessGuard>,
    expected: Option<u64>,
    emitted: u64,
    verified: Option<Arc<AtomicBool>>,
}

impl Stream for AuditedStream {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        let result = Pin::new(&mut this.inner).poll_next(cx);
        let verified = this
            .verified
            .as_ref()
            .is_none_or(|proof| proof.load(Ordering::Acquire));
        let outcome = match &result {
            Poll::Ready(Some(Ok(bytes))) => {
                this.emitted = this.emitted.saturating_add(bytes.len() as u64);
                (this.expected == Some(this.emitted) && this.emitted > 0 && verified)
                    .then_some((OperationPhase::ReadCompleted, OperationResult::Completed))
            }
            Poll::Ready(Some(Err(_))) => Some((
                OperationPhase::ReadInterrupted,
                OperationResult::TransportFailed,
            )),
            Poll::Ready(None)
                if !verified
                    || this
                        .expected
                        .is_some_and(|expected| this.emitted != expected) =>
            {
                Some((
                    OperationPhase::ReadInterrupted,
                    OperationResult::TransportFailed,
                ))
            }
            Poll::Ready(None) => Some((OperationPhase::ReadCompleted, OperationResult::Completed)),
            Poll::Pending => None,
        };
        if let Some((phase, result)) = outcome {
            if let Some(guard) = this.guard.take() {
                guard.finish(phase, result);
            }
        }
        result
    }
}
