use std::fmt;

#[cfg(test)]
use thiserror::Error;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{ArtifactFailureCodeV1, ArtifactInitialManifestV1, ArtifactOwnershipGuard};

pub(crate) struct ArtifactCaptureHandle {
    receiver: oneshot::Receiver<ArtifactInitialManifestV1>,
    fallback: ArtifactInitialManifestV1,
    ownership: Option<ArtifactOwnershipGuard>,
}

impl ArtifactCaptureHandle {
    pub(crate) fn ready(manifest: ArtifactInitialManifestV1) -> Self {
        let (completion, handle) = Self::pending(manifest.clone());
        let _ = completion.complete(manifest);
        handle
    }

    pub(crate) fn pending(
        fallback: ArtifactInitialManifestV1,
    ) -> (ArtifactCaptureCompletion, Self) {
        Self::pending_inner(fallback, None)
    }

    pub(super) fn pending_owned(
        fallback: ArtifactInitialManifestV1,
        ownership: ArtifactOwnershipGuard,
    ) -> (ArtifactCaptureCompletion, Self) {
        Self::pending_inner(fallback, Some(ownership))
    }

    fn pending_inner(
        fallback: ArtifactInitialManifestV1,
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
    ) -> Result<ArtifactInitialManifestV1, ArtifactCaptureResolutionError> {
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
                fallback.failed_with(ArtifactFailureCodeV1::ShutdownInterrupted)
            }
        };
        ResolvedArtifactCapture {
            manifest,
            ownership,
        }
    }
}

pub(crate) struct ResolvedArtifactCapture {
    manifest: ArtifactInitialManifestV1,
    ownership: Option<ArtifactOwnershipGuard>,
}

impl ResolvedArtifactCapture {
    pub(crate) fn into_parts(self) -> (ArtifactInitialManifestV1, Option<ArtifactOwnershipGuard>) {
        (self.manifest, self.ownership)
    }
}

impl fmt::Debug for ArtifactCaptureHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactCaptureHandle(<pending-or-ready>)")
    }
}

pub(crate) struct ArtifactCaptureCompletion {
    sender: Option<oneshot::Sender<ArtifactInitialManifestV1>>,
}

impl ArtifactCaptureCompletion {
    pub(crate) fn complete(
        mut self,
        manifest: ArtifactInitialManifestV1,
    ) -> Result<(), ArtifactInitialManifestV1> {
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
            ArtifactCaptureOutcomeV1, ArtifactContentEncodingV1, ArtifactContentTypeV1,
            ArtifactFailureCodeV1, ArtifactKindV1, FailedArtifactManifestInputV1,
        },
        request_evidence::RequestRecordId,
    };

    const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";

    fn failed_manifest() -> ArtifactInitialManifestV1 {
        ArtifactInitialManifestV1::try_failed(FailedArtifactManifestInputV1 {
            request_id: RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
            artifact_kind: ArtifactKindV1::DownstreamRequest,
            failure_code: ArtifactFailureCodeV1::WriterUnavailable,
            content_type: ArtifactContentTypeV1::Json,
            content_encoding: ArtifactContentEncodingV1::Identity,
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
        assert_eq!(actual.capture_outcome(), ArtifactCaptureOutcomeV1::Failed);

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
            Some(ArtifactFailureCodeV1::WriterUnavailable)
        );
    }
}
