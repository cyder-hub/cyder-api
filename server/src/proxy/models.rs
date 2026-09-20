use std::{collections::HashSet, sync::Arc};

use axum::{body::Body, response::Response};
use chrono::Utc;
use serde::Serialize;

use super::{
    ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility, auth::admit_api_key_request,
    auth::evaluate_access_control, request_context::ProxyRequestContext,
};
use cyder_tools::log::{debug, error};
use {
    crate::service::{
        app_state::AppState,
        cache::types::{
            CacheApiKey, CacheLogicalModel, CacheModel, CacheModelsCatalog, CacheProvider,
        },
        model_availability::{
            DirectModelDirectoryInput, ModelAvailabilityInput, evaluate_model_availability,
            is_direct_model_directory_visible,
        },
    },
    cyder_domain::{
        enums::{DownstreamProtocol, RequestOperation},
        logical_model::AvailabilityCellKey,
    },
};

#[derive(Debug)]
pub(super) struct AccessibleModel {
    pub id: String,
    pub owned_by: String,
}

pub(super) async fn get_accessible_models(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
    downstream_protocol: DownstreamProtocol,
) -> Result<Vec<AccessibleModel>, ProxyError> {
    let catalog = app_state
        .catalog()
        .get_models_catalog()
        .await
        .map_err(models_catalog_error)?;
    Ok(collect_accessible_models_from_snapshots(
        catalog.as_ref(),
        &catalog.logical_models,
        api_key,
        downstream_protocol,
    ))
}

fn models_catalog_error(store_err: crate::service::app_state::AppStoreError) -> ProxyError {
    error!("Failed to fetch models catalog from cache: {:?}", store_err);
    ProxyError::gateway(
        ProxyErrorCode::ServerError,
        ExecutionStage::Capability,
        ResponseVisibility::NotVisible,
        None,
        format!("Failed to retrieve models catalog: {store_err:?}"),
    )
}

pub(super) async fn execute_models_listing(
    app_state: Arc<AppState>,
    api_key: Arc<CacheApiKey>,
    downstream_protocol: DownstreamProtocol,
    request_context: Arc<ProxyRequestContext>,
) -> Result<Response<Body>, ProxyError> {
    let request_lease = admit_api_key_request(&app_state, &api_key).await?;
    let mut request_lease = super::runtime::api_key_lease::ApiKeyRequestLeaseFinalizer::new(
        &app_state,
        request_lease,
        request_context.observation(),
    );
    let result = async {
        let models = get_accessible_models(&app_state, &api_key, downstream_protocol).await?;
        let response_body = render_models_response(downstream_protocol, &models)?;
        Ok(Response::builder()
            .status(200)
            .header("content-type", "application/json")
            .body(Body::from(response_body))
            .expect("models response is valid"))
    }
    .await;
    request_lease.release().await;
    result
}

#[derive(Serialize, Debug)]
pub(super) struct ModelListResponse {
    pub object: String,
    pub data: Vec<ModelInfo>,
}

#[derive(Serialize, Debug)]
pub(super) struct ModelInfo {
    pub id: String,
    pub object: String,
    pub owned_by: String,
}

#[derive(Serialize, Debug)]
pub(super) struct GeminiModelListResponse {
    pub models: Vec<GeminiModelInfo>,
}

#[derive(Serialize, Debug)]
pub(super) struct GeminiModelInfo {
    pub name: String,
}

fn render_models_response(
    downstream_protocol: DownstreamProtocol,
    accessible_models: &[AccessibleModel],
) -> Result<String, ProxyError> {
    match downstream_protocol {
        DownstreamProtocol::Gemini => serde_json::to_string(&GeminiModelListResponse {
            models: accessible_models
                .iter()
                .map(|model| GeminiModelInfo {
                    name: format!("models/{}", model.id),
                })
                .collect(),
        }),
        _ => serde_json::to_string(&ModelListResponse {
            object: "list".to_string(),
            data: accessible_models
                .iter()
                .map(|model| ModelInfo {
                    id: model.id.clone(),
                    object: "model".to_string(),
                    owned_by: model.owned_by.clone(),
                })
                .collect(),
        }),
    }
    .map_err(|err| {
        ProxyError::gateway(
            ProxyErrorCode::DownstreamSendError,
            ExecutionStage::DownstreamSend,
            ResponseVisibility::NotVisible,
            None,
            format!("Failed to serialize models list: {err}"),
        )
    })
}

