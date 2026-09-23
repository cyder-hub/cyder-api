use super::resolution::ResolvedProxySurface;
use super::*;
use std::collections::{BTreeMap, btree_map::Entry};

use crate::proxy::endpoint_contract::{
    BindingGroup, EndpointId, HttpMethod, ProtocolPolicy, binding_groups,
};
use axum::http::header::ALLOW;

fn parse_proxy_query(request: &Request<Body>) -> Result<ProxyQuery, ProxyError> {
    request
        .extensions()
        .get::<ResolvedProxySurface>()
        .expect("proxy surface must parse query before its handler")
        .query
        .clone()
        .map_err(|_| extractor_rejection_error("query"))
}

fn protocol_adapter(
    request: &Request<Body>,
    downstream_protocol: DownstreamProtocol,
) -> ProtocolErrorResponseAdapter {
    let request_context = request
        .extensions()
        .get::<Arc<ProxyRequestContext>>()
        .expect("protocol surface must run after request identity middleware");
    let resolved_protocol = request
        .extensions()
        .get::<ResolvedProxySurface>()
        .map_or(downstream_protocol, |resolved| resolved.protocol);
    ProtocolErrorResponseAdapter::for_request(resolved_protocol, Arc::clone(request_context))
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
    post(move |State(app_state), request: Request<Body>| async move {
        let adapter = protocol_adapter(&request, downstream_protocol);
        let result = match parse_proxy_query(&request) {
            Ok(query_params) => {
                unified_proxy_handler(app_state, query_params, downstream_protocol, request).await
            }
            Err(error) => Err(error),
        };
        adapt_handler_result(adapter, result)
    })
}

fn openai_utility_route(
    downstream_path: &'static str,
    request_operation: RequestOperation,
) -> MethodRouter<Arc<AppState>> {
    post(move |State(app_state), request: Request<Body>| async move {
        let adapter = protocol_adapter(&request, DownstreamProtocol::Openai);
        let result = match parse_proxy_query(&request) {
            Ok(params) => {
                openai_utility_handler(
                    app_state,
                    params,
                    request,
                    downstream_path,
                    request_operation,
                )
                .await
            }
            Err(error) => Err(error),
        };
        adapt_handler_result(adapter, result)
    })
}

fn images_route(operation: RequestOperation) -> MethodRouter<Arc<AppState>> {
    post(move |State(app_state), request: Request<Body>| async move {
        let adapter = protocol_adapter(&request, DownstreamProtocol::Openai);
        let result = match parse_proxy_query(&request) {
            Ok(params) => images_proxy_handler(app_state, params, request, operation).await,
            Err(error) => Err(error),
        };
        adapt_handler_result(adapter, result)
    })
}

fn models_route(downstream_protocol: DownstreamProtocol) -> MethodRouter<Arc<AppState>> {
    get(move |State(app_state), request: Request<Body>| async move {
        let selected_protocol = request
            .extensions()
            .get::<ResolvedProxySurface>()
            .map_or(downstream_protocol, |resolved| resolved.protocol);
        let adapter = protocol_adapter(&request, selected_protocol);
        let result = match parse_proxy_query(&request) {
            Ok(params) => list_models_handler(app_state, params, request, selected_protocol).await,
            Err(error) => Err(error),
        };
        adapt_handler_result(adapter, result)
    })
}

fn model_detail_route(downstream_protocol: DownstreamProtocol) -> MethodRouter<Arc<AppState>> {
    get(
        move |path: Result<Path<String>, PathRejection>,
              State(app_state),
              request: Request<Body>| async move {
            let selected_protocol = request
                .extensions()
                .get::<ResolvedProxySurface>()
                .map_or(downstream_protocol, |resolved| resolved.protocol);
            let adapter = protocol_adapter(&request, selected_protocol);
            let result = match (path, parse_proxy_query(&request)) {
                (Err(_), _) => Err(extractor_rejection_error("path")),
                (_, Err(error)) => Err(error),
                (Ok(Path(model_id)), Ok(params)) => {
                    retrieve_model_handler(app_state, params, request, selected_protocol, model_id)
                        .await
                }
            };
            adapt_handler_result(adapter, result)
        },
    )
}

