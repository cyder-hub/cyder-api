use std::fmt;

#[cfg(test)]
use thiserror::Error;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::{
    ArtifactFailureCodeV4, ArtifactInitialManifestV4, ArtifactManifestValidationError,
    ArtifactOwnershipGuard, FailedArtifactManifestInputV4,
};

pub(crate) struct ArtifactCaptureHandle {
    receiver: oneshot::Receiver<ArtifactInitialManifestV4>,
    fallback: ArtifactInitialManifestV4,
    ownership: Option<ArtifactOwnershipGuard>,
    writer_shutdown: Option<CancellationToken>,
}

impl ArtifactCaptureHandle {
    pub(crate) const fn artifact_kind(&self) -> super::ArtifactKindV4 {
        self.fallback.artifact_kind()
    }

    pub(crate) fn try_ready_failed(
        input: FailedArtifactManifestInputV4,
    ) -> Result<Self, ArtifactManifestValidationError> {
        ArtifactInitialManifestV4::try_failed(input).map(Self::ready)
    }

    pub(crate) fn ready(manifest: ArtifactInitialManifestV4) -> Self {
        let (completion, handle) = Self::pending(manifest.clone());
        let _ = completion.complete(manifest);
        handle
    }

    pub(crate) fn pending(
        fallback: ArtifactInitialManifestV4,
    ) -> (ArtifactCaptureCompletion, Self) {
        Self::pending_inner(fallback, None, None)
    }

    pub(super) fn pending_owned(
        fallback: ArtifactInitialManifestV4,
        ownership: ArtifactOwnershipGuard,
        writer_shutdown: CancellationToken,
    ) -> (ArtifactCaptureCompletion, Self) {
        Self::pending_inner(fallback, Some(ownership), Some(writer_shutdown))
    }

    fn pending_inner(
        fallback: ArtifactInitialManifestV4,
        ownership: Option<ArtifactOwnershipGuard>,
        writer_shutdown: Option<CancellationToken>,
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
                writer_shutdown,
            },
        )
    }

    #[cfg(test)]
    pub(crate) async fn resolve(
        self,
    ) -> Result<ArtifactInitialManifestV4, ArtifactCaptureResolutionError> {
        let Self {
            receiver,
            fallback,
            ownership: _,
            writer_shutdown,
        } = self;
        match receiver.await {
            Ok(manifest) => Ok(manifest),
            Err(_) if writer_shutdown.is_some_and(|shutdown| shutdown.is_cancelled()) => {
                Ok(fallback.failed_with(ArtifactFailureCodeV4::ShutdownInterrupted))
            }
            Err(_) => Err(ArtifactCaptureResolutionError::CompletionUnavailable),
        }
    }

    pub(crate) async fn resolve_for_finalization(
        self,
        shutdown: &CancellationToken,
    ) -> ResolvedArtifactCapture {
        let Self {
            receiver,
            fallback,
            ownership,
            writer_shutdown,
        } = self;
        let manifest = tokio::select! {
            biased;
            result = receiver => result.unwrap_or_else(|_| {
                if writer_shutdown.is_some_and(|shutdown| shutdown.is_cancelled()) {
                    fallback.failed_with(ArtifactFailureCodeV4::ShutdownInterrupted)
                } else {
                    fallback
                }
            }),
            () = shutdown.cancelled() => {
                fallback.failed_with(ArtifactFailureCodeV4::ShutdownInterrupted)
            }
        };
        ResolvedArtifactCapture {
            manifest,
            ownership,
        }
    }
}

pub(crate) struct ResolvedArtifactCapture {
    manifest: ArtifactInitialManifestV4,
    ownership: Option<ArtifactOwnershipGuard>,
}

impl ResolvedArtifactCapture {
    pub(crate) fn into_parts(self) -> (ArtifactInitialManifestV4, Option<ArtifactOwnershipGuard>) {
        (self.manifest, self.ownership)
    }
}

impl fmt::Debug for ArtifactCaptureHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactCaptureHandle(<pending-or-ready>)")
    }
}

pub(crate) struct ArtifactCaptureCompletion {
    sender: Option<oneshot::Sender<ArtifactInitialManifestV4>>,
}

impl ArtifactCaptureCompletion {
    pub(crate) fn complete(
        mut self,
        manifest: ArtifactInitialManifestV4,
    ) -> Result<(), ArtifactInitialManifestV4> {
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
    use cyder_domain::request_evidence::*;

    const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";

    fn failed_manifest() -> ArtifactInitialManifestV4 {
        ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
            artifact_kind: ArtifactKindV4::DownstreamRequest,
            failure_code: ArtifactFailureCodeV4::WriterUnavailable,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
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
        assert_eq!(actual.capture_outcome(), ArtifactCaptureOutcomeV4::Failed);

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
            Some(ArtifactFailureCodeV4::WriterUnavailable)
        );
    }

    #[tokio::test]
    async fn ready_failed_capture_has_no_object_or_ownership() {
        let handle = ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV4 {
            request_id: RequestRecordId::parse(REQUEST_ID).expect("request id should parse"),
            artifact_kind: ArtifactKindV4::UpstreamResponse,
            failure_code: ArtifactFailureCodeV4::BodyDecodeFailed,
            content_type: ArtifactContentTypeV4::Unknown,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: None,
            captured_at: 1,
        })
        .expect("typed ready failure should be valid");

        let (manifest, ownership) = handle
            .resolve_for_finalization(&CancellationToken::new())
            .await
            .into_parts();
        assert_eq!(manifest.capture_outcome(), ArtifactCaptureOutcomeV4::Failed);
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV4::BodyDecodeFailed)
        );
        assert!(manifest.object_key().is_none());
        assert!(ownership.is_none());
    }
}
