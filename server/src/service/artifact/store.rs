use std::fmt;

use bytes::Bytes;
use thiserror::Error;

use super::{
    ArtifactCaptureHandle, ArtifactContentEncodingV2, ArtifactContentTypeV2, ArtifactFailureCodeV2,
    ArtifactKindV2, ArtifactPlaintextReservation,
};
use crate::service::request_evidence::{RequestRecordId, RequestRecordValidationError};

pub(crate) struct ArtifactCaptureRequestV2 {
    request_id: RequestRecordId,
    artifact_kind: ArtifactKindV2,
    content_type: ArtifactContentTypeV2,
    content_encoding: ArtifactContentEncodingV2,
    body: Bytes,
    original_size_bytes: i64,
    captured_at: i64,
}

impl ArtifactCaptureRequestV2 {
    pub(crate) fn try_new(
        request_id: impl Into<String>,
        artifact_kind: ArtifactKindV2,
        content_type: ArtifactContentTypeV2,
        content_encoding: ArtifactContentEncodingV2,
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
        if artifact_kind.is_response() && content_encoding != ArtifactContentEncodingV2::Identity {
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

    pub(crate) fn into_parts(self) -> ArtifactCaptureRequestPartsV2 {
        ArtifactCaptureRequestPartsV2 {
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

pub(crate) struct ArtifactCaptureRequestPartsV2 {
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKindV2,
    pub(crate) content_type: ArtifactContentTypeV2,
    pub(crate) content_encoding: ArtifactContentEncodingV2,
    pub(crate) body: Bytes,
    pub(crate) original_size_bytes: i64,
    pub(crate) captured_at: i64,
}

impl fmt::Debug for ArtifactCaptureRequestV2 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactCaptureRequestV2")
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
}

/// Shared storage port for all Artifact schema v2 payload stages.
pub(crate) trait ArtifactStore: Send + Sync {
    #[cfg_attr(not(test), allow(dead_code))]
    fn try_reserve_plaintext(
        &self,
        plaintext_bytes: usize,
    ) -> Result<ArtifactPlaintextReservation, ArtifactFailureCodeV2>;

    fn capture(&self, request: ArtifactCaptureRequestV2) -> ArtifactCaptureHandle;

    #[cfg_attr(not(test), allow(dead_code))]
    fn capture_with_plaintext_reservation(
        &self,
        request: ArtifactCaptureRequestV2,
        reservation: ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle;
}

#[cfg(test)]
mod tests {
    use super::*;

    const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";

    #[test]
    fn capture_request_keeps_reference_counted_body_and_redacts_debug() {
        let body = Bytes::from_static(b"secret");
        let retained = body.clone();
        let request = ArtifactCaptureRequestV2::try_new(
            REQUEST_ID,
            ArtifactKindV2::DownstreamRequest,
            ArtifactContentTypeV2::Json,
            ArtifactContentEncodingV2::Identity,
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
        for artifact_kind in ArtifactKindV2::ALL {
            let request = ArtifactCaptureRequestV2::try_new(
                REQUEST_ID,
                artifact_kind,
                ArtifactContentTypeV2::Json,
                ArtifactContentEncodingV2::Identity,
                Bytes::new(),
                1,
            )
            .expect("all schema v2 stages should accept application bytes");
            assert_eq!(request.into_parts().artifact_kind, artifact_kind);
        }

        let error = ArtifactCaptureRequestV2::try_new(
            REQUEST_ID,
            ArtifactKindV2::UpstreamResponse,
            ArtifactContentTypeV2::Json,
            ArtifactContentEncodingV2::Gzip,
            Bytes::from_static(b"compressed transport bytes"),
            1,
        )
        .expect_err("response artifacts must contain decoded application bytes");
        assert!(matches!(
            error,
            ArtifactCaptureRequestValidationError::ResponseContentEncodingInvalid
        ));
    }
}
