use std::fmt;

use bytes::Bytes;
use thiserror::Error;

use super::{
    ArtifactCaptureHandle, ArtifactContentEncodingV3, ArtifactContentTypeV3, ArtifactFailureCodeV3,
    ArtifactKindV3, ArtifactPartialReasonV3, ArtifactPlaintextReservation,
    FailedArtifactManifestInputV3,
};
use crate::service::request_evidence::{RequestRecordId, RequestRecordValidationError};

pub(crate) struct ArtifactCaptureRequestV3 {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV3,
    content_type: ArtifactContentTypeV3,
    content_encoding: ArtifactContentEncodingV3,
    body: Bytes,
    original_size_bytes: i64,
    captured_at: i64,
}

impl ArtifactCaptureRequestV3 {
    pub(crate) fn try_new(
        request_id: impl Into<String>,
        artifact_kind: ArtifactKindV3,
        content_type: ArtifactContentTypeV3,
        content_encoding: ArtifactContentEncodingV3,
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
        if artifact_kind.is_response() && content_encoding != ArtifactContentEncodingV3::Identity {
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

    pub(crate) fn into_parts(self) -> ArtifactCaptureRequestPartsV3 {
        ArtifactCaptureRequestPartsV3 {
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

pub(crate) struct ArtifactCaptureRequestPartsV3 {
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKindV3,
    pub(crate) content_type: ArtifactContentTypeV3,
    pub(crate) content_encoding: ArtifactContentEncodingV3,
    pub(crate) body: Bytes,
    pub(crate) original_size_bytes: i64,
    pub(crate) captured_at: i64,
}

pub(crate) struct ArtifactStreamCaptureRequestV3 {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV3,
    content_type: ArtifactContentTypeV3,
    content_encoding: ArtifactContentEncodingV3,
    captured_at: i64,
}

impl ArtifactStreamCaptureRequestV3 {
    pub(crate) fn try_new(
        request_id: impl Into<String>,
        artifact_kind: ArtifactKindV3,
        content_type: ArtifactContentTypeV3,
        content_encoding: ArtifactContentEncodingV3,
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
        if content_encoding != ArtifactContentEncodingV3::Identity {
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

    pub(crate) fn into_parts(self) -> ArtifactStreamCaptureRequestPartsV3 {
        ArtifactStreamCaptureRequestPartsV3 {
            request_id: self.request_id,
            artifact_kind: self.artifact_kind,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            captured_at: self.captured_at,
        }
    }
}

impl fmt::Debug for ArtifactStreamCaptureRequestV3 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactStreamCaptureRequestV3")
            .field("artifact_kind", &self.artifact_kind)
            .field("content_type", &self.content_type)
            .field("content_encoding", &self.content_encoding)
            .field("captured_at", &self.captured_at)
            .finish_non_exhaustive()
    }
}

pub(crate) struct ArtifactStreamCaptureRequestPartsV3 {
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKindV3,
    pub(crate) content_type: ArtifactContentTypeV3,
    pub(crate) content_encoding: ArtifactContentEncodingV3,
    pub(crate) captured_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactStreamFinalOutcomeV3 {
    Complete,
    Partial(ArtifactPartialReasonV3),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactStreamAppendErrorV3 {
    partial_reason: ArtifactPartialReasonV3,
    failure_code: ArtifactFailureCodeV3,
}

impl ArtifactStreamAppendErrorV3 {
    pub(crate) const fn new(
        partial_reason: ArtifactPartialReasonV3,
        failure_code: ArtifactFailureCodeV3,
    ) -> Self {
        Self {
            partial_reason,
            failure_code,
        }
    }

    pub(crate) const fn partial_reason(self) -> ArtifactPartialReasonV3 {
        self.partial_reason
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const fn failure_code(self) -> ArtifactFailureCodeV3 {
        self.failure_code
    }
}

pub(super) trait ArtifactStreamSessionBackend: Send {
    fn try_append(&mut self, batch: Bytes) -> Result<(), ArtifactStreamAppendErrorV3>;
    fn finish(self: Box<Self>, outcome: ArtifactStreamFinalOutcomeV3);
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

    pub(crate) fn try_append(&mut self, batch: Bytes) -> Result<(), ArtifactStreamAppendErrorV3> {
        match self.backend.as_mut() {
            Some(backend) => backend.try_append(batch),
            None => Ok(()),
        }
    }

    pub(crate) fn finish(mut self, outcome: ArtifactStreamFinalOutcomeV3) {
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

impl fmt::Debug for ArtifactCaptureRequestV3 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactCaptureRequestV3")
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

/// Shared storage port for all Artifact schema v3 payload stages.
pub(crate) trait ArtifactStore: Send + Sync {
    #[cfg_attr(not(test), allow(dead_code))]
    fn try_reserve_plaintext(
        &self,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV3>;

    fn capture(&self, request: ArtifactCaptureRequestV3) -> ArtifactCaptureHandle;

    #[cfg_attr(not(test), allow(dead_code))]
    fn capture_with_plaintext_reservation(
        &self,
        request: ArtifactCaptureRequestV3,
        reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle;

    fn start_stream(&self, request: ArtifactStreamCaptureRequestV3) -> ArtifactStreamCapture {
        let parts = request.into_parts();
        let handle = ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV3 {
            request_id: parts.request_id,
            artifact_kind: parts.artifact_kind,
            failure_code: ArtifactFailureCodeV3::WriterUnavailable,
            content_type: parts.content_type,
            content_encoding: parts.content_encoding,
            original_size_bytes: Some(0),
            captured_at: parts.captured_at,
        })
        .expect("validated stream capture metadata must create a failed manifest");
        ArtifactStreamCapture::new(ArtifactStreamSession::disabled(), handle)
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
        let request = ArtifactCaptureRequestV3::try_new(
            REQUEST_ID,
            ArtifactKindV3::DownstreamRequest,
            ArtifactContentTypeV3::Json,
            ArtifactContentEncodingV3::Identity,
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
        for artifact_kind in ArtifactKindV3::ALL {
            let request = ArtifactCaptureRequestV3::try_new(
                REQUEST_ID,
                artifact_kind,
                ArtifactContentTypeV3::Json,
                ArtifactContentEncodingV3::Identity,
                Bytes::new(),
                1,
            )
            .expect("all schema v2 stages should accept application bytes");
            assert_eq!(request.into_parts().artifact_kind, artifact_kind);
        }

        let error = ArtifactCaptureRequestV3::try_new(
            REQUEST_ID,
            ArtifactKindV3::UpstreamResponse,
            ArtifactContentTypeV3::Json,
            ArtifactContentEncodingV3::Gzip,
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
            ArtifactKindV3::UpstreamResponse,
            ArtifactKindV3::DownstreamResponse,
        ] {
            let request = ArtifactStreamCaptureRequestV3::try_new(
                REQUEST_ID,
                artifact_kind,
                ArtifactContentTypeV3::Text,
                ArtifactContentEncodingV3::Identity,
                1,
            )
            .expect("response stream metadata should be valid");
            let debug = format!("{request:?}");
            assert!(debug.contains("Text"));
            assert!(!debug.contains(REQUEST_ID));
            assert_eq!(request.into_parts().artifact_kind, artifact_kind);
        }

        assert!(matches!(
            ArtifactStreamCaptureRequestV3::try_new(
                REQUEST_ID,
                ArtifactKindV3::UpstreamRequest,
                ArtifactContentTypeV3::Text,
                ArtifactContentEncodingV3::Identity,
                1,
            ),
            Err(ArtifactCaptureRequestValidationError::StreamKindInvalid)
        ));
        assert!(matches!(
            ArtifactStreamCaptureRequestV3::try_new(
                REQUEST_ID,
                ArtifactKindV3::UpstreamResponse,
                ArtifactContentTypeV3::Text,
                ArtifactContentEncodingV3::Gzip,
                1,
            ),
            Err(ArtifactCaptureRequestValidationError::ResponseContentEncodingInvalid)
        ));
    }
}