#[cfg(test)]
pub(super) fn create_directory_test_routes(downstream_protocol: DownstreamProtocol) -> StateRouter {
    create_state_router()
        .route("/models", models_route(downstream_protocol))
        .route(
            "/models/{*model_resource}",
            model_detail_route(downstream_protocol),
        )
}

#[cfg(test)]
pub(super) fn create_dynamic_surface_test_routes() -> StateRouter {
    create_published_proxy_routes()
}

fn configure_protocol_rejections(router: StateRouter) -> StateRouter {
    router
        .fallback(|request: Request<Body>| async move {
            protocol_adapter(&request, DownstreamProtocol::Openai)
                .router_rejection_response(RouterRejection::RouteNotFound)
        })
        .method_not_allowed_fallback(|request: Request<Body>| async move {
            let mut headers = axum::http::HeaderMap::new();
            if let Some(pattern) = request
                .extensions()
                .get::<ResolvedProxySurface>()
                .and_then(|resolved| resolved.binding_pattern.as_deref())
            {
                let allowed = binding_groups()
                    .into_iter()
                    .filter(|group| group.pattern == pattern)
                    .map(|group| match group.method {
                        HttpMethod::Get => "GET, HEAD",
                        HttpMethod::Post => "POST",
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                if let Ok(value) = HeaderValue::from_str(&allowed) {
                    headers.insert(ALLOW, value);
                }
            }
            protocol_adapter(&request, DownstreamProtocol::Openai)
                .router_rejection_response_with_headers(RouterRejection::MethodNotAllowed, headers)
        })
}

fn gemini_action_route() -> MethodRouter<Arc<AppState>> {
    post(
        |path: Result<Path<String>, PathRejection>, State(app_state), request: Request<Body>| async move {
            let adapter = protocol_adapter(&request, DownstreamProtocol::Gemini);
            let result = match (path, parse_proxy_query(&request)) {
                (Err(_), _) => Err(extractor_rejection_error("path")),
                (_, Err(error)) => Err(error),
                (Ok(Path(path_segment)), Ok(query_params)) => {
                    handle_gemini_request(app_state, path_segment, query_params, request).await
                }
            };
            adapt_handler_result(adapter, result)
        },
    )
}

fn route_for_group(group: &BindingGroup) -> MethodRouter<Arc<AppState>> {
    let protocol = match group.protocol_policy {
        ProtocolPolicy::Fixed(protocol) => protocol,
        ProtocolPolicy::AggregateModels => DownstreamProtocol::Openai,
    };
    match group.endpoint_ids.as_slice() {
        [EndpointId::ModelsList] => models_route(protocol),
        [EndpointId::ModelsRetrieve] => model_detail_route(protocol),
        [EndpointId::ChatCompletions | EndpointId::Responses | EndpointId::Messages] => {
            generation_route(protocol)
        }
        [EndpointId::Embeddings] => openai_utility_route("embeddings", RequestOperation::Embedding),
        [EndpointId::Rerank] => openai_utility_route("rerank", RequestOperation::Rerank),
        [EndpointId::ImagesGenerations] => images_route(RequestOperation::ImageGeneration),
        [EndpointId::ImagesEdits] => images_route(RequestOperation::ImageEdit),
        ids if ids.iter().all(|id| {
            matches!(
                id,
                EndpointId::GeminiGenerate
                    | EndpointId::GeminiStream
                    | EndpointId::GeminiCountTokens
            )
        }) =>
        {
            gemini_action_route()
        }
        _ => unreachable!("unsupported published route binding group"),
    }
}

/// Registers every pattern exactly once, merging GET and POST on shared model
/// catch-alls. The route contract remains the only source of public URLs.
pub(super) fn create_published_proxy_routes() -> StateRouter {
    let mut patterns: BTreeMap<String, MethodRouter<Arc<AppState>>> = BTreeMap::new();
    for group in binding_groups() {
        let route = route_for_group(&group);
        match patterns.entry(group.pattern) {
            Entry::Vacant(entry) => {
                entry.insert(route);
            }
            Entry::Occupied(mut entry) => {
                let _ = entry.insert(entry.get().clone().merge(route));
            }
        }
    }
    let router = patterns
        .into_iter()
        .fold(create_state_router(), |router, (pattern, method_router)| {
            router.route(&pattern, method_router)
        });
    configure_protocol_rejections(router)
}
