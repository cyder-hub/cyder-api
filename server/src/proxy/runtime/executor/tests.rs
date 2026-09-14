use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
    ArtifactInitialManifestV4, ArtifactKindV4, FailedArtifactManifestInputV4,
    ProviderKeySelectionFailureV1, ProviderKeySelectionStrategyV1, RequestRecordId,
};
use std::sync::Mutex;

use bytes::Bytes;

use super::{
    capture_upstream_request_artifact, provider_credential_proxy_error,
    provider_key_selection_error, provider_key_selection_failure, provider_key_selection_strategy,
};
use crate::{
    proxy::{ExecutionStage, ProxyErrorCode},
    service::{
        artifact::{
            ArtifactCaptureHandle, ArtifactCaptureRequestPartsV4, ArtifactCaptureRequestV4,
            ArtifactStore,
        },
        provider_credential::ProviderCredentialError,
        runtime::{GroupItemSelectionStrategy, ProviderKeySelectionFailure},
    },
};

const REQUEST_ID: &str = "018f0f52-9f87-7d6b-bc11-493b7a1a4fb2";

#[derive(Default)]
struct RecordingArtifactStore {
    capture: Mutex<Option<ArtifactCaptureRequestPartsV4>>,
}

impl ArtifactStore for RecordingArtifactStore {
    fn try_reserve_plaintext(
        &self,
        _plaintext_bytes: usize,
    ) -> Result<crate::service::artifact::ArtifactPlaintextReservation, ArtifactFailureCodeV4> {
        Err(ArtifactFailureCodeV4::WriterUnavailable)
    }

    fn capture(&self, request: ArtifactCaptureRequestV4) -> ArtifactCaptureHandle {
        let parts = request.into_parts();
        let manifest = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: parts.request_id.clone(),
            artifact_kind: parts.artifact_kind,
            failure_code: ArtifactFailureCodeV4::WriterUnavailable,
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
        request: ArtifactCaptureRequestV4,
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

    assert_eq!(captured.artifact_kind, ArtifactKindV4::UpstreamRequest);
    assert_eq!(captured.content_type, ArtifactContentTypeV4::Json);
    assert_eq!(
        captured.content_encoding,
        ArtifactContentEncodingV4::Identity
    );
    assert_eq!(captured.body, body);
    assert_eq!(captured.body.as_ptr(), body.as_ptr());
    assert_eq!(manifest.artifact_kind(), ArtifactKindV4::UpstreamRequest);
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
    ] {
        let error = provider_credential_proxy_error(credential_error);
        assert_eq!(error.code(), ProxyErrorCode::ProviderConfigurationError);
        assert_eq!(error.stage(), ExecutionStage::Governance);
    }
}

#[test]
fn provider_key_selection_facts_map_exhaustively_without_message_parsing() {
    assert_eq!(
        provider_key_selection_strategy(GroupItemSelectionStrategy::Queue),
        ProviderKeySelectionStrategyV1::Queue
    );
    assert_eq!(
        provider_key_selection_strategy(GroupItemSelectionStrategy::Random),
        ProviderKeySelectionStrategyV1::Random
    );
    assert_eq!(
        provider_key_selection_failure(ProviderKeySelectionFailure::NoEnabledKey),
        ProviderKeySelectionFailureV1::NoEnabledKey
    );
    assert_eq!(
        provider_key_selection_error(ProviderKeySelectionFailure::NoEnabledKey),
        ProviderCredentialError::NoEnabledCredential
    );
    assert_eq!(
        provider_key_selection_failure(ProviderKeySelectionFailure::RuntimeStateUnavailable),
        ProviderKeySelectionFailureV1::RuntimeStateUnavailable
    );
    assert_eq!(
        provider_key_selection_error(ProviderKeySelectionFailure::RuntimeStateUnavailable),
        ProviderCredentialError::RuntimeStateUnavailable
    );
}
