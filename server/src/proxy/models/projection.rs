use serde::Serialize;

use crate::service::{
    cache::types::{CacheApiKey, CacheModel, CacheModelsCatalog, CacheProvider},
    channel_planner::{StaticChannelApiInput, evaluate_static_channel_apis},
    model_availability::{
        ModelAvailabilityGroupAccess, ModelAvailabilityInput, evaluate_model_availability,
    },
};
use cyder_domain::{
    enums::{DownstreamProtocol, RequestOperation},
    logical_model::{AvailabilityCellKey, LogicalPublicNameEntry},
};

use super::pagination::ListPage;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GeminiMethod {
    GenerateContent,
    StreamGenerateContent,
    CountTokens,
}

impl GeminiMethod {
    const fn as_str(self) -> &'static str {
        match self {
            Self::GenerateContent => "generateContent",
            Self::StreamGenerateContent => "streamGenerateContent",
            Self::CountTokens => "countTokens",
        }
    }
}

/// Only the identity already admitted to the directory and statically proven
/// local methods are kept here. No upstream model metadata or secret is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CatalogModelView {
    pub id: String,
    pub owned_by: String,
    pub gemini_methods: Vec<GeminiMethod>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct OpenaiModel {
    pub id: String,
    pub object: &'static str,
    pub created: u64,
    pub owned_by: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct AnthropicModel {
    pub id: String,
    #[serde(rename = "type")]
    pub model_type: &'static str,
    pub display_name: String,
    pub created_at: &'static str,
    pub capabilities: Option<()>,
    pub max_input_tokens: Option<u64>,
    pub max_tokens: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GeminiModel {
    pub name: String,
    pub base_model_id: String,
    pub version: &'static str,
    pub display_name: String,
    pub supported_generation_methods: Vec<&'static str>,
}

impl CatalogModelView {
    pub fn openai(&self) -> OpenaiModel {
        OpenaiModel {
            id: self.id.clone(),
            object: "model",
            created: 0,
            owned_by: self.owned_by.clone(),
        }
    }

    pub fn anthropic(&self) -> AnthropicModel {
        AnthropicModel {
            id: self.id.clone(),
            model_type: "model",
            display_name: self.id.clone(),
            created_at: "1970-01-01T00:00:00Z",
            capabilities: None,
            max_input_tokens: None,
            max_tokens: None,
        }
    }

    pub fn gemini(&self) -> GeminiModel {
        GeminiModel {
            name: format!("models/{}", self.id),
            base_model_id: self.id.clone(),
            version: "unknown",
            display_name: self.id.clone(),
            supported_generation_methods: self
                .gemini_methods
                .iter()
                .copied()
                .map(GeminiMethod::as_str)
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct OpenaiModelsList {
    object: &'static str,
    data: Vec<OpenaiModel>,
}

#[derive(Serialize)]
struct AnthropicModelsList {
    data: Vec<AnthropicModel>,
    has_more: bool,
    first_id: Option<String>,
    last_id: Option<String>,
}

#[derive(Serialize)]
struct GeminiModelsList {
    models: Vec<GeminiModel>,
    #[serde(rename = "nextPageToken", skip_serializing_if = "Option::is_none")]
    next_page_token: Option<String>,
}

pub(super) fn render_models_page(
    protocol: DownstreamProtocol,
    page: &ListPage,
) -> Result<String, serde_json::Error> {
    match (protocol, page) {
        (
            DownstreamProtocol::Openai | DownstreamProtocol::Responses,
            ListPage::Openai { models },
        ) => serde_json::to_string(&OpenaiModelsList {
            object: "list",
            data: models.iter().map(CatalogModelView::openai).collect(),
        }),
        (
            DownstreamProtocol::Anthropic,
            ListPage::Anthropic {
                models,
                has_more,
                first_id,
                last_id,
            },
        ) => serde_json::to_string(&AnthropicModelsList {
            data: models.iter().map(CatalogModelView::anthropic).collect(),
            has_more: *has_more,
            first_id: first_id.clone(),
            last_id: last_id.clone(),
        }),
        (
            DownstreamProtocol::Gemini,
            ListPage::Gemini {
                models,
                next_page_token,
            },
        ) => serde_json::to_string(&GeminiModelsList {
            models: models.iter().map(CatalogModelView::gemini).collect(),
            next_page_token: next_page_token.clone(),
        }),
        _ => unreachable!("pagination result must match its downstream protocol"),
    }
}

pub(super) fn render_model(
    protocol: DownstreamProtocol,
    model: &CatalogModelView,
) -> Result<String, serde_json::Error> {
    match protocol {
        DownstreamProtocol::Openai | DownstreamProtocol::Responses => {
            serde_json::to_string(&model.openai())
        }
        DownstreamProtocol::Anthropic => serde_json::to_string(&model.anthropic()),
        DownstreamProtocol::Gemini => serde_json::to_string(&model.gemini()),
    }
}

fn static_operation_available(
    catalog: &CacheModelsCatalog,
    provider: &CacheProvider,
    model: &CacheModel,
    suffix: Option<&str>,
    operation: RequestOperation,
    is_stream: bool,
) -> bool {
    model.supports_operation(operation)
        && AvailabilityCellKey::try_new(DownstreamProtocol::Gemini, operation).is_ok()
        && evaluate_static_channel_apis(StaticChannelApiInput {
            provider,
            model,
            request_patch_variants: &catalog.request_patch_variants,
            requested_patch_suffix: suffix,
            operation,
            is_stream,
        })
        .is_ok_and(|set| {
            !set.candidates.is_empty()
                && (suffix.is_none()
                    || set.candidates.iter().any(|candidate| {
                        candidate
                            .request_patch
                            .as_ref()
                            .is_some_and(|patch| patch.exposed_in_models)
                    }))
        })
}

fn ordered_methods(can_generate: bool, can_stream: bool, can_count: bool) -> Vec<GeminiMethod> {
    let mut methods = Vec::new();
    if can_generate {
        methods.push(GeminiMethod::GenerateContent);
    }
    if can_stream {
        methods.push(GeminiMethod::StreamGenerateContent);
    }
    if can_count {
        methods.push(GeminiMethod::CountTokens);
    }
    methods
}

pub(super) fn direct_gemini_methods(
    catalog: &CacheModelsCatalog,
    provider: &CacheProvider,
    model: &CacheModel,
    suffix: Option<&str>,
) -> Vec<GeminiMethod> {
    let can_generate = static_operation_available(
        catalog,
        provider,
        model,
        suffix,
        RequestOperation::Conversation,
        false,
    );
    let can_stream = can_generate
        && static_operation_available(
            catalog,
            provider,
            model,
            suffix,
            RequestOperation::Conversation,
            true,
        );
    let can_count = static_operation_available(
        catalog,
        provider,
        model,
        suffix,
        RequestOperation::CountTokens,
        false,
    );
    ordered_methods(can_generate, can_stream, can_count)
}

pub(super) fn logical_gemini_methods(
    catalog: &CacheModelsCatalog,
    api_key: &CacheApiKey,
    group_access: ModelAvailabilityGroupAccess<'_>,
    public_name: &LogicalPublicNameEntry,
    now_ms: i64,
) -> Vec<GeminiMethod> {
    let mut can_generate = false;
    let mut can_stream = false;
    let mut can_count = false;
    for operation in [
        RequestOperation::Conversation,
        RequestOperation::CountTokens,
    ] {
        let Ok(cell) = AvailabilityCellKey::try_new(DownstreamProtocol::Gemini, operation) else {
            continue;
        };
        let Ok(evaluation) = evaluate_model_availability(ModelAvailabilityInput {
            catalog,
            public_name,
            cell,
            api_key: Some(api_key),
            group_access: Some(group_access),
            now_ms,
        }) else {
            continue;
        };
        let proved = if operation == RequestOperation::CountTokens {
            evaluation.cell.request_usable == Some(true)
        } else {
            evaluation.cell.request_directory_visible == Some(true)
        };
        if !proved {
            continue;
        }
        if operation == RequestOperation::CountTokens {
            can_count = true;
            continue;
        }
        can_generate = true;
        if let Some(target) = evaluation.target.as_ref() {
            can_stream |= static_operation_available(
                catalog,
                &target.provider,
                &target.model,
                public_name.suffix.as_deref(),
                operation,
                true,
            );
        }
    }
    ordered_methods(can_generate, can_stream, can_count)
}
