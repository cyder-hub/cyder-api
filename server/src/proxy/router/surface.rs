use super::*;

/// Owns terminal observation while a request has not formed Request Evidence yet.
/// Once Evidence exists, its request-scoped finalizer owns cancellation instead.
struct RequestObservationDropFinalizer {
    request_context: Arc<ProxyRequestContext>,
    downstream_protocol: DownstreamProtocol,
    armed: bool,
}

impl RequestObservationDropFinalizer {
    fn new(
        request_context: Arc<ProxyRequestContext>,
        downstream_protocol: DownstreamProtocol,
    ) -> Self {
        Self {
            request_context,
            downstream_protocol,
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RequestObservationDropFinalizer {
    fn drop(&mut self) {
        if !self.armed || self.request_context.evidence().is_some() {
            return;
        }

        let route_metadata = self.request_context.route_metadata();
        self.request_context
            .observation()
            .complete(&crate::logging::RequestCompletionFacts {
                request_status: cyder_domain::enums::RequestRecordStatus::Cancelled,
                stage: ExecutionStage::Receive,
                duration_ms: request_duration_ms(&self.request_context),
                downstream_protocol: self.downstream_protocol,
                operation: route_metadata.map(|metadata| metadata.operation),
                requested_response_mode: route_metadata
                    .map(|metadata| metadata.initial_stream_mode),
                actual_response_mode: Some(cyder_domain::enums::ActualResponseMode::NotFormed),
                downstream_http_status: None,
                response_visibility: Some(self.request_context.response_visibility.current()),
                upstream_protocol: None,
                error_code: Some(crate::logging::RequestCompletionError::Proxy(
                    ProxyErrorCode::ClientCancelledError,
                )),
            });
    }
}

fn request_duration_ms(request_context: &ProxyRequestContext) -> i64 {
    request_context
        .received_at_instant
        .elapsed()
        .as_millis()
        .min(i64::MAX as u128) as i64
}

#[derive(Clone)]
pub(super) struct ProtocolSurface {
    downstream_protocol: DownstreamProtocol,
    client_identity_resolver: Arc<ClientIdentityResolver>,
    process_metrics: Arc<ProcessMetrics>,
}

impl ProtocolSurface {
    pub(super) fn new(
        downstream_protocol: DownstreamProtocol,
        client_identity_resolver: Arc<ClientIdentityResolver>,
        process_metrics: Arc<ProcessMetrics>,
    ) -> Self {
        Self {
            downstream_protocol,
            client_identity_resolver,
            process_metrics,
        }
    }

    pub(super) fn bind(self, router: StateRouter) -> StateRouter {
        let cors = CorsLayer::new()
            .allow_origin(Any)
            .allow_methods([Method::GET, Method::POST])
            .allow_headers(AllowHeaders::mirror_request())
            .expose_headers(Any)
            .max_age(Duration::from_secs(600));
        let downstream_protocol = self.downstream_protocol;
        let resolver = self.client_identity_resolver;
        let process_metrics = self.process_metrics;

        router
            .layer(cors)
            .layer(middleware::from_fn(move |request, next| {
                let resolver = Arc::clone(&resolver);
                async move {
                    proxy_client_identity_middleware(resolver, downstream_protocol, request, next)
                        .await
                }
            }))
            .layer(SetResponseHeaderLayer::overriding(
                CACHE_CONTROL,
                HeaderValue::from_static("no-store"),
            ))
            .layer(SetResponseHeaderLayer::overriding(
                HeaderName::from_static("x-content-type-options"),
                HeaderValue::from_static("nosniff"),
            ))
            .layer(middleware::from_fn(move |request, next| {
                let process_metrics = Arc::clone(&process_metrics);
                async move {
                    request_identity_middleware(downstream_protocol, process_metrics, request, next)
                        .await
                }
            }))
    }
}

async fn request_identity_middleware(
    downstream_protocol: DownstreamProtocol,
    process_metrics: Arc<ProcessMetrics>,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    #[cfg(test)]
    let test_observer = request
        .extensions()
        .get::<crate::logging::TestEventObserver>()
        .cloned();
    #[cfg(test)]
    let request_context = Arc::new(match test_observer {
        Some(observer) => ProxyRequestContext::from_headers_with_test_observer_and_process_metrics(
            request.headers(),
            downstream_protocol,
            Arc::clone(&process_metrics),
            observer,
        ),
        None => ProxyRequestContext::from_headers_with_process_metrics(
            request.headers(),
            downstream_protocol,
            Arc::clone(&process_metrics),
        ),
    });
    #[cfg(not(test))]
    let request_context = Arc::new(ProxyRequestContext::from_headers_with_process_metrics(
        request.headers(),
        downstream_protocol,
        process_metrics,
    ));
    let request_uri = request
        .extensions()
        .get::<OriginalUri>()
        .map(|uri| &uri.0)
        .unwrap_or_else(|| request.uri());
    let query_param_count = request_uri
        .query()
        .map(|query| {
            query
                .split('&')
                .filter(|parameter| !parameter.is_empty())
                .count()
        })
        .unwrap_or_default();
    let observation = request_context.observation();
    request
        .extensions_mut()
        .insert(Arc::clone(&request_context));

    crate::logging::with_request_observation_scope(observation, async move {
        crate::logging::log_structured_event(
            crate::logging::StructuredEventLevel::Debug,
            "proxy.request_received",
            &[
                (
                    "downstream_protocol",
                    Some(crate::logging::downstream_protocol_name(downstream_protocol).to_string()),
                ),
                ("query_param_count", Some(query_param_count.to_string())),
            ],
        );

        let mut drop_finalizer =
            RequestObservationDropFinalizer::new(Arc::clone(&request_context), downstream_protocol);
        let mut response = next.run(request).await;
        response.headers_mut().insert(
            &X_REQUEST_ID,
            HeaderValue::from_str(request_context.request_id.as_str())
                .expect("generated request id must be a valid header value"),
        );
        response.headers_mut().remove(&X_CLIENT_REQUEST_ID);
        if let Some(client_request_id) = &request_context.client_request_id {
            response.headers_mut().insert(
                &X_CLIENT_REQUEST_ID,
                HeaderValue::from_str(client_request_id.as_str())
                    .expect("validated client request id must be a valid header value"),
            );
        }

        if request_context.evidence().is_none() {
            let route_metadata = request_context.route_metadata();
            let response_status = response.status();
            request_context
                .observation()
                .complete(&crate::logging::RequestCompletionFacts {
                    request_status: if response_status.is_success()
                        || response_status.is_redirection()
                    {
                        cyder_domain::enums::RequestRecordStatus::Success
                    } else {
                        cyder_domain::enums::RequestRecordStatus::Error
                    },
                    stage: if response_status.is_success() || response_status.is_redirection() {
                        ExecutionStage::DownstreamSend
                    } else {
                        ExecutionStage::Receive
                    },
                    duration_ms: request_duration_ms(&request_context),
                    downstream_protocol,
                    operation: route_metadata.map(|metadata| metadata.operation),
                    requested_response_mode: route_metadata
                        .map(|metadata| metadata.initial_stream_mode),
                    actual_response_mode: Some(
                        cyder_domain::enums::ActualResponseMode::NonStreaming,
                    ),
                    downstream_http_status: Some(response_status.as_u16()),
                    response_visibility: Some(request_context.response_visibility.current()),
                    upstream_protocol: None,
                    error_code: None,
                });
        }
        drop_finalizer.disarm();

        crate::logging::log_structured_event(
            crate::logging::StructuredEventLevel::Debug,
            "proxy.http_response_ready",
            &[
                (
                    "downstream_protocol",
                    Some(crate::logging::downstream_protocol_name(downstream_protocol).to_string()),
                ),
                (
                    "downstream_http_status",
                    Some(response.status().as_u16().to_string()),
                ),
                (
                    "duration_ms",
                    Some(
                        chrono::Utc::now()
                            .timestamp_millis()
                            .saturating_sub(request_context.received_at_ms)
                            .to_string(),
                    ),
                ),
            ],
        );
        response
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::{future::pending, sync::Arc};

    use axum::{Router, http::Request, middleware, routing::get};
    use tokio::sync::Notify;
    use tower::ServiceExt;

    use super::*;
    use crate::service::metrics::process::PrometheusExporter;

    #[tokio::test]
    async fn dropping_handler_future_completes_pre_evidence_observation() {
        let entered = Arc::new(Notify::new());
        let handler_entered = Arc::clone(&entered);
        let process_metrics = Arc::new(ProcessMetrics::new(true));
        let middleware_metrics = Arc::clone(&process_metrics);
        let app = Router::new()
            .route(
                "/",
                get(move || {
                    let handler_entered = Arc::clone(&handler_entered);
                    async move {
                        handler_entered.notify_one();
                        pending::<Response>().await
                    }
                }),
            )
            .layer(middleware::from_fn(move |request, next| {
                let process_metrics = Arc::clone(&middleware_metrics);
                async move {
                    request_identity_middleware(
                        DownstreamProtocol::Openai,
                        process_metrics,
                        request,
                        next,
                    )
                    .await
                }
            }));
        let observer = crate::logging::TestEventObserver::default();
        let mut request = Request::builder()
            .uri("/")
            .body(Body::empty())
            .expect("request should build");
        request.extensions_mut().insert(observer.clone());

        let task = tokio::spawn(async move { app.oneshot(request).await });
        entered.notified().await;
        task.abort();
        let error = task.await.expect_err("request task should be cancelled");
        assert!(error.is_cancelled());

        let completions = observer.events_for("proxy.request_completed");
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].field("request_status"), Some("CANCELLED"));
        assert_eq!(completions[0].field("stage"), Some("receive"));
        assert_eq!(
            completions[0].field("actual_response_mode"),
            Some("NOT_FORMED")
        );
        assert_eq!(
            completions[0].field("response_visibility"),
            Some("not_visible")
        );
        assert_eq!(
            completions[0].field("error_code"),
            Some("client_cancelled_error")
        );
        assert_eq!(completions[0].field("downstream_http_status"), None);
        assert!(observer.events_for("proxy.http_response_ready").is_empty());

        let body = PrometheusExporter::from_process_metrics(&process_metrics)
            .expect("enabled metrics should build an exporter")
            .encode()
            .expect("metrics should encode");
        assert!(
            body.contains(
                "cyder_api_proxy_requests_started_total{downstream_protocol=\"openai\"} 1"
            )
        );
        assert!(body.contains(
            "cyder_api_proxy_requests_completed_total{downstream_protocol=\"openai\",operation=\"unresolved\",status=\"cancelled\",stage=\"receive\"} 1"
        ));
        assert!(body.contains(
            "cyder_api_proxy_request_duration_seconds_count{downstream_protocol=\"openai\",operation=\"unresolved\",status=\"cancelled\"} 1"
        ));
        assert!(
            body.contains("cyder_api_proxy_requests_in_flight{downstream_protocol=\"openai\"} 0")
        );
    }
}
