use super::*;

struct QueryParams(HashMap<String, String>);

impl<'de> Deserialize<'de> for QueryParams {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let params = HashMap::<String, String>::deserialize(deserializer)?;
        if params
            .iter()
            .any(|(key, value)| key.contains('\0') || value.contains('\0'))
        {
            return Err(D::Error::custom("query parameters must not contain NUL"));
        }
        Ok(Self(params))
    }
}

fn protocol_adapter(
    request: &Request<Body>,
    downstream_protocol: DownstreamProtocol,
) -> ProtocolErrorResponseAdapter {
    let request_context = request
        .extensions()
        .get::<Arc<ProxyRequestContext>>()
        .expect("protocol surface must run after request identity middleware");
    ProtocolErrorResponseAdapter::for_request(downstream_protocol, Arc::clone(request_context))
}

fn adapt_handler_result(
    adapter: ProtocolErrorResponseAdapter,
    result: Result<Response<Body>, ProxyError>,
) -> Response<Body> {
    match result {
        Ok(response) => response,
        Err(error) => adapter.proxy_error_response(error),
    }
}

fn extractor_rejection_error(kind: &'static str) -> ProxyError {
    let (public_message, operator_message) = match kind {
        "query" => (
            "The request query parameters are invalid.",
            "query parameter extraction failed",
        ),
        "path" => (
            "The request path parameters are invalid.",
            "path parameter extraction failed",
        ),
        _ => unreachable!("extractor rejection kind must be query or path"),
    };
    ProxyError::gateway(
        ProxyErrorCode::InvalidRequestError,
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        Some(public_message.to_string()),
        operator_message,
    )
}

fn generation_route(downstream_protocol: DownstreamProtocol) -> MethodRouter<Arc<AppState>> {
    post(
        move |State(app_state),
              query: Result<Query<QueryParams>, QueryRejection>,
              request: Request<Body>| async move {
            let adapter = protocol_adapter(&request, downstream_protocol);
            let result = match query {
                Ok(Query(QueryParams(query_params))) => {
                    unified_proxy_handler(app_state, query_params, downstream_protocol, request)
                        .await
                }
                Err(_) => Err(extractor_rejection_error("query")),
            };
            adapt_handler_result(adapter, result)
        },
    )
}

fn openai_utility_route(
    downstream_path: &'static str,
    request_operation: RequestOperation,
) -> MethodRouter<Arc<AppState>> {
    post(
        move |State(app_state),
              query: Result<Query<QueryParams>, QueryRejection>,
              request: Request<Body>| async move {
            let adapter = protocol_adapter(&request, DownstreamProtocol::Openai);
            let result = match query {
                Ok(Query(QueryParams(params))) => {
                    openai_utility_handler(
                        app_state,
                        params,
                        request,
                        downstream_path,
                        request_operation,
                    )
                    .await
                }
                Err(_) => Err(extractor_rejection_error("query")),
            };
            adapt_handler_result(adapter, result)
        },
    )
}

fn images_route(operation: RequestOperation) -> MethodRouter<Arc<AppState>> {
    post(
        move |State(app_state),
              query: Result<Query<QueryParams>, QueryRejection>,
              request: Request<Body>| async move {
            let adapter = protocol_adapter(&request, DownstreamProtocol::Openai);
            let result = match query {
                Ok(Query(QueryParams(params))) => {
                    images_proxy_handler(app_state, params, request, operation).await
                }
                Err(_) => Err(extractor_rejection_error("query")),
            };
            adapt_handler_result(adapter, result)
        },
    )
}

fn models_route(downstream_protocol: DownstreamProtocol) -> MethodRouter<Arc<AppState>> {
    get(
        move |State(app_state),
              query: Result<Query<QueryParams>, QueryRejection>,
              request: Request<Body>| async move {
            let adapter = protocol_adapter(&request, downstream_protocol);
            let result = match query {
                Ok(Query(QueryParams(params))) => {
                    list_models_handler(app_state, params, request, downstream_protocol).await
                }
                Err(_) => Err(extractor_rejection_error("query")),
            };
            adapt_handler_result(adapter, result)
        },
    )
}

