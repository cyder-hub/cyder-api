//! Safe, body-independent public connection capabilities. No credential lookup,
//! upstream request, wallet read, or merged directory-row capability inference.
use super::{SelfAccountError, SelfAccountService, SelfSubject};
use crate::service::user_model_access::PublishedGroupAccessSnapshot;
use crate::service::{
    cache::types::{CacheModel, CacheModelsCatalog, CacheProvider},
    channel_planner::{
        StaticChannelApiCandidate, StaticChannelApiInput, evaluate_static_channel_apis,
    },
    model_availability::{ModelAvailabilityInput, evaluate_model_availability},
    public_model_name::{logical_public_model, resolve_direct_public_model},
};
use cyder_domain::{
    channel::ApiRequestContractId,
    enums::{DownstreamProtocol, RequestOperation},
    logical_model::AvailabilityCellKey,
    user_group::{ModelAccessTarget, PhysicalModelIdentity, evaluate_user_model_access},
};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(crate) struct SelfConnectionVersions {
    pub provider: String,
    pub physical_model: String,
    pub logical_model: Option<String>,
    pub group_access: String,
}
#[derive(Debug, Serialize)]
pub(crate) struct SelfModelConnection {
    pub format_version: u32,
    pub route_contract_version: u32,
    pub name: String,
    pub base_name: String,
    pub suffix: Option<String>,
    pub identity: &'static str,
    pub versions: SelfConnectionVersions,
    pub as_of_ms: i64,
    pub cells: Vec<SelfConnectionCell>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ConnectionShapeKind {
    Text,
    TextDocuments,
    ImagePrompt,
    LocalImage,
    GeminiImage,
}
#[derive(Debug, Serialize)]
pub(crate) struct SelfConnectionShape {
    pub kind: ConnectionShapeKind,
    pub non_stream: bool,
    pub stream: bool,
}
#[derive(Debug, Serialize)]
pub(crate) struct SelfConnectionCell {
    pub protocol: DownstreamProtocol,
    pub operation: RequestOperation,
    pub root_path: &'static str,
    pub path: &'static str,
    pub stream_path: Option<&'static str>,
    pub sdk_api_version: &'static str,
    pub non_stream: bool,
    pub stream: bool,
    pub shapes: Vec<SelfConnectionShape>,
    /// The execution planner still validates the actual body and selects an API.
    pub body_planning_required: bool,
    pub image_resource_limits: bool,
}

/// Fixed explicit public routes. Contract tests compare every entry with the
/// actual Router registry, including SDK version aliases. Responses shares the
/// OpenAI root; no retired /ai/responses/* subtree is projected.
#[derive(Clone, Copy)]
pub(crate) struct ConnectionRoute {
    pub protocol: DownstreamProtocol,
    pub operation: RequestOperation,
    pub root: &'static str,
    pub path: &'static str,
    pub stream_path: Option<&'static str>,
    pub sdk_version: &'static str,
    pub shape: ConnectionShapeKind,
}
pub(crate) const CONNECTION_ROUTES: &[ConnectionRoute] = &[
    ConnectionRoute {
        protocol: DownstreamProtocol::Openai,
        operation: RequestOperation::Conversation,
        root: "/ai/openai",
        path: "/chat/completions",
        stream_path: Some("/chat/completions"),
        sdk_version: "v1",
        shape: ConnectionShapeKind::Text,
    },
    ConnectionRoute {
        protocol: DownstreamProtocol::Responses,
        operation: RequestOperation::Conversation,
        root: "/ai/openai",
        path: "/responses",
        stream_path: Some("/responses"),
        sdk_version: "v1",
        shape: ConnectionShapeKind::Text,
    },
    ConnectionRoute {
        protocol: DownstreamProtocol::Anthropic,
        operation: RequestOperation::Conversation,
        root: "/ai/anthropic",
        path: "/messages",
        stream_path: Some("/messages"),
        sdk_version: "v1",
        shape: ConnectionShapeKind::Text,
    },
    ConnectionRoute {
        protocol: DownstreamProtocol::Gemini,
        operation: RequestOperation::Conversation,
        root: "/ai/gemini",
        path: "/models/{model}:generateContent",
        stream_path: Some("/models/{model}:streamGenerateContent"),
        sdk_version: "v1beta",
        shape: ConnectionShapeKind::Text,
    },
    ConnectionRoute {
        protocol: DownstreamProtocol::Openai,
        operation: RequestOperation::Embedding,
        root: "/ai/openai",
        path: "/embeddings",
        stream_path: None,
        sdk_version: "v1",
        shape: ConnectionShapeKind::Text,
    },
    ConnectionRoute {
        protocol: DownstreamProtocol::Openai,
        operation: RequestOperation::Rerank,
        root: "/ai/openai",
        path: "/rerank",
        stream_path: None,
        sdk_version: "v1",
        shape: ConnectionShapeKind::TextDocuments,
    },
    ConnectionRoute {
        protocol: DownstreamProtocol::Openai,
        operation: RequestOperation::ImageGeneration,
        root: "/ai/openai",
        path: "/images/generations",
        stream_path: Some("/images/generations"),
        sdk_version: "v1",
        shape: ConnectionShapeKind::ImagePrompt,
    },
    ConnectionRoute {
        protocol: DownstreamProtocol::Openai,
        operation: RequestOperation::ImageEdit,
        root: "/ai/openai",
        path: "/images/edits",
        stream_path: Some("/images/edits"),
        sdk_version: "v1",
        shape: ConnectionShapeKind::LocalImage,
    },
    ConnectionRoute {
        protocol: DownstreamProtocol::Gemini,
        operation: RequestOperation::CountTokens,
        root: "/ai/gemini",
        path: "/models/{model}:countTokens",
        stream_path: None,
        sdk_version: "v1beta",
        shape: ConnectionShapeKind::Text,
    },
];

impl SelfAccountService {
    pub(crate) async fn model_connection(
        &self,
        subject: &SelfSubject,
        name: &str,
    ) -> Result<SelfModelConnection, SelfAccountError> {
        if name.is_empty() || name.len() > 2048 || name.chars().any(char::is_control) {
            return Err(SelfAccountError::Invalid);
        }
        let lease = self
            .model_access
            .trusted_lease()
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let catalog = self
            .catalog
            .get_models_catalog()
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        build_connection(
            &catalog,
            lease.snapshot(),
            subject.user_id(),
            name,
            chrono::Utc::now().timestamp_millis(),
        )
        .ok_or(SelfAccountError::NotFound)
    }
}

fn exposed(candidate: &StaticChannelApiCandidate, suffix: Option<&str>) -> bool {
    suffix.is_none()
        || candidate
            .request_patch
            .as_ref()
            .is_some_and(|p| p.exposed_in_models)
}
fn candidates<'a>(
    catalog: &'a CacheModelsCatalog,
    provider: &'a CacheProvider,
    model: &'a CacheModel,
    suffix: Option<&'a str>,
    operation: RequestOperation,
    stream: bool,
) -> Vec<StaticChannelApiCandidate> {
    evaluate_static_channel_apis(StaticChannelApiInput {
        provider,
        model,
        request_patch_variants: &catalog.request_patch_variants,
        requested_patch_suffix: suffix,
        operation,
        is_stream: stream,
    })
    .map(|set| {
        set.candidates
            .into_iter()
            .filter(|c| exposed(c, suffix))
            .filter(|c| {
                // GenerateContent is streaming for Conversation, but the independent
                // Images bridge has an explicit non-streaming contract.
                !(stream
                    && matches!(
                        operation,
                        RequestOperation::ImageGeneration | RequestOperation::ImageEdit
                    )
                    && c.request_contract == ApiRequestContractId::GeminiGenerateContent)
            })
            .collect()
    })
    .unwrap_or_default()
}

