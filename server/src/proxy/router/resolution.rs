//! Pure request-level protocol selection for the published proxy surface.

#[cfg(test)]
use crate::proxy::endpoint_contract::EndpointId;
use std::sync::LazyLock;

use axum::http::{HeaderMap, Method};
use cyder_domain::enums::DownstreamProtocol;

use crate::proxy::{
    endpoint_contract::{BindingGroup, HttpMethod, ProtocolPolicy, binding_groups},
    request_query::{ProxyQuery, ProxyQueryError},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(test)]
pub(super) enum ResolvedResource {
    Business(EndpointId),
    ModelsList,
    ModelsRetrieve,
    GeminiAction,
    MethodNotAllowed,
    NotFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SurfaceSelectionError {
    InvalidQuery,
    ConflictingDirectoryHints,
}

#[derive(Clone, Debug)]
pub(super) struct ResolvedProxySurface {
    pub protocol: DownstreamProtocol,
    #[cfg(test)]
    pub resource: ResolvedResource,
    pub binding_pattern: Option<String>,
    pub query: Result<ProxyQuery, ProxyQueryError>,
    pub selection_error: Option<SurfaceSelectionError>,
}

static PUBLISHED_BINDINGS: LazyLock<Vec<BindingGroup>> = LazyLock::new(binding_groups);

#[cfg(test)]
pub(super) fn fixed_proxy_surface(
    protocol: DownstreamProtocol,
    raw_query: &str,
) -> ResolvedProxySurface {
    ResolvedProxySurface {
        protocol,
        #[cfg(test)]
        resource: ResolvedResource::NotFound,
        binding_pattern: None,
        query: ProxyQuery::parse(raw_query),
        // Legacy fixed bindings let their registered handler adapt query errors;
        // a fallback still returns its ordinary 404.
        selection_error: None,
    }
}

fn pattern_matches(pattern: &str, path: &str) -> bool {
    if let Some(prefix) = pattern.strip_suffix("{*model_resource}") {
        return path
            .strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty());
    }
    pattern == path
}

fn default_protocol(path: &str) -> DownstreamProtocol {
    if path == "/anthropic" || path.starts_with("/anthropic/") {
        DownstreamProtocol::Anthropic
    } else if path == "/gemini"
        || path.starts_with("/gemini/")
        || path == "/v1beta"
        || path.starts_with("/v1beta/")
    {
        DownstreamProtocol::Gemini
    } else {
        DownstreamProtocol::Openai
    }
}

fn choose_directory_protocol(
    headers: &HeaderMap,
    query: Option<&ProxyQuery>,
) -> Result<DownstreamProtocol, SurfaceSelectionError> {
    let anthropic_hint =
        headers.contains_key("anthropic-version") || headers.contains_key("x-api-key");
    let gemini_hint = headers.contains_key("x-goog-api-key");
    match (anthropic_hint, gemini_hint) {
        (true, true) => Err(SurfaceSelectionError::ConflictingDirectoryHints),
        (true, false) => Ok(DownstreamProtocol::Anthropic),
        (false, true) => Ok(DownstreamProtocol::Gemini),
        (false, false)
            if query.is_some_and(|query| query.contains("key"))
                && !headers.contains_key("authorization") =>
        {
            Ok(DownstreamProtocol::Gemini)
        }
        (false, false) => Ok(DownstreamProtocol::Openai),
    }
}

fn group_protocol(
    group: &BindingGroup,
    headers: &HeaderMap,
    query: Option<&ProxyQuery>,
) -> Result<DownstreamProtocol, SurfaceSelectionError> {
    match group.protocol_policy {
        ProtocolPolicy::Fixed(protocol) => Ok(protocol),
        ProtocolPolicy::AggregateModels => choose_directory_protocol(headers, query),
    }
}

#[cfg(test)]
fn group_resource(group: &BindingGroup) -> ResolvedResource {
    if group.method == HttpMethod::Post
        && group.endpoint_ids.iter().all(|endpoint| {
            matches!(
                endpoint,
                EndpointId::GeminiGenerate
                    | EndpointId::GeminiStream
                    | EndpointId::GeminiCountTokens
            )
        })
    {
        return ResolvedResource::GeminiAction;
    }
    match group.endpoint_ids.as_slice() {
        [EndpointId::ModelsList] => ResolvedResource::ModelsList,
        [EndpointId::ModelsRetrieve] => ResolvedResource::ModelsRetrieve,
        [id] => ResolvedResource::Business(*id),
        _ => unreachable!("binding group contains an unsupported endpoint combination"),
    }
}

/// Resolves protocol identity without authentication, body access, or a response.
pub(super) fn resolve_proxy_surface(
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    raw_query: &str,
) -> ResolvedProxySurface {
    let query = ProxyQuery::parse(raw_query);
    let query_error = query.is_err();
    let matching = PUBLISHED_BINDINGS
        .iter()
        .filter(|group| pattern_matches(&group.pattern, path))
        .collect::<Vec<_>>();
    let selected = matching
        .iter()
        .find(|group| {
            (group.method == HttpMethod::Get && (method == Method::GET || method == Method::HEAD))
                || (group.method == HttpMethod::Post && method == Method::POST)
        })
        .or_else(|| {
            matching
                .iter()
                .find(|group| group.method == HttpMethod::Get)
        })
        .or_else(|| matching.first());
    let Some(group) = selected else {
        return ResolvedProxySurface {
            protocol: default_protocol(path),
            #[cfg(test)]
            resource: ResolvedResource::NotFound,
            binding_pattern: None,
            query,
            selection_error: None,
        };
    };
    let selected_protocol = group_protocol(group, headers, query.as_ref().ok());
    let (protocol, hint_error) = match selected_protocol {
        Ok(protocol) => (protocol, None),
        Err(error) => (DownstreamProtocol::Openai, Some(error)),
    };
    #[cfg(test)]
    let method_matches = (group.method == HttpMethod::Get
        && (method == Method::GET || method == Method::HEAD))
        || (group.method == HttpMethod::Post && method == Method::POST);
    ResolvedProxySurface {
        protocol,
        #[cfg(test)]
        resource: if method_matches {
            group_resource(group)
        } else {
            ResolvedResource::MethodNotAllowed
        },
        binding_pattern: Some(group.pattern.clone()),
        query,
        selection_error: if query_error {
            Some(SurfaceSelectionError::InvalidQuery)
        } else {
            hint_error
        },
    }
}

#[cfg(test)]
mod tests;