fn add_generation_routes(
    router: StateRouter,
    downstream_protocol: DownstreamProtocol,
    paths: &[&'static str],
) -> StateRouter {
    paths.iter().fold(router, |router, path| {
        router.route(path, generation_route(downstream_protocol))
    })
}

fn add_openai_utility_routes(
    router: StateRouter,
    paths: &[(&'static str, &'static str, RequestOperation)],
) -> StateRouter {
    paths.iter().fold(
        router,
        |router, (route_path, downstream_path, operation)| {
            router.route(
                route_path,
                openai_utility_route(downstream_path, *operation),
            )
        },
    )
}

fn nest_router_variants(
    router: StateRouter,
    include_root_routes: bool,
    version_prefixes: &[&'static str],
    downstream_protocol: DownstreamProtocol,
) -> StateRouter {
    let router = configure_protocol_rejections(router, downstream_protocol);
    let router_variants = version_prefixes
        .iter()
        .fold(create_state_router(), |router_variants, version_prefix| {
            router_variants.nest(version_prefix, router.clone())
        });

    let router = if include_root_routes {
        router_variants.merge(router)
    } else {
        router_variants
    };
    configure_protocol_rejections(router, downstream_protocol)
}

fn configure_protocol_rejections(
    router: StateRouter,
    downstream_protocol: DownstreamProtocol,
) -> StateRouter {
    router
        .fallback(move |request: Request<Body>| async move {
            protocol_adapter(&request, downstream_protocol)
                .router_rejection_response(RouterRejection::RouteNotFound)
        })
        .method_not_allowed_fallback(move |request: Request<Body>| async move {
            protocol_adapter(&request, downstream_protocol)
                .router_rejection_response(RouterRejection::MethodNotAllowed)
        })
}

pub(super) fn create_openai_router() -> StateRouter {
    let router = add_generation_routes(
        create_state_router(),
        DownstreamProtocol::Openai,
        &["/chat/completions"],
    );
    let router = add_openai_utility_routes(
        router,
        &[
            ("/embeddings", "embeddings", RequestOperation::Embedding),
            ("/rerank", "rerank", RequestOperation::Rerank),
        ],
    )
    .route(
        "/images/generations",
        images_route(RequestOperation::ImageGeneration),
    )
    .route("/images/edits", images_route(RequestOperation::ImageEdit))
    .route("/models", models_route(DownstreamProtocol::Openai));

    nest_router_variants(router, true, &["/v1"], DownstreamProtocol::Openai)
}

pub(super) fn create_anthropic_router() -> StateRouter {
    let router = add_generation_routes(
        create_state_router(),
        DownstreamProtocol::Anthropic,
        &["/messages"],
    )
    .route("/models", models_route(DownstreamProtocol::Anthropic));

    nest_router_variants(router, true, &["/v1"], DownstreamProtocol::Anthropic)
}

pub(super) fn create_responses_router() -> StateRouter {
    let router = add_generation_routes(
        create_state_router(),
        DownstreamProtocol::Responses,
        &["/responses"],
    )
    .route("/models", models_route(DownstreamProtocol::Responses));

    nest_router_variants(router, true, &["/v1"], DownstreamProtocol::Responses)
}

pub(super) fn create_gemini_router() -> StateRouter {
    let router = create_state_router()
        .route("/models", models_route(DownstreamProtocol::Gemini))
        .route(
            "/models/{*model_action_segment}",
            post(
                |path: Result<Path<String>, PathRejection>,
                 query: Result<Query<QueryParams>, QueryRejection>,
                 State(app_state),
                 request: Request<Body>| async move {
                    let adapter = protocol_adapter(&request, DownstreamProtocol::Gemini);
                    let result = match (path, query) {
                        (Err(_), _) => Err(extractor_rejection_error("path")),
                        (_, Err(_)) => Err(extractor_rejection_error("query")),
                        (Ok(Path(path_segment)), Ok(Query(QueryParams(query_params)))) => {
                            handle_gemini_request(app_state, path_segment, query_params, request)
                                .await
                        }
                    };
                    adapt_handler_result(adapter, result)
                },
            ),
        );

    nest_router_variants(
        router,
        true,
        &["/v1beta", "/v1"],
        DownstreamProtocol::Gemini,
    )
}