pub(super) fn build_connection(
    catalog: &CacheModelsCatalog,
    access: &PublishedGroupAccessSnapshot,
    user_id: i64,
    name: &str,
    now: i64,
) -> Option<SelfModelConnection> {
    let (provider, model, logical, entry, base_name, suffix) = if name.contains('/') {
        let direct = resolve_direct_public_model(catalog, name, true).ok()?;
        (
            direct.provider,
            direct.model,
            None,
            None,
            direct.name.base_requested_name,
            direct.name.requested_suffix,
        )
    } else {
        cyder_domain::logical_model::validate_logical_public_name(name).ok()?;
        let (entry, logical) = logical_public_model(catalog, name).ok()?;
        let model = catalog
            .models
            .iter()
            .find(|m| m.id == logical.target_model_id && m.is_enabled)?;
        let provider = catalog
            .providers
            .iter()
            .find(|p| p.id == model.provider_id && p.is_enabled)?;
        (
            provider,
            model,
            Some(logical),
            Some(entry),
            entry.base_name.clone(),
            entry.suffix.clone(),
        )
    };
    let physical = PhysicalModelIdentity::try_new(provider.id, model.id).ok()?;
    let target = match logical {
        Some(l) => ModelAccessTarget::logical(l.id, physical).ok()?,
        None => ModelAccessTarget::Direct(physical),
    };
    if !evaluate_user_model_access(user_id, &access.members, &access.groups, target).is_allowed() {
        return None;
    }
    let mut cells = vec![];
    for route in CONNECTION_ROUTES {
        if suffix.is_some() && route.operation != RequestOperation::Conversation {
            continue;
        }
        if let Some(entry) = entry {
            let evaluation = evaluate_model_availability(ModelAvailabilityInput {
                catalog,
                public_name: entry,
                cell: AvailabilityCellKey::try_new(route.protocol, route.operation).ok()?,
                api_key: None,
                group_access: None,
                now_ms: now,
            })
            .ok()?;
            // CountTokens is deliberately not directory-bearing. The static
            // executable result, plus per-candidate suffix exposure, owns this.
            if !evaluation.cell.plan_executable {
                continue;
            }
        }
        let ordinary = candidates(
            catalog,
            provider,
            model,
            suffix.as_deref(),
            route.operation,
            false,
        );
        let streaming = if route.stream_path.is_some() {
            candidates(
                catalog,
                provider,
                model,
                suffix.as_deref(),
                route.operation,
                true,
            )
        } else {
            vec![]
        };
        let non_stream = !ordinary.is_empty();
        let stream = !streaming.is_empty();
        if !non_stream && !stream {
            continue;
        }
        let mut shapes = vec![SelfConnectionShape {
            kind: route.shape,
            non_stream,
            stream,
        }];
        if route.protocol == DownstreamProtocol::Gemini
            && route.operation == RequestOperation::Conversation
            && model.supports_capability("CONVERSATION_IMAGE_OUTPUT")
        {
            let native = |c: &StaticChannelApiCandidate| {
                c.request_contract == ApiRequestContractId::GeminiGenerateContent
            };
            let image_non_stream = ordinary.iter().any(native);
            let image_stream = streaming.iter().any(native);
            if image_non_stream || image_stream {
                shapes.push(SelfConnectionShape {
                    kind: ConnectionShapeKind::GeminiImage,
                    non_stream: image_non_stream,
                    stream: image_stream,
                });
            }
        }
        let image_resource_limits = matches!(
            route.operation,
            RequestOperation::ImageGeneration | RequestOperation::ImageEdit
        ) || shapes
            .iter()
            .any(|s| s.kind == ConnectionShapeKind::GeminiImage);
        cells.push(SelfConnectionCell {
            protocol: route.protocol,
            operation: route.operation,
            root_path: route.root,
            path: route.path,
            stream_path: if stream { route.stream_path } else { None },
            sdk_api_version: route.sdk_version,
            non_stream,
            stream,
            shapes,
            body_planning_required: true,
            image_resource_limits,
        });
    }
    if cells.is_empty() {
        return None;
    }
    Some(SelfModelConnection {
        format_version: 1,
        route_contract_version: 1,
        name: name.to_string(),
        base_name,
        suffix,
        identity: if logical.is_some() {
            "LOGICAL"
        } else {
            "PHYSICAL"
        },
        versions: SelfConnectionVersions {
            provider: provider.version_id.to_string(),
            physical_model: model.version_id.to_string(),
            logical_model: logical.map(|l| l.version_id.to_string()),
            group_access: access.access_state_id.to_string(),
        },
        as_of_ms: now,
        cells,
    })
}

#[cfg(test)]
mod tests;
