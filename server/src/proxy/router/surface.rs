use super::lifecycle_body::guard_response_body;
#[cfg(test)]
use super::resolution::fixed_proxy_surface;
use super::resolution::{ResolvedProxySurface, SurfaceSelectionError, resolve_proxy_surface};
use super::*;
#[cfg(test)]
use crate::proxy::ProxyCancellationContext;
use crate::service::lifecycle::ProxyRequestRegistrationError;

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
        let error_code = if let Some(control) = self.request_context.request_control() {
            let cancellation = control.cancellation();
            cancellation.cancel_now("Client disconnected before proxy request completed.");
            if cancellation.cancellation_cause().is_none() {
                return;
            }
            cancellation
                .cancellation_error_now(ExecutionStage::Receive, ResponseVisibility::NotVisible)
                .code()
        } else {
            ProxyErrorCode::ClientCancelledError
        };
        self.request_context
            .observation()
            .complete(&crate::logging::RequestCompletionFacts {
                request_status: cyder_domain::enums::RequestRecordStatus::Cancelled,
                stage: ExecutionStage::Receive,
                duration_ms: request_duration_ms(&self.request_context),
                downstream_protocol: self.downstream_protocol,
                operation: route_metadata.and_then(|metadata| metadata.operation),
                requested_response_mode: route_metadata
                    .map(|metadata| metadata.initial_stream_mode),
                actual_response_mode: Some(cyder_domain::enums::ActualResponseMode::NotFormed),
                downstream_http_status: None,
                response_visibility: Some(self.request_context.response_visibility.current()),
                upstream_protocol: None,
                error_code: Some(crate::logging::RequestCompletionError::Proxy(error_code)),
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
    resolution_mode: SurfaceResolutionMode,
    client_identity_resolver: Arc<ClientIdentityResolver>,
    process_metrics: Arc<ProcessMetrics>,
    lifecycle: Arc<AppLifecycle>,
}

#[derive(Clone, Copy)]
enum SurfaceResolutionMode {
    #[cfg(test)]
    Fixed(DownstreamProtocol),
    Dynamic,
}

impl ProtocolSurface {
    #[cfg(test)]
    pub(super) fn new(
        downstream_protocol: DownstreamProtocol,
        client_identity_resolver: Arc<ClientIdentityResolver>,
        process_metrics: Arc<ProcessMetrics>,
        lifecycle: Arc<AppLifecycle>,
    ) -> Self {
        Self {
            resolution_mode: SurfaceResolutionMode::Fixed(downstream_protocol),
            client_identity_resolver,
            process_metrics,
            lifecycle,
        }
    }

    pub(super) fn dynamic(
        client_identity_resolver: Arc<ClientIdentityResolver>,
        process_metrics: Arc<ProcessMetrics>,
        lifecycle: Arc<AppLifecycle>,
    ) -> Self {
        Self {
            resolution_mode: SurfaceResolutionMode::Dynamic,
            client_identity_resolver,
            process_metrics,
            lifecycle,
        }
    }

    pub(super) fn bind(self, router: StateRouter) -> StateRouter {
        let resolution_mode = self.resolution_mode;
        let resolver = self.client_identity_resolver;
        let process_metrics = self.process_metrics;
        let lifecycle = self.lifecycle;

        router
            .layer(middleware::from_fn(resolution_error_middleware))
            .layer(middleware::from_fn(move |request, next| {
                let lifecycle = Arc::clone(&lifecycle);
                async move {
                    let downstream_protocol = resolved_protocol(&request);
                    request_lifecycle_middleware(lifecycle, downstream_protocol, request, next)
                        .await
                }
            }))
            .layer(public_proxy_cors_layer())
            .layer(middleware::from_fn(move |request, next| {
                let resolver = Arc::clone(&resolver);
                async move {
                    let downstream_protocol = resolved_protocol(&request);
                    proxy_client_identity_middleware(resolver, downstream_protocol, request, next)
                        .await
                }
            }))
            .layer(middleware::from_fn(move |request, next| {
                let process_metrics = Arc::clone(&process_metrics);
                async move {
                    let downstream_protocol = resolved_protocol(&request);
                    request_identity_middleware(downstream_protocol, process_metrics, request, next)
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
            .layer(middleware::from_fn(move |request, next| async move {
                resolution_middleware(resolution_mode, request, next).await
            }))
    }
}

fn resolved_protocol(request: &Request<Body>) -> DownstreamProtocol {
    request
        .extensions()
        .get::<ResolvedProxySurface>()
        .expect("proxy surface resolution must precede request identity")
        .protocol
}

async fn resolution_middleware(
    mode: SurfaceResolutionMode,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    let raw_query = request.uri().query().unwrap_or_default();
    let resolution = match mode {
        #[cfg(test)]
        SurfaceResolutionMode::Fixed(protocol) => fixed_proxy_surface(protocol, raw_query),
        SurfaceResolutionMode::Dynamic => resolve_proxy_surface(
            request.method(),
            request.uri().path(),
            request.headers(),
            raw_query,
        ),
    };
    request.extensions_mut().insert(resolution);
    next.run(request).await
}

async fn resolution_error_middleware(request: Request<Body>, next: Next) -> Response {
    let resolved = request
        .extensions()
        .get::<ResolvedProxySurface>()
        .expect("proxy surface resolution must precede error adaptation");
    let Some(error) = resolved.selection_error else {
        return next.run(request).await;
    };
    let context = request
        .extensions()
        .get::<Arc<ProxyRequestContext>>()
        .cloned()
        .expect("request identity must precede resolution error adaptation");
    let (public_message, operator_message) = match error {
        SurfaceSelectionError::InvalidQuery => (
            "The request query parameters are invalid.",
            "proxy query decoding failed",
        ),
        SurfaceSelectionError::ConflictingDirectoryHints => (
            "The model directory protocol hints conflict.",
            "conflicting model directory protocol hints",
        ),
    };
    ProtocolErrorResponseAdapter::for_request(resolved.protocol, context).proxy_error_response(
        ProxyError::gateway(
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            Some(public_message.to_owned()),
            operator_message,
        ),
    )
}

async fn request_lifecycle_middleware(
    lifecycle: Arc<AppLifecycle>,
    downstream_protocol: DownstreamProtocol,
    mut request: Request<Body>,
    next: Next,
) -> Response {
    let request_context = request
        .extensions()
        .get::<Arc<ProxyRequestContext>>()
        .cloned()
        .expect("request identity middleware must run before request lifecycle middleware");
    let guard = match lifecycle.register_proxy_request() {
        Ok(guard) => guard,
        Err(ProxyRequestRegistrationError::ShuttingDown(_)) => {
            return ProtocolErrorResponseAdapter::for_request(downstream_protocol, request_context)
                .proxy_error_response(ProxyError::gateway_shutdown(
                    ExecutionStage::Receive,
                    ResponseVisibility::NotVisible,
                ));
        }
    };
    #[cfg(test)]
    let request_control = request
        .extensions()
        .get::<ProxyCancellationContext>()
        .cloned()
        .map(|cancellation| {
            ProxyRequestControl::with_test_cancellation(guard.clone(), cancellation)
        })
        .unwrap_or_else(|| ProxyRequestControl::new(guard.clone()));
    #[cfg(not(test))]
    let request_control = ProxyRequestControl::new(guard.clone());
    let attached = request_context.attach_request_control(request_control.clone());
    debug_assert!(
        attached,
        "request lifecycle control must attach exactly once"
    );
    request.extensions_mut().insert(request_control);

    guard_response_body(next.run(request).await, guard)
}

pub(crate) fn public_proxy_cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(Any)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers(AllowHeaders::mirror_request())
        .expose_headers(Any)
        .max_age(Duration::from_secs(600))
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
                    operation: route_metadata.and_then(|metadata| metadata.operation),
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
    use std::{
        future::pending,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use axum::{
        Router,
        body::to_bytes,
        http::{HeaderMap, Request},
        middleware,
        routing::get,
    };
    use tokio::sync::{Notify, oneshot};
    use tower::ServiceExt;

    use super::*;
    use crate::{
        config::ShutdownConfig,
        service::{
            lifecycle::{
                AppLifecycle, CriticalTaskFault, RequestCancellationCause, ShutdownCause,
                TaskFailureCategory, TaskId, WorkerPolicy,
            },
            metrics::process::PrometheusExporter,
        },
    };

    fn lifecycle() -> Arc<AppLifecycle> {
        Arc::new(AppLifecycle::new(
            WorkerPolicy::default(),
            ShutdownConfig::default(),
        ))
    }

    fn tracked_app(router: Router, lifecycle: Arc<AppLifecycle>) -> Router {
        let process_metrics = Arc::new(ProcessMetrics::new(true));
        router
            .layer(middleware::from_fn(move |request, next| {
                let lifecycle = Arc::clone(&lifecycle);
                async move {
                    request_lifecycle_middleware(
                        lifecycle,
                        DownstreamProtocol::Openai,
                        request,
                        next,
                    )
                    .await
                }
            }))
            .layer(middleware::from_fn(move |request, next| {
                let process_metrics = Arc::clone(&process_metrics);
                async move {
                    request_identity_middleware(
                        DownstreamProtocol::Openai,
                        process_metrics,
                        request,
                        next,
                    )
                    .await
                }
            }))
    }

    #[tokio::test]
    async fn dropping_handler_future_completes_pre_evidence_observation() {
        let entered = Arc::new(Notify::new());
        let handler_entered = Arc::clone(&entered);
        let lifecycle = lifecycle();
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
            .layer(middleware::from_fn({
                let lifecycle = Arc::clone(&lifecycle);
                move |request, next| {
                    let lifecycle = Arc::clone(&lifecycle);
                    async move {
                        request_lifecycle_middleware(
                            lifecycle,
                            DownstreamProtocol::Openai,
                            request,
                            next,
                        )
                        .await
                    }
                }
            }))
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
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 1);
        task.abort();
        let error = task.await.expect_err("request task should be cancelled");
        assert!(error.is_cancelled());
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);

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

    #[test]
    fn pre_evidence_drop_preserves_gateway_shutdown_classification() {
        let lifecycle = lifecycle();
        let observer = crate::logging::TestEventObserver::default();
        let request_context = Arc::new(
            ProxyRequestContext::from_headers_with_test_observer_and_process_metrics(
                &HeaderMap::new(),
                DownstreamProtocol::Openai,
                Arc::new(ProcessMetrics::new(false)),
                observer.clone(),
            ),
        );
        let guard = lifecycle.register_proxy_request().unwrap();
        assert!(request_context.attach_request_control(ProxyRequestControl::new(guard)));
        let finalizer = RequestObservationDropFinalizer::new(
            Arc::clone(&request_context),
            DownstreamProtocol::Openai,
        );
        lifecycle.begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        }));

        drop(finalizer);

        let completions = observer.events_for("proxy.request_completed");
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].field("request_status"), Some("CANCELLED"));
        assert_eq!(
            completions[0].field("error_code"),
            Some("gateway_shutdown_error")
        );
        assert_eq!(completions[0].field("stage"), Some("receive"));
        assert_eq!(
            completions[0].field("response_visibility"),
            Some("not_visible")
        );
    }

    #[tokio::test]
    async fn response_guard_stays_registered_until_body_eof() {
        let lifecycle = lifecycle();
        let app = tracked_app(
            Router::new().route(
                "/",
                get(|| async {
                    Response::builder()
                        .status(axum::http::StatusCode::ACCEPTED)
                        .header("x-handler-header", "preserved")
                        .body(Body::from("complete"))
                        .unwrap()
                }),
            ),
            Arc::clone(&lifecycle),
        );

        let response = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::ACCEPTED);
        assert_eq!(response.headers()["x-handler-header"], "preserved");
        assert!(response.headers().contains_key(&X_REQUEST_ID));
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 1);
        assert_eq!(
            to_bytes(response.into_body(), usize::MAX).await.unwrap(),
            "complete"
        );
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
    }

    #[tokio::test]
    async fn draining_rejection_never_enters_the_inner_pipeline() {
        let lifecycle = lifecycle();
        lifecycle.begin_shutdown(ShutdownCause::ExternalSignal);
        let calls = Arc::new(AtomicUsize::new(0));
        let app = tracked_app(
            Router::new().route(
                "/",
                get({
                    let calls = Arc::clone(&calls);
                    move || {
                        let calls = Arc::clone(&calls);
                        async move {
                            calls.fetch_add(1, Ordering::AcqRel);
                            "must not run"
                        }
                    }
                }),
            ),
            Arc::clone(&lifecycle),
        );
        let observer = crate::logging::TestEventObserver::default();
        let mut request = Request::builder().uri("/").body(Body::empty()).unwrap();
        request.extensions_mut().insert(observer.clone());

        let response = app.oneshot(request).await.unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(calls.load(Ordering::Acquire), 0);
        assert!(response.headers().contains_key(&X_REQUEST_ID));
        to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let completions = observer.events_for("proxy.request_completed");
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].field("request_status"), Some("CANCELLED"));
        assert_eq!(
            completions[0].field("error_code"),
            Some("gateway_shutdown_error")
        );
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
    }

    #[tokio::test]
    async fn handler_panic_drops_registration_exactly_once() {
        let lifecycle = lifecycle();
        let app = tracked_app(
            Router::new().route(
                "/",
                get(|| async {
                    panic!("handler panic payload must remain private");
                    #[allow(unreachable_code)]
                    "never"
                }),
            ),
            Arc::clone(&lifecycle),
        );

        let task = tokio::spawn(async move {
            app.oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
                .await
        });
        assert!(task.await.expect_err("handler should panic").is_panic());
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
    }

    #[tokio::test]
    async fn force_broadcast_wakes_pre_dispatch_handler() {
        let lifecycle = lifecycle();
        let entered = Arc::new(Notify::new());
        let app = tracked_app(
            Router::new().route(
                "/",
                get({
                    let entered = Arc::clone(&entered);
                    move |request: Request<Body>| {
                        let entered = Arc::clone(&entered);
                        async move {
                            let cancellation = request
                                .extensions()
                                .get::<ProxyRequestControl>()
                                .expect("surface must inject request control")
                                .cancellation();
                            entered.notify_one();
                            match cancellation.cancelled().await {
                                RequestCancellationCause::GatewayShutdown => "gateway",
                                RequestCancellationCause::ClientDisconnected => "client",
                            }
                        }
                    }
                }),
            ),
            Arc::clone(&lifecycle),
        );
        let task = tokio::spawn(async move {
            app.oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
                .await
                .unwrap()
        });
        entered.notified().await;
        lifecycle.begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        }));

        let response = task.await.unwrap();
        assert_eq!(
            to_bytes(response.into_body(), usize::MAX).await.unwrap(),
            "gateway"
        );
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
    }

    #[tokio::test]
    async fn client_first_cancellation_is_not_overwritten_by_force_broadcast() {
        let lifecycle = lifecycle();
        let (control_sender, control_receiver) = oneshot::channel();
        let control_sender = Arc::new(std::sync::Mutex::new(Some(control_sender)));
        let release = Arc::new(Notify::new());
        let app = tracked_app(
            Router::new().route(
                "/",
                get({
                    let control_sender = Arc::clone(&control_sender);
                    let release = Arc::clone(&release);
                    move |request: Request<Body>| {
                        let control_sender = Arc::clone(&control_sender);
                        let release = Arc::clone(&release);
                        async move {
                            let cancellation = request
                                .extensions()
                                .get::<ProxyRequestControl>()
                                .expect("surface must inject request control")
                                .cancellation();
                            control_sender
                                .lock()
                                .unwrap()
                                .take()
                                .unwrap()
                                .send(cancellation.clone())
                                .unwrap();
                            let cause = cancellation.cancelled().await;
                            release.notified().await;
                            match cause {
                                RequestCancellationCause::ClientDisconnected => "client",
                                RequestCancellationCause::GatewayShutdown => "gateway",
                            }
                        }
                    }
                }),
            ),
            Arc::clone(&lifecycle),
        );
        let task = tokio::spawn(async move {
            app.oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
                .await
                .unwrap()
        });
        let cancellation = control_receiver.await.unwrap();
        cancellation.cancel_now("client closed socket");
        lifecycle.begin_shutdown(ShutdownCause::CriticalTask(CriticalTaskFault {
            task_id: TaskId::RequestEvidencePersistence,
            category: TaskFailureCategory::Panic,
        }));
        assert_eq!(
            cancellation.cancellation_cause(),
            Some(RequestCancellationCause::ClientDisconnected)
        );
        release.notify_one();

        let response = task.await.unwrap();
        assert_eq!(
            to_bytes(response.into_body(), usize::MAX).await.unwrap(),
            "client"
        );
        assert_eq!(lifecycle.lifecycle_snapshot().proxy_requests.active, 0);
    }
}
