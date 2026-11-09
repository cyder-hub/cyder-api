use cyder_domain::request_evidence::{
    ArtifactContentEncoding, ArtifactContentType, ArtifactFailureCode, ArtifactInitialManifest,
    ArtifactKind, FailedArtifactManifestInput, RequestRecordId,
};
use std::sync::Mutex;

use bytes::Bytes;

use super::{capture_upstream_request_artifact, provider_credential_proxy_error};
use crate::{
    proxy::{ExecutionStage, ProxyErrorCode},
    service::{
        artifact::{
            ArtifactCaptureHandle, ArtifactCaptureRequest, ArtifactCaptureRequestParts,
            ArtifactStore,
        },
        provider_credential::ProviderCredentialError,
    },
};

const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";

#[derive(Default)]
struct RecordingArtifactStore {
    capture: Mutex<Option<ArtifactCaptureRequestParts>>,
}

impl ArtifactStore for RecordingArtifactStore {
    fn try_reserve_plaintext(
        &self,
        _plaintext_bytes: usize,
    ) -> Result<crate::service::artifact::ArtifactPlaintextReservation, ArtifactFailureCode> {
        Err(ArtifactFailureCode::WriterUnavailable)
    }

    fn capture(&self, request: ArtifactCaptureRequest) -> ArtifactCaptureHandle {
        let parts = request.into_parts();
        let manifest = ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
            request_id: parts.request_id.clone(),
            artifact_kind: parts.artifact_kind,
            failure_code: ArtifactFailureCode::WriterUnavailable,
            content_type: parts.content_type,
            content_encoding: parts.content_encoding,
            original_size_bytes: Some(parts.original_size_bytes),
            captured_at: parts.captured_at,
        })
        .expect("recording manifest should be valid");
        *self.capture.lock().unwrap() = Some(parts);
        ArtifactCaptureHandle::ready(manifest)
    }

    fn capture_with_plaintext_reservation(
        &self,
        request: ArtifactCaptureRequest,
        _reservation: crate::service::artifact::ArtifactPlaintextReservation,
    ) -> ArtifactCaptureHandle {
        self.capture(request)
    }
}

#[tokio::test]
async fn upstream_capture_submits_the_same_reference_counted_transport_body() {
    let store = RecordingArtifactStore::default();
    let body = Bytes::from_static(br#"{"model":"upstream-model","messages":[]}"#);

    let handle = capture_upstream_request_artifact(
        &store,
        RequestRecordId::parse(REQUEST_ID).unwrap(),
        &body,
    )
    .await
    .expect("typed capture request should form");
    let manifest = handle.resolve().await.unwrap();
    let captured = store.capture.lock().unwrap().take().unwrap();

    assert_eq!(captured.artifact_kind, ArtifactKind::UpstreamRequest);
    assert_eq!(captured.content_type, ArtifactContentType::Json);
    assert_eq!(captured.content_encoding, ArtifactContentEncoding::Identity);
    assert_eq!(captured.body, body);
    assert_eq!(captured.body.as_ptr(), body.as_ptr());
    assert_eq!(manifest.artifact_kind(), ArtifactKind::UpstreamRequest);
}

#[test]
fn credential_runtime_state_outage_is_a_server_error() {
    let error = provider_credential_proxy_error(ProviderCredentialError::RuntimeStateUnavailable);

    assert_eq!(error.code(), ProxyErrorCode::ServerError);
    assert_eq!(error.stage(), ExecutionStage::Governance);
}

#[test]
fn unusable_provider_credentials_remain_configuration_errors() {
    for credential_error in [
        ProviderCredentialError::NoEnabledCredential,
        ProviderCredentialError::CredentialUnavailable,
        ProviderCredentialError::VertexTokenUnavailable,
        ProviderCredentialError::ProxyRequiredButNotConfigured,
        ProviderCredentialError::UnsupportedProtocol,
        ProviderCredentialError::InvalidAuthHeader,
        ProviderCredentialError::DeadlineExceeded,
    ] {
        let error = provider_credential_proxy_error(credential_error);
        assert_eq!(error.code(), ProxyErrorCode::ProviderConfigurationError);
        assert_eq!(error.stage(), ExecutionStage::Governance);
    }
}