#[cfg(test)]
fn collect_accessible_models(
    catalog: &CacheModelsCatalog,
    api_key: &CacheApiKey,
    downstream_protocol: DownstreamProtocol,
) -> Vec<AccessibleModel> {
    collect_accessible_models_from_snapshots(
        catalog,
        &catalog.logical_models,
        api_key,
        downstream_protocol,
    )
}

fn collect_accessible_models_from_snapshots(
    catalog: &CacheModelsCatalog,
    logical_models: &[CacheLogicalModel],
    api_key: &CacheApiKey,
    downstream_protocol: DownstreamProtocol,
) -> Vec<AccessibleModel> {
    let mut result = Vec::new();
    let mut seen_ids = HashSet::new();

    for provider in catalog
        .providers
        .iter()
        .filter(|provider| provider.is_enabled)
    {
        let mut models = catalog
            .models
            .iter()
            .filter(|model| {
                model.is_enabled
                    && model.is_direct_access_enabled
                    && model.provider_id == provider.id
            })
            .collect::<Vec<_>>();
        models.sort_by(|left, right| left.model_name.cmp(&right.model_name));

        for model in models {
            if !is_model_allowed(api_key, provider, model) {
                continue;
            }
            if !is_direct_model_directory_visible(DirectModelDirectoryInput {
                catalog,
                provider,
                model,
                downstream_protocol,
                requested_patch_suffix: None,
            }) {
                continue;
            }
            push_model(
                &mut result,
                &mut seen_ids,
                format!("{}/{}", provider.provider_key, model.model_name),
                &provider.provider_key,
            );

            if !model.supports_operation(RequestOperation::Conversation) {
                continue;
            }

            let mut suffixes = catalog
                .request_patch_variants
                .iter()
                .filter(|variant| {
                    variant.provider_id == provider.id
                        && (variant.model_id == Some(model.id) || variant.model_id.is_none())
                })
                .filter_map(|variant| variant.suffix.clone())
                .collect::<Vec<_>>();
            suffixes
                .sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
            suffixes.dedup();
            for suffix in suffixes {
                if is_direct_model_directory_visible(DirectModelDirectoryInput {
                    catalog,
                    provider,
                    model,
                    downstream_protocol,
                    requested_patch_suffix: Some(&suffix),
                }) {
                    push_model(
                        &mut result,
                        &mut seen_ids,
                        format!("{}/{}-{}", provider.provider_key, model.model_name, suffix),
                        &provider.provider_key,
                    );
                }
            }
        }
    }

    let evaluated_at_ms = Utc::now().timestamp_millis();
    for public_name in &catalog.logical_public_names {
        let Some(logical_model) = logical_models
            .iter()
            .find(|logical_model| logical_model.id == public_name.logical_model_id)
        else {
            error!(
                "Logical Model directory Registry references missing Logical Model ID {}",
                public_name.logical_model_id
            );
            continue;
        };
        let Some(target) = catalog
            .models
            .iter()
            .find(|model| model.id == logical_model.target_model_id)
        else {
            continue;
        };
        let Some(operation) = [
            RequestOperation::Conversation,
            RequestOperation::ImageGeneration,
            RequestOperation::ImageEdit,
            RequestOperation::Embedding,
            RequestOperation::Rerank,
            RequestOperation::CountTokens,
        ]
        .into_iter()
        .find(|operation| target.supports_operation(*operation)) else {
            continue;
        };
        let Ok(cell) = AvailabilityCellKey::try_new(downstream_protocol, operation) else {
            continue;
        };
        let evaluation = match evaluate_model_availability(ModelAvailabilityInput {
            catalog,
            public_name,
            cell,
            api_key: Some(api_key),
            now_ms: evaluated_at_ms,
        }) {
            Ok(evaluation) => evaluation,
            Err(invariant) => {
                error!(
                    "Logical Model directory availability invariant failed for ID {} revision {}: {}",
                    logical_model.id, logical_model.revision, invariant
                );
                continue;
            }
        };
        if evaluation.cell.request_directory_visible == Some(true) {
            push_model(
                &mut result,
                &mut seen_ids,
                public_name.public_name.clone(),
                "cyder",
            );
        }
    }

    result.sort_by(|left, right| left.id.cmp(&right.id));
    result
}

fn push_model(
    result: &mut Vec<AccessibleModel>,
    seen_ids: &mut HashSet<String>,
    id: String,
    owned_by: &str,
) {
    if seen_ids.insert(id.clone()) {
        result.push(AccessibleModel {
            id,
            owned_by: owned_by.to_string(),
        });
    }
}

