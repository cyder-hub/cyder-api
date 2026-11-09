use cyder_domain::request_evidence::{RequestRecordId, RequestRecordValidationError};
use std::{fmt, future::Future, pin::Pin};

use bytes::Bytes;
use thiserror::Error;

use super::{
    ArtifactCaptureHandle, ArtifactContentEncoding, ArtifactContentType, ArtifactFailureCode,
    ArtifactKind, ArtifactPartialReason, ArtifactPlaintextReservation, FailedArtifactManifestInput,
};

pub(crate) struct ArtifactCaptureRequest {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKind,
    content_type: ArtifactContentType,
    content_encoding: ArtifactContentEncoding,
    body: Bytes,
    original_size_bytes: i64,
    captured_at: i64,
}

impl ArtifactCaptureRequest {
    pub(crate) fn try_new(
        request_id: impl Into<String>,
        artifact_kind: ArtifactKind,
        content_type: ArtifactContentType,
        content_encoding: ArtifactContentEncoding,
        body: Bytes,
        captured_at: i64,
    ) -> Result<Self, ArtifactCaptureRequestValidationError> {
        let request_id = RequestRecordId::parse(request_id)
            .map_err(ArtifactCaptureRequestValidationError::RequestId)?;
        let original_size_bytes = i64::try_from(body.len())
            .map_err(|_| ArtifactCaptureRequestValidationError::BodySizeOverflow)?;
        if captured_at < 0 {
            return Err(ArtifactCaptureRequestValidationError::CapturedAtInvalid);
        }
        if artifact_kind.is_response() && content_encoding != ArtifactContentEncoding::Identity {
            return Err(ArtifactCaptureRequestValidationError::ResponseContentEncodingInvalid);
        }
        Ok(Self {
            request_id,
            artifact_kind,
            content_type,
            content_encoding,
            body,
            original_size_bytes,
            captured_at,
        })
    }

    #[cfg(test)]
    pub(crate) fn body(&self) -> &Bytes {
        &self.body
    }

    #[cfg(test)]
    pub(crate) const fn original_size_bytes(&self) -> i64 {
        self.original_size_bytes
    }

    pub(crate) fn into_parts(self) -> ArtifactCaptureRequestParts {
        ArtifactCaptureRequestParts {
            request_id: self.request_id,
            artifact_kind: self.artifact_kind,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            body: self.body,
            original_size_bytes: self.original_size_bytes,
            captured_at: self.captured_at,
        }
    }
}

pub(crate) struct ArtifactCaptureRequestParts {
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKind,
    pub(crate) content_type: ArtifactContentType,
    pub(crate) content_encoding: ArtifactContentEncoding,
    pub(crate) body: Bytes,
    pub(crate) original_size_bytes: i64,
    pub(crate) captured_at: i64,
}

pub(crate) struct ArtifactStreamCaptureRequest {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKind,
    content_type: ArtifactContentType,
    content_encoding: ArtifactContentEncoding,
    captured_at: i64,
}

impl ArtifactStreamCaptureRequest {
    pub(crate) fn try_new(
        request_id: impl Into<String>,
        artifact_kind: ArtifactKind,
        content_type: ArtifactContentType,
        content_encoding: ArtifactContentEncoding,
        captured_at: i64,
    ) -> Result<Self, ArtifactCaptureRequestValidationError> {
        let request_id = RequestRecordId::parse(request_id)
            .map_err(ArtifactCaptureRequestValidationError::RequestId)?;
        if !artifact_kind.is_response() {
            return Err(ArtifactCaptureRequestValidationError::StreamKindInvalid);
        }
        if captured_at < 0 {
            return Err(ArtifactCaptureRequestValidationError::CapturedAtInvalid);
        }
        if content_encoding != ArtifactContentEncoding::Identity {
            return Err(ArtifactCaptureRequestValidationError::ResponseContentEncodingInvalid);
        }
        Ok(Self {
            request_id,
            artifact_kind,
            content_type,
            content_encoding,
            captured_at,
        })
    }

    pub(crate) fn into_parts(self) -> ArtifactStreamCaptureRequestParts {
        ArtifactStreamCaptureRequestParts {
            request_id: self.request_id,
            artifact_kind: self.artifact_kind,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            captured_at: self.captured_at,
        }
    }
}

impl fmt::Debug for ArtifactStreamCaptureRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactStreamCaptureRequest")
            .field("artifact_kind", &self.artifact_kind)
            .field("content_type", &self.content_type)
            .field("content_encoding", &self.content_encoding)
            .field("captured_at", &self.captured_at)
            .finish_non_exhaustive()
    }
}

