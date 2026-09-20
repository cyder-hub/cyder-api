use super::{
    ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, classify_request_body_error,
    util::top_level_json_field_count,
};
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, HeaderName, header::CONTENT_ENCODING, header::CONTENT_TYPE},
};
use bytes::Bytes;
use chrono::Utc;
use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4, ArtifactKindV4,
    FailedArtifactManifestInputV4, RequestRecordId,
};
use serde_json::Value;

use crate::service::artifact::{ArtifactCaptureHandle, ArtifactCaptureRequestV4, ArtifactStore};

pub(super) struct ParsedProxyRequest {
    pub data: Value,
    pub body: Bytes,
}

impl std::fmt::Debug for ParsedProxyRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "ParsedProxyRequest(body_bytes={}, <redacted>)",
            self.body.len()
        )
    }
}

#[derive(Debug)]
pub(super) struct JsonRequestParseOutcome {
    parsed: Result<ParsedProxyRequest, ProxyError>,
    artifact_capture: ArtifactCaptureHandle,
}

#[derive(Debug)]
pub(super) struct RawRequestParseOutcome {
    parsed: Result<Bytes, ProxyError>,
    artifact_capture: ArtifactCaptureHandle,
}

impl RawRequestParseOutcome {
    pub(super) fn into_parts(self) -> (Result<Bytes, ProxyError>, ArtifactCaptureHandle) {
        (self.parsed, self.artifact_capture)
    }
}

pub(super) async fn parse_raw_request(
    request: Request<Body>,
    max_body_size: usize,
    request_id: RequestRecordId,
    artifact_store: &dyn ArtifactStore,
) -> Result<RawRequestParseOutcome, ProxyError> {
    let content_type =
        ArtifactContentTypeV4::classify(single_header_value(request.headers(), &CONTENT_TYPE));
    let content_encoding = ArtifactContentEncodingV4::classify(single_header_value(
        request.headers(),
        &CONTENT_ENCODING,
    ));
    let body_bytes = match axum::body::to_bytes(request.into_body(), max_body_size).await {
        Ok(body_bytes) => body_bytes,
        Err(error) => {
            let error = classify_request_body_error(error.to_string());
            let failure_code = if error.code() == ProxyErrorCode::RequestBodyTooLargeError {
                ArtifactFailureCodeV4::BodyLimitExceeded
            } else {
                ArtifactFailureCodeV4::BodyReadFailed
            };
            let artifact_capture =
                ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV4 {
                    request_id,
                    artifact_kind: ArtifactKindV4::DownstreamRequest,
                    failure_code,
                    content_type,
                    content_encoding,
                    original_size_bytes: None,
                    captured_at: capture_time(),
                })
                .map_err(|_| artifact_capture_contract_error())?;
            return Ok(RawRequestParseOutcome {
                parsed: Err(error),
                artifact_capture,
            });
        }
    };
    let capture_request = ArtifactCaptureRequestV4::try_new(
        request_id.as_str(),
        ArtifactKindV4::DownstreamRequest,
        content_type,
        content_encoding,
        body_bytes.clone(),
        capture_time(),
    )
    .map_err(|_| artifact_capture_contract_error())?;
    let artifact_capture = artifact_store.capture_when_available(capture_request).await;
    Ok(RawRequestParseOutcome {
        parsed: Ok(body_bytes),
        artifact_capture,
    })
}

impl JsonRequestParseOutcome {
    pub(super) fn into_parts(
        self,
    ) -> (
        Result<ParsedProxyRequest, ProxyError>,
        ArtifactCaptureHandle,
    ) {
        (self.parsed, self.artifact_capture)
    }
}

