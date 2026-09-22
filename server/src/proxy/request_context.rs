use axum::http::{HeaderMap, HeaderName};
use chrono::Utc;
use std::{
    sync::{Arc, OnceLock},
    time::Instant,
};
use uuid::Uuid;

use super::{ProxyCancellationContext, ResponseVisibilityTracker};
use crate::logging::RequestObservationContext;
#[cfg(test)]
use crate::logging::TestEventObserver;
use crate::service::lifecycle::ProxyRequestGuard;
use crate::service::metrics::process::ProcessMetrics;
use crate::service::request_evidence::RequestEvidenceHandle;
use cyder_domain::enums::{DownstreamProtocol, RequestOperation, RequestStreamMode};

pub(crate) const X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");
pub(crate) const X_CLIENT_REQUEST_ID: HeaderName = HeaderName::from_static("x-client-request-id");

const MAX_CLIENT_REQUEST_ID_LEN: usize = 64;

#[derive(Clone)]
pub(crate) struct ProxyRequestControl {
    cancellation: ProxyCancellationContext,
}

impl std::fmt::Debug for ProxyRequestControl {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProxyRequestControl")
            .finish_non_exhaustive()
    }
}

impl ProxyRequestControl {
    pub(crate) fn new(guard: ProxyRequestGuard) -> Self {
        let cancellation = ProxyCancellationContext::from_request_guard(guard);
        Self { cancellation }
    }

    pub(crate) fn with_request_cancellation(
        guard: ProxyRequestGuard,
        cancellation: ProxyCancellationContext,
    ) -> Self {
        Self {
            cancellation: cancellation.with_request_guard(guard),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_test_cancellation(
        guard: ProxyRequestGuard,
        cancellation: ProxyCancellationContext,
    ) -> Self {
        Self::with_request_cancellation(guard, cancellation)
    }

    pub(crate) fn cancellation(&self) -> ProxyCancellationContext {
        self.cancellation.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProxyRouteMetadata {
    pub(crate) operation: Option<RequestOperation>,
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

    #[cfg(test)]
    pub(crate) fn from_test_value(value: &str) -> Self {
        Self(value.to_string())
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
    observation: Arc<RequestObservationContext>,
    pub(crate) client_request_id: Option<ClientRequestId>,
    pub(crate) received_at_ms: i64,
    pub(crate) received_at_instant: Instant,
    pub(crate) response_visibility: ResponseVisibilityTracker,
    request_control: OnceLock<ProxyRequestControl>,
    evidence: OnceLock<RequestEvidenceHandle>,
    route_metadata: OnceLock<ProxyRouteMetadata>,
}

impl ProxyRequestContext {
    #[cfg(test)]
    pub(crate) fn from_headers(headers: &HeaderMap) -> Self {
        Self::from_headers_with_process_metrics(
            headers,
            DownstreamProtocol::Openai,
            Arc::new(ProcessMetrics::new(false)),
        )
    }

    pub(crate) fn from_headers_with_process_metrics(
        headers: &HeaderMap,
        downstream_protocol: DownstreamProtocol,
        process_metrics: Arc<ProcessMetrics>,
    ) -> Self {
        let request_id = RequestId::new();
        let observation = Arc::new(RequestObservationContext::new_with_process_metrics(
            request_id.clone(),
            downstream_protocol,
            process_metrics,
        ));
        Self::from_parts(headers, request_id, observation)
    }

    #[cfg(test)]
    pub(crate) fn from_headers_with_test_observer(
        headers: &HeaderMap,
        observer: TestEventObserver,
    ) -> Self {
        Self::from_headers_with_test_observer_and_process_metrics(
            headers,
            DownstreamProtocol::Openai,
            Arc::new(ProcessMetrics::new(false)),
            observer,
        )
    }

    #[cfg(test)]
    pub(crate) fn from_headers_with_test_observer_and_process_metrics(
        headers: &HeaderMap,
        downstream_protocol: DownstreamProtocol,
        process_metrics: Arc<ProcessMetrics>,
        observer: TestEventObserver,
    ) -> Self {
        let request_id = RequestId::new();
        let observation = Arc::new(
            RequestObservationContext::with_test_observer_and_process_metrics(
                request_id.clone(),
                downstream_protocol,
                process_metrics,
                observer,
            ),
        );
        Self::from_parts(headers, request_id, observation)
    }

    fn from_parts(
        headers: &HeaderMap,
        request_id: RequestId,
        observation: Arc<RequestObservationContext>,
    ) -> Self {
        Self {
            request_id,
            observation,
            client_request_id: ClientRequestId::from_headers(headers),
            received_at_ms: Utc::now().timestamp_millis(),
            received_at_instant: Instant::now(),
            response_visibility: ResponseVisibilityTracker::new(),
            request_control: OnceLock::new(),
            evidence: OnceLock::new(),
            route_metadata: OnceLock::new(),
        }
    }

    pub(crate) fn observation(&self) -> Arc<RequestObservationContext> {
        Arc::clone(&self.observation)
    }

    pub(crate) fn attach_request_control(&self, control: ProxyRequestControl) -> bool {
        self.request_control.set(control).is_ok()
    }

    pub(crate) fn request_control(&self) -> Option<ProxyRequestControl> {
        self.request_control.get().cloned()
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
    use std::sync::Arc;

    use axum::http::{HeaderMap, HeaderValue};
    use uuid::Version;

    use super::{
        ClientRequestId, MAX_CLIENT_REQUEST_ID_LEN, ProxyRequestContext, ProxyRouteMetadata,
        RequestId, X_CLIENT_REQUEST_ID,
    };
    use {
        crate::proxy::ResponseVisibility,
        cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType},
        cyder_domain::enums::{DownstreamProtocol, RequestOperation, RequestStreamMode},
    };

    const OPENAI_CHAT_API: ChannelApiIdentity = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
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
            context.observation().request_id(),
            context.request_id.as_str()
        );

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
            operation: Some(RequestOperation::Conversation),
            downstream_protocol: DownstreamProtocol::Responses,
            initial_stream_mode: RequestStreamMode::Unknown,
        };

        assert!(context.attach_route_metadata(metadata));
        assert_eq!(context.route_metadata(), Some(metadata));
        assert!(!context.attach_route_metadata(ProxyRouteMetadata {
            operation: None,
            downstream_protocol: DownstreamProtocol::Openai,
            initial_stream_mode: RequestStreamMode::NonStreaming,
        }));
    }

    #[tokio::test]
    async fn request_owned_spawn_explicitly_reenters_the_same_observation_scope() {
        let context = ProxyRequestContext::from_headers(&HeaderMap::new());
        let observation = context.observation();
        observation
            .attach_api_key(11)
            .expect("API key identity should attach");
        observation
            .attach_execution_target(Some(21), 31, 41, OPENAI_CHAT_API)
            .expect("execution target identity should attach");
        observation
            .attach_provider_credential(61)
            .expect("provider credential identity should attach");
        let spawned_observation = Arc::clone(&observation);

        let rendered = tokio::spawn(crate::logging::with_request_observation_scope(
            spawned_observation,
            async move { crate::__event_message!("proxy.spawned_work").to_string() },
        ))
        .await
        .expect("request-owned task should join");

        assert_eq!(
            rendered,
            format!(
                "event=proxy.spawned_work request_id={} api_key_id=11 logical_model_id=21 provider_id=31 model_id=41 channel_type=OPENAI channel_api_id=chat_completions provider_api_key_id=61",
                context.request_id
            )
        );
    }
}