pub(crate) struct ArtifactStreamCaptureRequestParts {
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKind,
    pub(crate) content_type: ArtifactContentType,
    pub(crate) content_encoding: ArtifactContentEncoding,
    pub(crate) captured_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactStreamFinalOutcome {
    Complete,
    Partial(ArtifactPartialReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactStreamAppendError {
    partial_reason: ArtifactPartialReason,
    failure_code: ArtifactFailureCode,
}

impl ArtifactStreamAppendError {
    pub(crate) const fn new(
        partial_reason: ArtifactPartialReason,
        failure_code: ArtifactFailureCode,
    ) -> Self {
        Self {
            partial_reason,
            failure_code,
        }
    }

    pub(crate) const fn partial_reason(self) -> ArtifactPartialReason {
        self.partial_reason
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const fn failure_code(self) -> ArtifactFailureCode {
        self.failure_code
    }
}

pub(super) trait ArtifactStreamSessionBackend: Send {
    fn try_append(&mut self, batch: Bytes) -> Result<(), ArtifactStreamAppendError>;

    fn append_when_available(
        &mut self,
        batch: Bytes,
    ) -> Pin<Box<dyn Future<Output = Result<(), ArtifactStreamAppendError>> + Send + '_>> {
        Box::pin(async move { self.try_append(batch) })
    }

    fn finish(self: Box<Self>, outcome: ArtifactStreamFinalOutcome);
    fn abort(self: Box<Self>);
}

pub(crate) struct ArtifactStreamSession {
    backend: Option<Box<dyn ArtifactStreamSessionBackend>>,
}

impl ArtifactStreamSession {
    pub(super) fn active(backend: impl ArtifactStreamSessionBackend + 'static) -> Self {
        Self {
            backend: Some(Box::new(backend)),
        }
    }

    pub(super) const fn disabled() -> Self {
        Self { backend: None }
    }

    pub(crate) const fn is_active(&self) -> bool {
        self.backend.is_some()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn try_append(&mut self, batch: Bytes) -> Result<(), ArtifactStreamAppendError> {
        match self.backend.as_mut() {
            Some(backend) => backend.try_append(batch),
            None => Ok(()),
        }
    }

    pub(crate) async fn append_when_available(
        &mut self,
        batch: Bytes,
    ) -> Result<(), ArtifactStreamAppendError> {
        match self.backend.as_mut() {
            Some(backend) => backend.append_when_available(batch).await,
            None => Ok(()),
        }
    }

    pub(crate) fn finish(mut self, outcome: ArtifactStreamFinalOutcome) {
        if let Some(backend) = self.backend.take() {
            backend.finish(outcome);
        }
    }

    pub(crate) fn abort(mut self) {
        if let Some(backend) = self.backend.take() {
            backend.abort();
        }
    }
}

impl Drop for ArtifactStreamSession {
    fn drop(&mut self) {
        if let Some(backend) = self.backend.take() {
            backend.abort();
        }
    }
}

impl fmt::Debug for ArtifactStreamSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactStreamSession")
            .field("active", &self.is_active())
            .finish()
    }
}

pub(crate) struct ArtifactStreamCapture {
    session: ArtifactStreamSession,
    handle: ArtifactCaptureHandle,
}

impl ArtifactStreamCapture {
    pub(super) fn new(session: ArtifactStreamSession, handle: ArtifactCaptureHandle) -> Self {
        Self { session, handle }
    }

    pub(crate) fn into_parts(self) -> (ArtifactStreamSession, ArtifactCaptureHandle) {
        (self.session, self.handle)
    }
}

impl fmt::Debug for ArtifactCaptureRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactCaptureRequest")
            .field("artifact_kind", &self.artifact_kind)
            .field("content_type", &self.content_type)
            .field("content_encoding", &self.content_encoding)
            .field("original_size_bytes", &self.original_size_bytes)
            .field("captured_at", &self.captured_at)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Error)]