pub(super) async fn parse_json_request(
    request: Request<Body>,
    max_body_size: usize,
    request_id: RequestRecordId,
    artifact_store: &dyn ArtifactStore,
) -> Result<JsonRequestParseOutcome, ProxyError> {
    let content_type =
        ArtifactContentTypeV4::classify(single_header_value(request.headers(), &CONTENT_TYPE));
    let content_encoding = ArtifactContentEncodingV4::classify(single_header_value(
        request.headers(),
        &CONTENT_ENCODING,
    ));
    let body_bytes = match axum::body::to_bytes(request.into_body(), max_body_size).await {
        Ok(body_bytes) => body_bytes,
        Err(error) => {
            let error = classify_request_body_error(error.to_string());
            let failure_code = if error.code() == ProxyErrorCode::RequestBodyTooLargeError {
                ArtifactFailureCodeV4::BodyLimitExceeded
            } else {
                ArtifactFailureCodeV4::BodyReadFailed
            };
            let artifact_capture =
                ArtifactCaptureHandle::try_ready_failed(FailedArtifactManifestInputV4 {
                    request_id,
                    artifact_kind: ArtifactKindV4::DownstreamRequest,
                    failure_code,
                    content_type,
                    content_encoding,
                    original_size_bytes: None,
                    captured_at: capture_time(),
                })
                .map_err(|_| artifact_capture_contract_error())?;
            return Ok(JsonRequestParseOutcome {
                parsed: Err(error),
                artifact_capture,
            });
        }
    };

    let capture_request = ArtifactCaptureRequestV4::try_new(
        request_id.as_str(),
        ArtifactKindV4::DownstreamRequest,
        content_type,
        content_encoding,
        body_bytes.clone(),
        capture_time(),
    )
    .map_err(|_| artifact_capture_contract_error())?;
    let artifact_capture = artifact_store.capture_when_available(capture_request).await;
    let parsed = serde_json::from_slice(&body_bytes)
        .map(|data| {
            crate::debug_event!(
                "proxy.request_parsed",
                request_body_bytes = body_bytes.len(),
                json_top_level_fields = top_level_json_field_count(&data),
                stream = data.get("stream").and_then(Value::as_bool),
            );
            ParsedProxyRequest {
                data,
                body: body_bytes,
            }
        })
        .map_err(|error| {
            let message = format!("Failed to parse request body: {error}");
            ProxyError::gateway(
                ProxyErrorCode::InvalidRequestError,
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                Some(message.clone()),
                message,
            )
        });

    Ok(JsonRequestParseOutcome {
        parsed,
        artifact_capture,
    })
}

fn single_header_value<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok()
}

fn capture_time() -> i64 {
    Utc::now().timestamp_millis().max(0)
}

fn artifact_capture_contract_error() -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::ServerError,
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        None,
        "request Artifact capture contract could not be formed",
    )
}

#[cfg(test)]
mod tests {
    use cyder_domain::request_evidence::*;
    use std::sync::Mutex;

    use sha2::{Digest, Sha256};

    use super::*;

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    #[derive(Debug)]
    struct CaptureObservation {
        body: Bytes,
        content_type: ArtifactContentTypeV4,
        content_encoding: ArtifactContentEncodingV4,
    }

    #[derive(Default)]
    struct RecordingArtifactStore {
        observations: Mutex<Vec<CaptureObservation>>,
    }

    impl ArtifactStore for RecordingArtifactStore {
        fn try_reserve_plaintext(
            &self,
            _plaintext_bytes: usize,
        ) -> Result<crate::service::artifact::ArtifactPlaintextReservation, ArtifactFailureCodeV4>
        {
            Err(ArtifactFailureCodeV4::WriterUnavailable)
        }

        fn capture(&self, request: ArtifactCaptureRequestV4) -> ArtifactCaptureHandle {
            let parts = request.into_parts();
            self.observations.lock().unwrap().push(CaptureObservation {
                body: parts.body.clone(),
                content_type: parts.content_type,
                content_encoding: parts.content_encoding,
            });
            let manifest =
                ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
                    object_key: ArtifactObjectKeyV1::for_request(
                        &parts.request_id,
                        parts.artifact_kind,
                    ),
                    request_id: parts.request_id,
                    artifact_kind: parts.artifact_kind,
                    content_type: parts.content_type,
                    content_encoding: parts.content_encoding,
                    original_size_bytes: parts.original_size_bytes,
                    stored_size_bytes: parts.original_size_bytes + 20,
                    content_sha256: digest(&parts.body),
                    object_sha256: "b".repeat(64),
                    storage_backend:
                        cyder_domain::request_evidence::ArtifactStorageBackendV4::Local,
                    captured_at: parts.captured_at,
                })
                .unwrap();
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

    fn request_id() -> RequestRecordId {
        RequestRecordId::parse(REQUEST_ID).unwrap()
    }

    fn digest(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[tokio::test]
    async fn valid_json_returns_value_and_same_reference_counted_exact_body() {
        let store = RecordingArtifactStore::default();
        let body = Bytes::from_static(br#"{"model":"gpt-test","stream":true}"#);
        let request = Request::builder()
            .uri("/v1/chat/completions")
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body.clone()))
            .unwrap();

        let outcome = parse_json_request(request, 1024 * 1024, request_id(), &store)
            .await
            .unwrap();
        let (parsed, capture) = outcome.into_parts();
        let parsed = parsed.unwrap();
        let manifest = capture.resolve().await.unwrap();

        assert_eq!(
            parsed.data,
            serde_json::json!({"model":"gpt-test","stream":true})
        );
        assert_eq!(parsed.body, body);
        assert!(!format!("{parsed:?}").contains("gpt-test"));
        assert_eq!(
            manifest.capture_outcome(),
            ArtifactCaptureOutcomeV4::Complete
        );
        let observations = store.observations.lock().unwrap();
        assert_eq!(observations.len(), 1);
        assert_eq!(observations[0].body, body);
        assert_eq!(observations[0].body.as_ptr(), parsed.body.as_ptr());
        assert_eq!(observations[0].content_type, ArtifactContentTypeV4::Json);
        assert_eq!(
            observations[0].content_encoding,
            ArtifactContentEncodingV4::Identity
        );
    }

