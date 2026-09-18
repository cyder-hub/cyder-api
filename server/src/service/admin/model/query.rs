use serde::Serialize;

use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiId, ChannelType},
    enums::{ModelKind, RequestOperation},
};

use crate::service::{
    cache::types::{CacheModel, CacheProvider},
    channel_planner::{StaticChannelApiInput, evaluate_static_channel_apis},
};

#[derive(Debug, Clone, Serialize)]
pub struct ModelChannelApiSummary {
    pub api_id: ChannelApiId,
    pub request_contract: ApiRequestContractId,
    pub supports_streaming: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelChannelSummary {
    pub provider_id: i64,
    pub channel_type: ChannelType,
    pub provider_enabled: bool,
    pub model_enabled: bool,
    pub direct_access_enabled: bool,
    pub model_kind: ModelKind,
    pub operation: RequestOperation,
    pub executable: bool,
    pub failure: Option<&'static str>,
    pub candidate_apis: Vec<ModelChannelApiSummary>,
}

pub fn build_model_channel_summary(
    provider: &CacheProvider,
    model: &CacheModel,
    variants: &[cyder_domain::request_patch::CatalogRequestPatchVariant],
) -> ModelChannelSummary {
    let operation = match model.model_kind {
        ModelKind::Chat => RequestOperation::Generation,
        ModelKind::Embedding => RequestOperation::Embedding,
        ModelKind::Rerank => RequestOperation::Rerank,
    };
    let result = evaluate_static_channel_apis(StaticChannelApiInput {
        provider,
        model,
        request_patch_variants: variants,
        requested_patch_suffix: None,
        operation,
        is_stream: false,
    });
    let (candidate_apis, failure) = match result {
        Ok(set) => (
            set.candidates
                .into_iter()
                .map(|candidate| ModelChannelApiSummary {
                    api_id: candidate.identity.api_id,
                    request_contract: candidate.request_contract,
                    supports_streaming: candidate
                        .identity
                        .definition()
                        .is_ok_and(|definition| definition.supports_streaming),
                })
                .collect(),
            None,
        ),
        Err(error) => (Vec::new(), Some(error.failure.as_key())),
    };
    ModelChannelSummary {
        provider_id: provider.id,
        channel_type: provider.channel_type,
        provider_enabled: provider.is_enabled,
        model_enabled: model.is_enabled,
        direct_access_enabled: model.is_direct_access_enabled,
        model_kind: model.model_kind,
        operation,
        executable: failure.is_none() && !candidate_apis.is_empty(),
        failure,
        candidate_apis,
    }
}