fn is_model_allowed(api_key: &CacheApiKey, provider: &CacheProvider, model: &CacheModel) -> bool {
    let decision = evaluate_access_control(api_key, provider, model);
    if decision.is_allowed() {
        true
    } else {
        debug!(
            "Model {}/{} denied for ApiKey ID {}. Reason: {}",
            provider.provider_key,
            model.model_name,
            api_key.id,
            decision
                .denial_reason(&api_key.name)
                .expect("denied ACL decision must have a reason")
        );
        false
    }
}

#[cfg(test)]
mod channel_tests {
    use super::*;
    use crate::service::cache::types::CacheApiKeyAclRule;
    use cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType,
            CompatibleApiRootConfig, KnownApiRootConfig,
        },
        enums::{
            Action, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, RuleScope,
        },
        logical_model::LogicalPublicNameEntry,
        request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
    };

    fn api_key(default_action: Action) -> CacheApiKey {
        CacheApiKey {
            id: 10,
            version_id: 100,
            credential_id: 101,
            revision: 0,
            api_key_hash: "hash".to_string(),
            key_prefix: "prefix".to_string(),
            key_last4: "last4".to_string(),
            name: "operator".to_string(),
            description: None,
            default_action,
            is_enabled: true,
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: Vec::new(),
        }
    }

    fn catalog(channel_type: ChannelType, capability: &str) -> CacheModelsCatalog {
        let channel_config = match channel_type {
            ChannelType::Openai => ChannelConfig::Openai(KnownApiRootConfig::default()),
            ChannelType::OpenaiCompatible => {
                ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
                    generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                        cyder_domain::channel::ChannelType::OpenaiCompatible,
                    ),
                    base_url: "https://upstream.example/v1".to_string(),
                    use_proxy: false,
                })
            }
            _ => panic!("directory fixture only needs OpenAI channel families"),
        };
        CacheModelsCatalog {
            providers: vec![CacheProvider {
                id: 1,
                version_id: 10,
                provider_key: "provider".to_string(),
                name: "Provider".to_string(),
                provider_api_key_mode: ProviderApiKeyMode::Queue,
                channel_type,
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config,
                is_enabled: true,
            }],
            models: vec![CacheModel {
                id: 3,
                version_id: 30,
                provider_id: 1,
                model_name: "physical".to_string(),
                real_model_name: None,
                capabilities: vec![capability.to_string()],
                default_image_tool_model_id: None,
                billing_profiles: Vec::new(),
                is_enabled: true,
                is_direct_access_enabled: true,
            }],
            logical_models: Vec::new(),
            logical_public_names: Vec::new(),
            request_patch_variants: Vec::new(),
        }
    }

    fn suffix_variant(
        id: i64,
        contract: ApiRequestContractId,
        enabled: bool,
        exposed: bool,
    ) -> CatalogRequestPatchVariant {
        CatalogRequestPatchVariant {
            id,
            version_id: id * 10,
            provider_id: 1,
            request_contract: contract,
            model_id: Some(3),
            suffix: Some("fast".to_string()),
            enabled,
            expose_in_models: exposed,
            rules: enabled
                .then(|| CatalogRequestPatchRule {
                    variant_id: id,
                    version_id: id * 10,
                    ordinal: 1,
                    placement: RequestPatchPlacement::Header,
                    target: "x-directory-test".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some("\"enabled\"".to_string()),
                    description: None,
                    created_at: 1,
                    updated_at: 1,
                })
                .into_iter()
                .collect(),
        }
    }

    fn logical(catalog: &mut CacheModelsCatalog) {
        catalog.models[0].is_direct_access_enabled = false;
        catalog.logical_models.push(CacheLogicalModel {
            id: 41,
            version_id: 410,
            name: "public".to_string(),
            target_model_id: 3,
            capability_policy: "FOLLOW_TARGET".into(),
            declared_capabilities: Vec::new(),
            is_enabled: true,
            revision: 1,
        });
        catalog.logical_public_names.extend([
            LogicalPublicNameEntry {
                public_name: "public".to_string(),
                logical_model_id: 41,
                base_name: "public".to_string(),
                suffix: None,
                provenance: Vec::new(),
            },
            LogicalPublicNameEntry {
                public_name: "public-fast".to_string(),
                logical_model_id: 41,
                base_name: "public".to_string(),
                suffix: Some("fast".to_string()),
                provenance: Vec::new(),
            },
        ]);
    }

    fn ids(
        catalog: &CacheModelsCatalog,
        api_key: &CacheApiKey,
        protocol: DownstreamProtocol,
    ) -> Vec<String> {
        collect_accessible_models(catalog, api_key, protocol)
            .into_iter()
            .map(|model| model.id)
            .collect()
    }

    #[test]
    fn direct_directory_uses_channel_candidates_and_contract_scoped_tombstones() {
        let mut catalog = catalog(ChannelType::Openai, "CONVERSATION");
        let base_proof = crate::service::channel_planner::evaluate_static_channel_apis(
            crate::service::channel_planner::StaticChannelApiInput {
                provider: &catalog.providers[0],
                model: &catalog.models[0],
                request_patch_variants: &catalog.request_patch_variants,
                requested_patch_suffix: None,
                operation: RequestOperation::Conversation,
                is_stream: false,
            },
        );
        assert!(base_proof.is_ok(), "{base_proof:?}");
        catalog.request_patch_variants.extend([
            suffix_variant(50, ApiRequestContractId::Responses, true, true),
            suffix_variant(51, ApiRequestContractId::ChatCompletions, true, true),
        ]);
        let base_after_suffixes = crate::service::channel_planner::evaluate_static_channel_apis(
            crate::service::channel_planner::StaticChannelApiInput {
                provider: &catalog.providers[0],
                model: &catalog.models[0],
                request_patch_variants: &catalog.request_patch_variants,
                requested_patch_suffix: None,
                operation: RequestOperation::Conversation,
                is_stream: false,
            },
        );
        assert!(base_after_suffixes.is_ok(), "{base_after_suffixes:?}");
        for protocol in DownstreamProtocol::ALL {
            let models = ids(&catalog, &api_key(Action::Allow), protocol);
            assert!(
                models.contains(&"provider/physical".to_string()),
                "{protocol:?}: {models:?}"
            );
            assert!(
                models.contains(&"provider/physical-fast".to_string()),
                "{protocol:?}: {models:?}"
            );
        }

        catalog.request_patch_variants.extend([
            suffix_variant(52, ApiRequestContractId::Responses, false, false),
            suffix_variant(53, ApiRequestContractId::ChatCompletions, false, false),
        ]);
        let models = ids(
            &catalog,
            &api_key(Action::Allow),
            DownstreamProtocol::Openai,
        );
        assert!(models.contains(&"provider/physical".to_string()));
        assert!(!models.contains(&"provider/physical-fast".to_string()));
    }

    #[test]
    fn utility_kinds_are_only_listed_in_applicable_protocol_directories() {
        let embeddings = catalog(ChannelType::Openai, "EMBEDDING");
        assert!(
            ids(
                &embeddings,
                &api_key(Action::Allow),
                DownstreamProtocol::Openai
            )
            .contains(&"provider/physical".to_string())
        );
        for protocol in [
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            assert!(ids(&embeddings, &api_key(Action::Allow), protocol).is_empty());
        }

        let rerank = catalog(ChannelType::OpenaiCompatible, "RERANK");
        assert!(
            ids(&rerank, &api_key(Action::Allow), DownstreamProtocol::Openai)
                .contains(&"provider/physical".to_string())
        );
    }

    #[test]
    fn logical_directory_keeps_independent_acl_and_physical_target_identity() {
        let mut catalog = catalog(ChannelType::Openai, "CONVERSATION");
        catalog.request_patch_variants.extend([
            suffix_variant(50, ApiRequestContractId::Responses, true, true),
            suffix_variant(51, ApiRequestContractId::ChatCompletions, true, true),
        ]);
        logical(&mut catalog);
        let mut key = api_key(Action::Deny);
        key.acl_rules.push(CacheApiKeyAclRule {
            id: 70,
            effect: Action::Allow,
            priority: 1,
            scope: RuleScope::LogicalModel,
            provider_id: None,
            model_id: None,
            logical_model_id: Some(41),
            is_enabled: true,
            description: None,
        });
        let models = ids(&catalog, &key, DownstreamProtocol::Openai);
        assert_eq!(
            models,
            vec!["public".to_string(), "public-fast".to_string()]
        );
    }

    #[test]
    fn protocol_response_shapes_preserve_only_public_directory_fields() {
        let models = vec![AccessibleModel {
            id: "public".to_string(),
            owned_by: "cyder".to_string(),
        }];
        let openai: serde_json::Value = serde_json::from_str(
            &render_models_response(DownstreamProtocol::Openai, &models).unwrap(),
        )
        .unwrap();
        assert_eq!(openai["data"][0]["id"], "public");
        assert_eq!(openai["data"][0]["owned_by"], "cyder");
        let gemini: serde_json::Value = serde_json::from_str(
            &render_models_response(DownstreamProtocol::Gemini, &models).unwrap(),
        )
        .unwrap();
        assert_eq!(gemini["models"][0]["name"], "models/public");
    }
}