    #[tokio::test]
    async fn invalid_and_empty_json_still_capture_exact_complete_body_before_parse() {
        for body in [
            Bytes::from_static(b"{not-json"),
            Bytes::from_static(b"\xff\x00"),
            Bytes::new(),
        ] {
            let store = RecordingArtifactStore::default();
            let request = Request::builder()
                .uri("/v1/chat/completions")
                .body(Body::from(body.clone()))
                .unwrap();

            let outcome = parse_json_request(request, 1024 * 1024, request_id(), &store)
                .await
                .unwrap();
            let (parsed, capture) = outcome.into_parts();
            assert_eq!(
                parsed.unwrap_err().code(),
                ProxyErrorCode::InvalidRequestError
            );
            let manifest = capture.resolve().await.unwrap();
            assert_eq!(
                manifest.capture_outcome(),
                ArtifactCaptureOutcomeV4::Complete
            );
            assert_eq!(manifest.original_size_bytes(), Some(body.len() as i64));
            assert_eq!(store.observations.lock().unwrap()[0].body, body);
        }
    }

    #[tokio::test]
    async fn body_limit_failure_is_typed_failed_without_prefix_hash_or_store_submission() {
        let store = RecordingArtifactStore::default();
        let request = Request::builder()
            .uri("/v1/chat/completions")
            .header(CONTENT_TYPE, "text/plain")
            .header(CONTENT_ENCODING, "gzip")
            .body(Body::from(r#"{"model":"gpt-test"}"#))
            .unwrap();

        let outcome = parse_json_request(request, 4, request_id(), &store)
            .await
            .unwrap();
        let (parsed, capture) = outcome.into_parts();
        assert_eq!(
            parsed.unwrap_err().code(),
            ProxyErrorCode::RequestBodyTooLargeError
        );
        let manifest = capture.resolve().await.unwrap();
        assert_eq!(manifest.capture_outcome(), ArtifactCaptureOutcomeV4::Failed);
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV4::BodyLimitExceeded)
        );
        assert_eq!(manifest.original_size_bytes(), None);
        assert_eq!(manifest.content_sha256(), None);
        assert_eq!(manifest.object_key(), None);
        assert_eq!(manifest.content_type(), ArtifactContentTypeV4::Text);
        assert_eq!(manifest.content_encoding(), ArtifactContentEncodingV4::Gzip);
        assert!(store.observations.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn body_stream_failure_is_typed_failed_and_does_not_capture_prefix() {
        let store = RecordingArtifactStore::default();
        let stream = async_stream::stream! {
            yield Ok::<Bytes, std::io::Error>(Bytes::from_static(b"{\"partial\":"));
            yield Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionReset,
                "scripted downstream interruption",
            ));
        };
        let request = Request::builder()
            .uri("/v1/chat/completions")
            .body(Body::from_stream(stream))
            .unwrap();

        let outcome = parse_json_request(request, 1024 * 1024, request_id(), &store)
            .await
            .unwrap();
        let (parsed, capture) = outcome.into_parts();
        assert_eq!(
            parsed.unwrap_err().code(),
            ProxyErrorCode::InvalidRequestError
        );
        let manifest = capture.resolve().await.unwrap();
        assert_eq!(manifest.capture_outcome(), ArtifactCaptureOutcomeV4::Failed);
        assert_eq!(
            manifest.failure_code(),
            Some(ArtifactFailureCodeV4::BodyReadFailed)
        );
        assert_eq!(manifest.original_size_bytes(), None);
        assert_eq!(manifest.content_sha256(), None);
        assert_eq!(manifest.object_key(), None);
        assert!(store.observations.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn inline_media_uses_the_same_request_body_limit() {
        let store = RecordingArtifactStore::default();
        let request = Request::builder()
            .uri("/v1/chat/completions")
            .body(Body::from(
                r#"{"model":"gpt-test","messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/png;base64,ZmFrZQ=="}}]}]}"#,
            ))
            .unwrap();

        let outcome = parse_json_request(request, 64, request_id(), &store)
            .await
            .unwrap();
        let (parsed, capture) = outcome.into_parts();
        assert_eq!(
            parsed.unwrap_err().code(),
            ProxyErrorCode::RequestBodyTooLargeError
        );
        assert_eq!(
            capture.resolve().await.unwrap().failure_code(),
            Some(ArtifactFailureCodeV4::BodyLimitExceeded)
        );
    }
}