pub(crate) enum ArtifactCaptureRequestValidationError {
    #[error("artifact capture request id is invalid")]
    RequestId(#[source] RequestRecordValidationError),
    #[error("artifact capture body size cannot be represented")]
    BodySizeOverflow,
    #[error("artifact capture time must be a non-negative Unix epoch millisecond value")]
    CapturedAtInvalid,
    #[error("response artifact application bytes must use IDENTITY content encoding")]
    ResponseContentEncodingInvalid,
    #[error("stream capture is restricted to response artifacts")]
    StreamKindInvalid,
}

/// Shared storage port for all Artifact schema v4 payload stages.
pub(crate) trait ArtifactStore: Send + Sync {
    #[cfg_attr(not(test), allow(dead_code))]
    fn try_reserve_plaintext(
        &self,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCode>;

    fn capture(&self, request: ArtifactCaptureRequest) -> ArtifactCaptureHandle;

    fn capture_when_available(
        &self,
        request: ArtifactCaptureRequest,
    ) -> Pin<Box<dyn Future<Output = ArtifactCaptureHandle> + Send + '_>> {
        Box::pin(async move { self.capture(request) })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn capture_with_plaintext_reservation(
        &self,
        request: ArtifactCaptureRequest,
        reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle;

    fn capture_with_plaintext_reservation_when_available(
        &self,
        request: ArtifactCaptureRequest,
        reservation: ArtifactPlaintextReservation,
    ) -> Pin<Box<dyn Future<Output = ArtifactCaptureHandle> + Send + '_>> {
        Box::pin(async move { self.capture_with_plaintext_reservation(request, reservation) })
    }

    fn start_stream(&self, request: ArtifactStreamCaptureRequest) -> ArtifactStreamCapture {
        let parts = request.into_parts();
        let handle = ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInput {
            request_id: parts.request_id,
            artifact_kind: parts.artifact_kind,
            failure_code: ArtifactFailureCode::WriterUnavailable,
            content_type: parts.content_type,
            content_encoding: parts.content_encoding,
            original_size_bytes: Some(0),
            captured_at: parts.captured_at,
        })
        .expect("validated stream capture metadata must create a failed manifest");
        ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle)
    }

    fn start_stream_when_available(
        &self,
        request: ArtifactStreamCaptureRequest,
    ) -> Pin<Box<dyn Future<Output = ArtifactStreamCapture> + Send + '_>> {
        Box::pin(async move { self.start_stream(request) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";

    #[test]
    fn capture_request_keeps_reference_counted_body_and_redacts_debug() {
        let body = Bytes::from_static(b"secret");
        let retained = body.clone();
        let request = ArtifactCaptureRequest::try_new(
            REQUEST_ID,
            ArtifactKind::DownstreamRequest,
            ArtifactContentType::Json,
            ArtifactContentEncoding::Identity,
            body,
            1,
        )
        .expect("capture request should be valid");

        assert_eq!(request.body().as_ptr(), retained.as_ptr());
        assert_eq!(request.original_size_bytes(), 6);
        assert!(!format!("{request:?}").contains("secret"));
    }

    #[test]
    fn capture_request_accepts_all_four_stages_and_requires_identity_for_responses() {
        for artifact_kind in ArtifactKind::ALL {
            let request = ArtifactCaptureRequest::try_new(
                REQUEST_ID,
                artifact_kind,
                ArtifactContentType::Json,
                ArtifactContentEncoding::Identity,
                Bytes::new(),
                1,
            )
            .expect("all schema v2 stages should accept application bytes");
            assert_eq!(request.into_parts().artifact_kind, artifact_kind);
        }

        let error = ArtifactCaptureRequest::try_new(
            REQUEST_ID,
            ArtifactKind::UpstreamResponse,
            ArtifactContentType::Json,
            ArtifactContentEncoding::Gzip,
            Bytes::from_static(b"compressed transport bytes"),
            1,
        )
        .expect_err("response artifacts must contain decoded application bytes");
        assert!(matches!(
            error,
            ArtifactCaptureRequestValidationError::ResponseContentEncodingInvalid
        ));
    }

    #[test]
    fn stream_capture_request_is_response_only_identity_and_redacted() {
        for artifact_kind in [
            ArtifactKind::UpstreamResponse,
            ArtifactKind::DownstreamResponse,
        ] {
            let request = ArtifactStreamCaptureRequest::try_new(
                REQUEST_ID,
                artifact_kind,
                ArtifactContentType::Text,
                ArtifactContentEncoding::Identity,
                1,
            )
            .expect("response stream metadata should be valid");
            let debug = format!("{request:?}");
            assert!(debug.contains("Text"));
            assert!(!debug.contains(REQUEST_ID));
            assert_eq!(request.into_parts().artifact_kind, artifact_kind);
        }

        assert!(matches!(
            ArtifactStreamCaptureRequest::try_new(
                REQUEST_ID,
                ArtifactKind::UpstreamRequest,
                ArtifactContentType::Text,
                ArtifactContentEncoding::Identity,
                1,
            ),
            Err(ArtifactCaptureRequestValidationError::StreamKindInvalid)
        ));
        assert!(matches!(
            ArtifactStreamCaptureRequest::try_new(
                REQUEST_ID,
                ArtifactKind::UpstreamResponse,
                ArtifactContentType::Text,
                ArtifactContentEncoding::Gzip,
                1,
            ),
            Err(ArtifactCaptureRequestValidationError::ResponseContentEncodingInvalid)
        ));
    }
}
