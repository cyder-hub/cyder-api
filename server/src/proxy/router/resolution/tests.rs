use axum::http::HeaderValue;

use super::*;

fn resolve(method: Method, path: &str, headers: &HeaderMap, query: &str) -> ResolvedProxySurface {
    resolve_proxy_surface(&method, path, headers, query)
}

#[test]
fn downstream_api_resolution_uses_hints_only_for_aggregate_model_directory() {
    let plain = HeaderMap::new();
    for (query, expected) in [
        ("", DownstreamProtocol::Openai),
        ("key=some-key", DownstreamProtocol::Gemini),
    ] {
        let result = resolve(Method::GET, "/models", &plain, query);
        assert_eq!(result.protocol, expected);
        assert_eq!(result.resource, ResolvedResource::ModelsList);
        assert_eq!(result.selection_error, None);
    }
    let mut bearer = HeaderMap::new();
    bearer.insert("authorization", HeaderValue::from_static("Bearer some-key"));
    for query in ["", "key=some-key"] {
        assert_eq!(
            resolve(Method::GET, "/v1/models", &bearer, query).protocol,
            DownstreamProtocol::Openai
        );
    }
    let mut anthropic_version = HeaderMap::new();
    anthropic_version.insert("anthropic-version", HeaderValue::from_static(""));
    assert_eq!(
        resolve(Method::GET, "/models", &anthropic_version, "").protocol,
        DownstreamProtocol::Anthropic,
        "an empty hint header still selects the protocol"
    );
    let mut native_anthropic = HeaderMap::new();
    native_anthropic.insert("x-api-key", HeaderValue::from_static("some-key"));
    assert_eq!(
        resolve(Method::GET, "/models/public-id", &native_anthropic, "").protocol,
        DownstreamProtocol::Anthropic
    );
    let mut native_gemini = HeaderMap::new();
    native_gemini.insert("x-goog-api-key", HeaderValue::from_static("some-key"));
    assert_eq!(
        resolve(Method::GET, "/models/public-id", &native_gemini, "").protocol,
        DownstreamProtocol::Gemini
    );
    let mut conflicting = native_anthropic;
    conflicting.insert("x-goog-api-key", HeaderValue::from_static("some-key"));
    let result = resolve(Method::GET, "/models", &conflicting, "");
    assert_eq!(result.protocol, DownstreamProtocol::Openai);
    assert_eq!(
        result.selection_error,
        Some(SurfaceSelectionError::ConflictingDirectoryHints)
    );

    for (path, expected) in [
        ("/openai/models", DownstreamProtocol::Openai),
        ("/anthropic/models", DownstreamProtocol::Anthropic),
        ("/gemini/models", DownstreamProtocol::Gemini),
        ("/v1beta/models", DownstreamProtocol::Gemini),
    ] {
        let result = resolve(Method::GET, path, &conflicting, "key=some-key");
        assert_eq!(result.protocol, expected, "{path}");
        assert_eq!(result.selection_error, None, "{path}");
    }
}

#[test]
fn downstream_api_resolution_chooses_protocol_from_method_and_registered_resource() {
    let headers = HeaderMap::new();
    let response = resolve(Method::GET, "/openai/responses", &headers, "");
    assert_eq!(response.resource, ResolvedResource::MethodNotAllowed);
    assert_eq!(response.protocol, DownstreamProtocol::Responses);

    let action = resolve(Method::POST, "/models/public-id", &headers, "");
    assert_eq!(action.resource, ResolvedResource::GeminiAction);
    assert_eq!(action.protocol, DownstreamProtocol::Gemini);
    assert_eq!(
        action.binding_pattern.as_deref(),
        Some("/models/{*model_resource}")
    );

    let detail = resolve(
        Method::GET,
        "/models/public-id:generateContent",
        &headers,
        "",
    );
    assert_eq!(detail.resource, ResolvedResource::ModelsRetrieve);
    assert_eq!(detail.protocol, DownstreamProtocol::Openai);
    let wrong_method = resolve(Method::PUT, "/models/public-id", &headers, "");
    assert_eq!(wrong_method.resource, ResolvedResource::MethodNotAllowed);
    assert_eq!(wrong_method.protocol, DownstreamProtocol::Openai);
    assert_eq!(
        resolve(Method::GET, "/models/", &headers, "").resource,
        ResolvedResource::NotFound
    );
    assert_eq!(
        resolve(Method::HEAD, "/models", &headers, "").resource,
        ResolvedResource::ModelsList
    );
}

#[test]
fn downstream_api_resolution_rejects_bad_query_before_hint_conflict_without_echoing_it() {
    let mut headers = HeaderMap::new();
    headers.insert("x-api-key", HeaderValue::from_static("private-key"));
    headers.insert("x-goog-api-key", HeaderValue::from_static("private-key"));
    let result = resolve(Method::GET, "/models", &headers, "key=private-key&bad=%FF");
    assert_eq!(result.protocol, DownstreamProtocol::Openai);
    assert_eq!(
        result.selection_error,
        Some(SurfaceSelectionError::InvalidQuery)
    );
    assert!(result.query.is_err());
    assert!(!format!("{result:?}").contains("private-key"));
}

#[test]
fn downstream_api_resolution_excludes_negative_paths_and_keeps_namespace_defaults() {
    let headers = HeaderMap::new();
    for (method, path) in [
        (Method::GET, "/responses/models"),
        (Method::GET, "/responses/v1/models"),
        (Method::POST, "/responses/responses"),
        (Method::POST, "/responses/v1/responses"),
        (Method::POST, "/v1beta/chat/completions"),
        (Method::POST, "/v1beta/responses"),
        (Method::POST, "/v1beta/messages"),
        (Method::GET, "/openai/v1beta/models"),
        (Method::POST, "/anthropic/v1beta/messages"),
        (Method::POST, "/openai/messages"),
        (Method::POST, "/anthropic/responses"),
        (Method::POST, "/gemini/chat/completions"),
        (Method::POST, "/chat/completion"),
        (Method::GET, "/models/"),
        (Method::GET, "/v2/models"),
        (Method::GET, "/v1/v1/models"),
        (Method::POST, "/api/chat"),
        (Method::POST, "/ollama/chat"),
    ] {
        let result = resolve(method, path, &headers, "");
        assert_eq!(result.resource, ResolvedResource::NotFound, "{path}");
    }
    assert_eq!(
        resolve(Method::GET, "/anthropic/unknown", &headers, "").protocol,
        DownstreamProtocol::Anthropic
    );
    assert_eq!(
        resolve(Method::GET, "/v1beta/unknown", &headers, "").protocol,
        DownstreamProtocol::Gemini
    );
    let unknown_bad_query = resolve(Method::GET, "/unknown", &headers, "key=%FF");
    assert_eq!(unknown_bad_query.resource, ResolvedResource::NotFound);
    assert_eq!(unknown_bad_query.selection_error, None);
}
