//! The published downstream HTTP surface. Paths are relative to the configured
//! application base path; the same values drive Router assembly and the matrix.

use std::collections::BTreeMap;

use cyder_domain::enums::{DownstreamProtocol, RequestOperation};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EndpointId {
    ChatCompletions,
    Responses,
    Messages,
    Embeddings,
    Rerank,
    ImagesGenerations,
    ImagesEdits,
    GeminiGenerate,
    GeminiStream,
    GeminiCountTokens,
    ModelsList,
    ModelsRetrieve,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HttpMethod {
    Get,
    Post,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntryKind {
    Openai,
    Anthropic,
    Gemini,
    Aggregate,
}

impl EntryKind {
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Openai => "/openai",
            Self::Anthropic => "/anthropic",
            Self::Gemini => "/gemini",
            Self::Aggregate => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RouteVersion {
    Unversioned,
    V1,
    V1Beta,
}

impl RouteVersion {
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Unversioned => "",
            Self::V1 => "/v1",
            Self::V1Beta => "/v1beta",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolPolicy {
    Fixed(DownstreamProtocol),
    AggregateModels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthenticationPolicy {
    OpenaiCompatible,
    Anthropic,
    Gemini,
    AggregateModels,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishedOperation {
    Business(RequestOperation),
    LocalModelsDirectory,
    LocalModelDetail,
}

impl PublishedOperation {
    pub const fn business_operation(self) -> Option<RequestOperation> {
        match self {
            Self::Business(operation) => Some(operation),
            Self::LocalModelsDirectory | Self::LocalModelDetail => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublishedRoute {
    pub endpoint_id: EndpointId,
    pub method: HttpMethod,
    /// Semantic path, with `{id}` and (for Gemini) the action named explicitly.
    pub path: String,
    /// One Axum registration pattern can own several semantic Gemini actions.
    pub binding_pattern: String,
    pub entry: EntryKind,
    pub version: RouteVersion,
    pub protocol_policy: ProtocolPolicy,
    pub authentication_policy: AuthenticationPolicy,
    pub operation: PublishedOperation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingGroup {
    pub method: HttpMethod,
    pub pattern: String,
    pub endpoint_ids: Vec<EndpointId>,
    pub protocol_policy: ProtocolPolicy,
    pub authentication_policy: AuthenticationPolicy,
}

#[derive(Clone, Copy)]
struct EndpointSpec {
    id: EndpointId,
    method: HttpMethod,
    suffix: &'static str,
    explicit_entry: EntryKind,
    protocol: DownstreamProtocol,
    operation: PublishedOperation,
    gemini_beta: bool,
}

const BUSINESS: [EndpointSpec; 10] = [
    EndpointSpec {
        id: EndpointId::ChatCompletions,
        method: HttpMethod::Post,
        suffix: "/chat/completions",
        explicit_entry: EntryKind::Openai,
        protocol: DownstreamProtocol::Openai,
        operation: PublishedOperation::Business(RequestOperation::Conversation),
        gemini_beta: false,
    },
    EndpointSpec {
        id: EndpointId::Responses,
        method: HttpMethod::Post,
        suffix: "/responses",
        explicit_entry: EntryKind::Openai,
        protocol: DownstreamProtocol::Responses,
        operation: PublishedOperation::Business(RequestOperation::Conversation),
        gemini_beta: false,
    },
    EndpointSpec {
        id: EndpointId::Messages,
        method: HttpMethod::Post,
        suffix: "/messages",
        explicit_entry: EntryKind::Anthropic,
        protocol: DownstreamProtocol::Anthropic,
        operation: PublishedOperation::Business(RequestOperation::Conversation),
        gemini_beta: false,
    },
    EndpointSpec {
        id: EndpointId::Embeddings,
        method: HttpMethod::Post,
        suffix: "/embeddings",
        explicit_entry: EntryKind::Openai,
        protocol: DownstreamProtocol::Openai,
        operation: PublishedOperation::Business(RequestOperation::Embedding),
        gemini_beta: false,
    },
    EndpointSpec {
        id: EndpointId::Rerank,
        method: HttpMethod::Post,
        suffix: "/rerank",
        explicit_entry: EntryKind::Openai,
        protocol: DownstreamProtocol::Openai,
        operation: PublishedOperation::Business(RequestOperation::Rerank),
        gemini_beta: false,
    },
    EndpointSpec {
        id: EndpointId::ImagesGenerations,
        method: HttpMethod::Post,
        suffix: "/images/generations",
        explicit_entry: EntryKind::Openai,
        protocol: DownstreamProtocol::Openai,
        operation: PublishedOperation::Business(RequestOperation::ImageGeneration),
        gemini_beta: false,
    },
    EndpointSpec {
        id: EndpointId::ImagesEdits,
        method: HttpMethod::Post,
        suffix: "/images/edits",
        explicit_entry: EntryKind::Openai,
        protocol: DownstreamProtocol::Openai,
        operation: PublishedOperation::Business(RequestOperation::ImageEdit),
        gemini_beta: false,
    },
    EndpointSpec {
        id: EndpointId::GeminiGenerate,
        method: HttpMethod::Post,
        suffix: "/models/{id}:generateContent",
        explicit_entry: EntryKind::Gemini,
        protocol: DownstreamProtocol::Gemini,
        operation: PublishedOperation::Business(RequestOperation::Conversation),
        gemini_beta: true,
    },
    EndpointSpec {
        id: EndpointId::GeminiStream,
        method: HttpMethod::Post,
        suffix: "/models/{id}:streamGenerateContent",
        explicit_entry: EntryKind::Gemini,
        protocol: DownstreamProtocol::Gemini,
        operation: PublishedOperation::Business(RequestOperation::Conversation),
        gemini_beta: true,
    },
    EndpointSpec {
        id: EndpointId::GeminiCountTokens,
        method: HttpMethod::Post,
        suffix: "/models/{id}:countTokens",
        explicit_entry: EntryKind::Gemini,
        protocol: DownstreamProtocol::Gemini,
        operation: PublishedOperation::Business(RequestOperation::CountTokens),
        gemini_beta: true,
    },
];

fn authentication_policy(policy: ProtocolPolicy) -> AuthenticationPolicy {
    match policy {
        ProtocolPolicy::Fixed(DownstreamProtocol::Openai | DownstreamProtocol::Responses) => {
            AuthenticationPolicy::OpenaiCompatible
        }
        ProtocolPolicy::Fixed(DownstreamProtocol::Anthropic) => AuthenticationPolicy::Anthropic,
        ProtocolPolicy::Fixed(DownstreamProtocol::Gemini) => AuthenticationPolicy::Gemini,
        ProtocolPolicy::AggregateModels => AuthenticationPolicy::AggregateModels,
    }
}

fn push_route(
    routes: &mut Vec<PublishedRoute>,
    id: EndpointId,
    method: HttpMethod,
    suffix: &str,
    entry: EntryKind,
    protocol_policy: ProtocolPolicy,
    operation: PublishedOperation,
    version: RouteVersion,
) {
    let prefix = format!("{}{}", entry.prefix(), version.prefix());
    let path = format!("{prefix}{suffix}");
    let binding_pattern = if suffix.starts_with("/models/{id}") {
        format!("{prefix}/models/{{*model_resource}}")
    } else {
        path.clone()
    };
    routes.push(PublishedRoute {
        endpoint_id: id,
        method,
        path,
        binding_pattern,
        entry,
        version,
        protocol_policy,
        authentication_policy: authentication_policy(protocol_policy),
        operation,
    });
}

/// The sole code declaration of every supported downstream method and path.
pub fn published_routes() -> Vec<PublishedRoute> {
    let mut routes = Vec::with_capacity(66);
    for spec in BUSINESS {
        let versions: &[RouteVersion] = if spec.gemini_beta {
            &[
                RouteVersion::Unversioned,
                RouteVersion::V1,
                RouteVersion::V1Beta,
            ]
        } else {
            &[RouteVersion::Unversioned, RouteVersion::V1]
        };
        for entry in [spec.explicit_entry, EntryKind::Aggregate] {
            for &version in versions {
                push_route(
                    &mut routes,
                    spec.id,
                    spec.method,
                    spec.suffix,
                    entry,
                    ProtocolPolicy::Fixed(spec.protocol),
                    spec.operation,
                    version,
                );
            }
        }
    }
    for (id, suffix, method, operation) in [
        (
            EndpointId::ModelsList,
            "/models",
            HttpMethod::Get,
            PublishedOperation::LocalModelsDirectory,
        ),
        (
            EndpointId::ModelsRetrieve,
            "/models/{id}",
            HttpMethod::Get,
            PublishedOperation::LocalModelDetail,
        ),
    ] {
        for (entry, policy) in [
            (
                EntryKind::Openai,
                ProtocolPolicy::Fixed(DownstreamProtocol::Openai),
            ),
            (
                EntryKind::Anthropic,
                ProtocolPolicy::Fixed(DownstreamProtocol::Anthropic),
            ),
            (
                EntryKind::Gemini,
                ProtocolPolicy::Fixed(DownstreamProtocol::Gemini),
            ),
            (EntryKind::Aggregate, ProtocolPolicy::AggregateModels),
        ] {
            let versions: &[RouteVersion] =
                if entry == EntryKind::Gemini || entry == EntryKind::Aggregate {
                    &[
                        RouteVersion::Unversioned,
                        RouteVersion::V1,
                        RouteVersion::V1Beta,
                    ]
                } else {
                    &[RouteVersion::Unversioned, RouteVersion::V1]
                };
            for &version in versions {
                let effective_policy =
                    if entry == EntryKind::Aggregate && version == RouteVersion::V1Beta {
                        ProtocolPolicy::Fixed(DownstreamProtocol::Gemini)
                    } else {
                        policy
                    };
                push_route(
                    &mut routes,
                    id,
                    method,
                    suffix,
                    entry,
                    effective_policy,
                    operation,
                    version,
                );
            }
        }
    }
    routes
}

/// Groups semantic routes by the exact Axum pattern and HTTP method that owns them.
pub fn binding_groups() -> Vec<BindingGroup> {
    let mut grouped: BTreeMap<(String, HttpMethod), BindingGroup> = BTreeMap::new();
    for route in published_routes() {
        let key = (route.binding_pattern.clone(), route.method);
        let group = grouped.entry(key).or_insert_with(|| BindingGroup {
            method: route.method,
            pattern: route.binding_pattern.clone(),
            endpoint_ids: Vec::new(),
            protocol_policy: route.protocol_policy,
            authentication_policy: route.authentication_policy,
        });
        assert_eq!(group.protocol_policy, route.protocol_policy);
        assert_eq!(group.authentication_policy, route.authentication_policy);
        group.endpoint_ids.push(route.endpoint_id);
    }
    grouped.into_values().collect()
}

#[cfg(test)]
mod tests;
