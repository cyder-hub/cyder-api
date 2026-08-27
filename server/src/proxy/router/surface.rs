use super::*;

#[derive(Clone)]
pub(super) struct ProtocolSurface {
    downstream_protocol: DownstreamProtocol,
    client_identity_resolver: Arc<ClientIdentityResolver>,
}

impl ProtocolSurface {
    pub(super) fn new(
        downstream_protocol: DownstreamProtocol,
        client_identity_resolver: Arc<ClientIdentityResolver>,
    ) -> Self {
        Self {
            downstream_protocol,
            client_identity_resolver,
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
            .layer(middleware::from_fn(request_identity_middleware))
    }
}

async fn request_identity_middleware(mut request: Request<Body>, next: Next) -> Response {
    let request_context = Arc::new(ProxyRequestContext::from_headers(request.headers()));
    let request_uri = request
        .extensions()
        .get::<OriginalUri>()
        .map(|uri| &uri.0)
        .unwrap_or_else(|| request.uri());
    let request_path = request_uri.path().to_string();
    let query_param_count = request_uri
        .query()
        .map(|query| {
            query
                .split('&')
                .filter(|parameter| !parameter.is_empty())
                .count()
        })
        .unwrap_or_default();
    let request_id = request_context.request_id.to_string();
    request
        .extensions_mut()
        .insert(Arc::clone(&request_context));

    crate::logging::with_request_id_scope(request_id, async move {
        crate::debug_event!(
            "proxy.request_received",
            request_path = &request_path,
            query_param_count = query_param_count,
            client_request_id = &request_context.client_request_id,
        );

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

        crate::debug_event!(
            "proxy.response_ready",
            status_code = response.status().as_u16(),
            duration_ms = chrono::Utc::now()
                .timestamp_millis()
                .saturating_sub(request_context.received_at_ms),
        );
        response
    })
    .await
}
