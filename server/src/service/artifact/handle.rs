use std::fmt;

#[cfg(test)]
use thiserror::Error;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactFailureCodeV2, ArtifactInitialManifestV2, ArtifactManifestValidationError,
    ArtifactOwnershipGuard, FailedArtifactManifestInputV2,
};

pub(crate) struct ArtifactCaptureHandle {
    receiver: oneshot::Receiver<ArtifactInitialManifestV2>,
    fallback: ArtifactInitialManifestV2,
    ownership: Option<ArtifactOwnershipGuard>,
}

impl ArtifactCaptureHandle {
    pub(crate) fn try_ready_failed(
        input: FailedArtifactManifestInputV2,
    ) -> Result<Self, ArtifactManifestValidationError> {
        ArtifactInitialManifestV2::try_failed(input).map(Self::ready)
    }

    pub(crate) fn ready(manifest: ArtifactInitialManifestV2) -> Self {
        let (completion, handle) = Self::pending(manifest.clone());
        let _ = completion.complete(manifest);
        handle
    }

    pub(crate) fn pending(
        fallback: ArtifactInitialManifestV2,
    ) -> (ArtifactCaptureCompletion, Self) {
        Self::pending_inner(fallback, None)
    }

    pub(super) fn pending_owned(
        fallback: ArtifactInitialManifestV2,
        ownership: ArtifactOwnershipGuard,
    ) -> (ArtifactCaptureCompletion, Self) {
        Self::pending_inner(fallback, Some(ownership))
    }

    fn pending_inner(
        fallback: ArtifactInitialManifestV2,
        ownership: Option<ArtifactOwnershipGuard>,
    ) -> (ArtifactCaptureCompletion, Self) {
        let (sender, receiver) = oneshot::channel();
        (
            ArtifactCaptureCompletion {
                sender: Some(sender),
            },
            Self {
                receiver,
                fallback,
                ownership,
            },
        )
    }

    #[cfg(test)]
    pub(crate) async fn resolve(
        self,
    ) -> Result<ArtifactInitialManifestV2, ArtifactCaptureResolutionError> {
        let Self {
            receiver,
            fallback: _,
            ownership: _,
        } = self;
        receiver
            .await
            .map_err(|_| ArtifactCaptureResolutionError::CompletionUnavailable)
    }

    pub(crate) async fn resolve_for_finalization(
        self,
        shutdown: &CancellationToken,
    ) -> ResolvedArtifactCapture {
        let Self {
            receiver,
            fallback,
            ownership,
        } = self;
        let manifest = tokio::select! {
            biased;
            result = receiver => result.unwrap_or(fallback),
            () = shutdown.cancelled() => {
                fallback.failed_with(ArtifactFailureCodeV2::ShutdownInterrupted)
            }
        };
        ResolvedArtifactCapture {
            manifest,
            ownership,
        }
    }
}

pub(crate) struct ResolvedArtifactCapture {
    manifest: ArtifactInitialManifestV2,
    ownership: Option<ArtifactOwnershipGuard>,
}

impl ResolvedArtifactCapture {
    pub(crate) fn into_parts(self) -> (ArtifactInitialManifestV2, Option<ArtifactOwnershipGuard>) {
        (self.manifest, self.ownership)
    }
}

impl fmt::Debug for ArtifactCaptureHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactCaptureHandle(<pending-or-ready>)")
    }
}

pub(crate) struct ArtifactCaptureCompletion {
    sender: Option<oneshot::Sender<ArtifactInitialManifestV2>>,
}

impl ArtifactCaptureCompletion {
    pub(crate) fn complete(
        mut self,
        manifest: ArtifactInitialManifestV2,
    ) -> Result<(), ArtifactInitialManifestV2> {
        let Some(sender) = self.sender.take() else {
            return Err(manifest);
        };
        sender.send(manifest)
    }
}

impl fmt::Debug for ArtifactCaptureCompletion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactCaptureCompletion(<single-use>)")
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum ArtifactCaptureResolutionError {
    #[error("artifact capture completion became unavailable")]
    CompletionUnavailable,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{
        artifact::{
            ArtifactCaptureOutcomeV2, ArtifactContentEncodingV2, ArtifactContentTypeV2,
            ArtifactFailureCodeV2, ArtifactKindV2, FailedArtifactManifestInputV2,
        },
        request_evidence::RequestRecordId,
    };

    const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";

    fn failed_manifest() -> ArtifactInitialManifestV2 {
        ArtifactInitialManifestV2::try_failed(FailedArtifactManifestInputV2 {
            request_id: RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
            artifact_kind: ArtifactKindV2::DownstreamRequest,
            failure_code: ArtifactFailureCodeV2::WriterUnavailable,
            content_type: ArtifactContentTypeV2::Json,
            content_encoding: ArtifactContentEncodingV2::Identity,
            original_size_bytes: Some(6),
            captured_at: 1,
        })
        .expect("manifest should be valid")
    }

    #[tokio::test]
    async fn capture_handle_resolves_exactly_one_typed_manifest() {
        let expected = failed_manifest();
        let handle = ArtifactCaptureHandle::ready(expected.clone());
        let actual = handle.resolve().await.expect("ready handle should resolve");
        assert_eq!(actual, expected);
        assert_eq!(actual.capture_outcome(), ArtifactCaptureOutcomeV2::Failed);

        let fallback = failed_manifest();
        let (completion, handle) = ArtifactCaptureHandle::pending(fallback.clone());
        drop(completion);
        assert_eq!(
            handle.resolve().await,
            Err(ArtifactCaptureResolutionError::CompletionUnavailable)
        );

        let (completion, handle) = ArtifactCaptureHandle::pending(fallback);
        drop(completion);
        let (resolved, _) = handle
            .resolve_for_finalization(&CancellationToken::new())
            .await
            .into_parts();
        assert_eq!(
            resolved.failure_code(),
            Some(ArtifactFailureCodeV2::WriterUnavailable)
        );
    }

    #[tokio::test]
    async fn ready_failed_capture_has_no_object_or_ownership() {
        let handle = ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV2 {
            request_id: RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
            artifact_kind: ArtifactKindV2::UpstreamResponse,
            failure_code: ArtifactFailureCodeV2::BodyDecodeFailed,
            content_type: ArtifactContentTypeV2::Unknown,
            content_encoding: ArtifactContentEncodingV2::Identity,
            original_size_bytes: None,
            captured_at: 1,
        })
        .expect("typed ready failure should be valid");

        let (manifest, ownership) = handle
            .resolve_for_finalization(&CancellationToken::new())
            .await
            .into_parts();
        assert_eq!(manifest.capture_outcome(), ArtifactCaptureOutcomeV2::Failed);
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV2::BodyDecodeFailed)
        );
        assert!(manifest.object_key().is_none());
        assert!(ownership.is_none());
    }
}
