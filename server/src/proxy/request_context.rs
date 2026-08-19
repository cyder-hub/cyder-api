use axum::http::{HeaderMap, HeaderName};
use chrono::Utc;
use std::{sync::OnceLock, time::Instant};
use uuid::Uuid;

use super::ResponseVisibilityTracker;
use crate::schema::enum_def::{DownstreamProtocol, RequestOperation, RequestStreamMode};
use crate::service::request_evidence::RequestEvidenceHandle;

pub(crate) const X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
pub(crate) const X_CLIENT_REQUEST_ID: HeaderName = HeaderName::from_static("x-client-request-id");

const MAX_CLIENT_REQUEST_ID_LEN: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProxyRouteMetadata {
    pub(crate) operation: RequestOperation,
    pub(crate) downstream_protocol: DownstreamProtocol,
    pub(crate) initial_stream_mode: RequestStreamMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RequestId(String);

impl RequestId {
    pub(crate) fn new() -> Self {
        Self(Uuid::new_v4().hyphenated().to_string())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for RequestId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ClientRequestId(String);

impl ClientRequestId {
    pub(crate) fn from_headers(headers: &HeaderMap) -> Option<Self> {
        let mut values = headers.get_all(&X_CLIENT_REQUEST_ID).iter();
        let value = values.next()?;
        if values.next().is_some() {
            return None;
        }

        Self::parse(value.to_str().ok()?)
    }

    fn parse(value: &str) -> Option<Self> {
        if value.is_empty()
            || value.len() > MAX_CLIENT_REQUEST_ID_LEN
            || !value.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-')
            })
        {
            return None;
        }

        Some(Self(value.to_string()))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ClientRequestId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ProxyRequestContext {
    pub(crate) request_id: RequestId,
    pub(crate) client_request_id: Option<ClientRequestId>,
    pub(crate) received_at_ms: i64,
    pub(crate) received_at_instant: Instant,
    pub(crate) response_visibility: ResponseVisibilityTracker,
    evidence: OnceLock<RequestEvidenceHandle>,
    route_metadata: OnceLock<ProxyRouteMetadata>,
}

impl ProxyRequestContext {
    pub(crate) fn from_headers(headers: &HeaderMap) -> Self {
        Self {
            request_id: RequestId::new(),
            client_request_id: ClientRequestId::from_headers(headers),
            received_at_ms: Utc::now().timestamp_millis(),
            received_at_instant: Instant::now(),
            response_visibility: ResponseVisibilityTracker::new(),
            evidence: OnceLock::new(),
            route_metadata: OnceLock::new(),
        }
    }

    pub(crate) fn attach_evidence(&self, evidence: RequestEvidenceHandle) -> bool {
        self.evidence.set(evidence).is_ok()
    }

    pub(crate) fn evidence(&self) -> Option<RequestEvidenceHandle> {
        self.evidence.get().cloned()
    }

    pub(crate) fn attach_route_metadata(&self, metadata: ProxyRouteMetadata) -> bool {
        self.route_metadata.set(metadata).is_ok()
    }

    pub(crate) fn route_metadata(&self) -> Option<ProxyRouteMetadata> {
        self.route_metadata.get().copied()
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue};
    use uuid::Version;

    use super::{
        ClientRequestId, MAX_CLIENT_REQUEST_ID_LEN, ProxyRequestContext, ProxyRouteMetadata,
        RequestId, X_CLIENT_REQUEST_ID,
    };
    use crate::{
        proxy::ResponseVisibility,
        schema::enum_def::{DownstreamProtocol, RequestOperation, RequestStreamMode},
    };

    #[test]
    fn request_id_is_lowercase_hyphenated_uuid_v4() {
        let request_id = RequestId::new();
        let value = request_id.as_str();
        let parsed = uuid::Uuid::parse_str(value).expect("request id should be a valid UUID");

        assert_eq!(value.len(), 36);
        assert_eq!(value, value.to_ascii_lowercase());
        assert_eq!(parsed.get_version(), Some(Version::Random));
        assert_eq!(parsed.hyphenated().to_string(), value);
    }

    #[test]
    fn proxy_request_context_generates_request_identity_at_ingress() {
        let mut headers = HeaderMap::new();
        headers.insert(
            &X_CLIENT_REQUEST_ID,
            HeaderValue::from_static("caller.trace_1:part-2"),
        );

        let context = ProxyRequestContext::from_headers(&headers);

        assert_eq!(
            context
                .client_request_id
                .as_ref()
                .map(|value| value.as_str()),
            Some("caller.trace_1:part-2")
        );
        assert!(context.received_at_ms > 0);
        assert_eq!(
            context.response_visibility.current(),
            ResponseVisibility::NotVisible
        );
    }

    #[test]
    fn client_request_id_accepts_single_safe_ascii_value_up_to_limit() {
        let value = "a".repeat(MAX_CLIENT_REQUEST_ID_LEN);
        let mut headers = HeaderMap::new();
        headers.insert(
            &X_CLIENT_REQUEST_ID,
            HeaderValue::from_str(&value).expect("test header should construct"),
        );

        assert_eq!(
            ClientRequestId::from_headers(&headers)
                .as_ref()
                .map(|request_id| request_id.as_str()),
            Some(value.as_str())
        );
    }

    #[test]
    fn client_request_id_rejects_missing_empty_overlong_or_unsafe_values() {
        let missing = HeaderMap::new();
        assert_eq!(ClientRequestId::from_headers(&missing), None);

        for value in ["", "contains space", "comma,separated", "slash/value"] {
            let mut headers = HeaderMap::new();
            headers.insert(
                &X_CLIENT_REQUEST_ID,
                HeaderValue::from_str(value).expect("test header should construct"),
            );
            assert_eq!(
                ClientRequestId::from_headers(&headers),
                None,
                "value should be rejected: {value:?}"
            );
        }

        let mut overlong = HeaderMap::new();
        overlong.insert(
            &X_CLIENT_REQUEST_ID,
            HeaderValue::from_str(&"a".repeat(MAX_CLIENT_REQUEST_ID_LEN + 1))
                .expect("test header should construct"),
        );
        assert_eq!(ClientRequestId::from_headers(&overlong), None);
    }

    #[test]
    fn client_request_id_rejects_multiple_or_non_utf8_header_values() {
        let mut multiple = HeaderMap::new();
        multiple.append(&X_CLIENT_REQUEST_ID, HeaderValue::from_static("caller-one"));
        multiple.append(&X_CLIENT_REQUEST_ID, HeaderValue::from_static("caller-two"));
        assert_eq!(ClientRequestId::from_headers(&multiple), None);

        let mut non_utf8 = HeaderMap::new();
        non_utf8.insert(
            &X_CLIENT_REQUEST_ID,
            HeaderValue::from_bytes(&[0x80]).expect("opaque header should construct"),
        );
        assert_eq!(ClientRequestId::from_headers(&non_utf8), None);
    }

    #[test]
    fn route_metadata_is_typed_and_attached_only_once() {
        let context = ProxyRequestContext::from_headers(&HeaderMap::new());
        let metadata = ProxyRouteMetadata {
            operation: RequestOperation::Generation,
            downstream_protocol: DownstreamProtocol::Responses,
            initial_stream_mode: RequestStreamMode::Unknown,
        };

        assert!(context.attach_route_metadata(metadata));
        assert_eq!(context.route_metadata(), Some(metadata));
        assert!(!context.attach_route_metadata(ProxyRouteMetadata {
            operation: RequestOperation::ModelsList,
            downstream_protocol: DownstreamProtocol::Openai,
            initial_stream_mode: RequestStreamMode::NonStreaming,
        }));
    }
}
