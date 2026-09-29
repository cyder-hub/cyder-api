use std::{collections::HashSet, sync::Arc};

use axum::{body::Body, response::Response};
use chrono::Utc;

mod pagination;
mod projection;

use pagination::{ListOptions, ListPage, paginate_models};
use projection::{
    CatalogModelView, GeminiMethod, direct_gemini_methods, logical_gemini_methods, render_model,
    render_models_page,
};

use super::{
    ExecutionStage, ProtocolErrorResponseAdapter, ProxyError, ProxyErrorCode, ResponseVisibility,
    auth::admit_api_key_request, request_context::ProxyRequestContext, request_query::ProxyQuery,
};
use cyder_tools::log::{debug, error};
use {
    crate::service::{
        app_state::AppState,
        cache::types::{
            CacheApiKey, CacheLogicalModel, CacheModel, CacheModelsCatalog, CacheProvider,
        },
        model_availability::{
            DirectModelDirectoryInput, ModelAvailabilityGroupAccess, ModelAvailabilityInput,
            evaluate_model_availability, is_direct_model_directory_visible,
        },
    },
    cyder_domain::{
        enums::{DownstreamProtocol, RequestOperation},
        logical_model::AvailabilityCellKey,
        user_group::{ModelAccessTarget, PhysicalModelIdentity, evaluate_user_model_access},
    },
};

pub(super) async fn get_accessible_models(
    app_state: &Arc<AppState>,
    api_key: &CacheApiKey,
    downstream_protocol: DownstreamProtocol,
) -> Result<Vec<CatalogModelView>, ProxyError> {
    let (access, user_id) = app_state
        .user_model_access()
        .trusted_key_lease(api_key)
        .await
        .map_err(|error| {
            ProxyError::gateway(
                ProxyErrorCode::ServerError,
                ExecutionStage::Capability,
                ResponseVisibility::NotVisible,
                None,
                format!("User model access is unavailable: {error}"),
            )
        })?;
    let catalog = app_state
        .catalog()
        .get_models_catalog()
        .await
        .map_err(models_catalog_error)?;
    Ok(collect_accessible_models_from_snapshots(
        catalog.as_ref(),
        &catalog.logical_models,
        api_key,
        ModelAvailabilityGroupAccess {
            user_id,
            snapshot: access.snapshot(),
        },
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

pub(super) enum LocalModelsOperation {
    List(ListOptions),
    Retrieve(String),
}

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct LocalModelsPause {
    pub entered: Arc<tokio::sync::Notify>,
    pub resume: Arc<tokio::sync::Notify>,
}

pub(super) fn prepare_models_operation(
    protocol: DownstreamProtocol,
    query: &ProxyQuery,
    requested_id: Option<&str>,
) -> Result<LocalModelsOperation, ProxyError> {
    if let Some(id) = requested_id {
        if id.is_empty() || id.split('/').any(str::is_empty) || id.chars().any(char::is_control) {
            return Err(ProxyError::gateway(
                ProxyErrorCode::InvalidRequestError,
                ExecutionStage::Parse,
                ResponseVisibility::NotVisible,
                Some("The model ID is invalid.".to_owned()),
                "invalid local model ID shape",
            ));
        }
        return Ok(LocalModelsOperation::Retrieve(id.to_owned()));
    }
    let options = ListOptions::parse(protocol, query).map_err(|error| {
        ProxyError::gateway(
            ProxyErrorCode::InvalidRequestError,
            ExecutionStage::Parse,
            ResponseVisibility::NotVisible,
            Some(error.public_message().to_owned()),
            format!("invalid local models pagination: {error:?}"),
        )
    })?;
    Ok(LocalModelsOperation::List(options))
}

pub(super) async fn execute_models_operation(
    app_state: Arc<AppState>,
    api_key: Arc<CacheApiKey>,
    downstream_protocol: DownstreamProtocol,
    operation: LocalModelsOperation,
    request_context: Arc<ProxyRequestContext>,
    #[cfg(test)] test_pause: Option<LocalModelsPause>,
) -> Result<Response<Body>, ProxyError> {
    let request_lease = admit_api_key_request(&app_state, &api_key).await?;
    let mut request_lease = super::runtime::api_key_lease::ApiKeyRequestLeaseFinalizer::new(
        request_lease,
        request_context.observation(),
    );
    #[cfg(test)]
    if let Some(pause) = test_pause {
        pause.entered.notify_one();
        pause.resume.notified().await;
    }
    let result = async {
        let models = get_accessible_models(&app_state, &api_key, downstream_protocol).await?;
        let response_body = match operation {
            LocalModelsOperation::List(options) => {
                let page = paginate_models(&models, options, api_key.id).map_err(|error| {
                    ProxyError::gateway(
                        ProxyErrorCode::InvalidRequestError,
                        ExecutionStage::Capability,
                        ResponseVisibility::NotVisible,
                        Some(error.public_message().to_owned()),
                        format!("invalid local models pagination: {error:?}"),
                    )
                })?;
                render_models_response(downstream_protocol, &page)?
            }
            LocalModelsOperation::Retrieve(id) => {
                let Some(model) = models.iter().find(|model| model.id == id) else {
                    return Ok(ProtocolErrorResponseAdapter::for_request(
                        downstream_protocol,
                        Arc::clone(&request_context),
                    )
                    .local_model_not_found_response());
                };
                render_model(downstream_protocol, model).map_err(models_serialization_error)?
            }
        };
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

fn render_models_response(
    downstream_protocol: DownstreamProtocol,
    page: &ListPage,
) -> Result<String, ProxyError> {
    render_models_page(downstream_protocol, page).map_err(models_serialization_error)
}

#[cfg(test)]
fn render_models_response_for_test(
    downstream_protocol: DownstreamProtocol,
    models: &[CatalogModelView],
) -> Result<String, ProxyError> {
    let options = ListOptions::parse(downstream_protocol, &ProxyQuery::default()).unwrap();
    let page = paginate_models(models, options, 1).unwrap();
    render_models_response(downstream_protocol, &page)
}

fn models_serialization_error(err: serde_json::Error) -> ProxyError {
    ProxyError::gateway(
        ProxyErrorCode::DownstreamSendError,
        ExecutionStage::DownstreamSend,
        ResponseVisibility::NotVisible,
        None,
        format!("Failed to serialize local model response: {err}"),
    )
}

#[cfg(test)]
fn collect_accessible_models(
    catalog: &CacheModelsCatalog,
    api_key: &CacheApiKey,
    downstream_protocol: DownstreamProtocol,
) -> Vec<CatalogModelView> {
    let access = test_allow_group_snapshot();
    collect_accessible_models_from_snapshots(
        catalog,
        &catalog.logical_models,
        api_key,
        ModelAvailabilityGroupAccess {
            user_id: 1,
            snapshot: &access,
        },
        downstream_protocol,
    )
}

fn collect_accessible_models_from_snapshots(
    catalog: &CacheModelsCatalog,
    logical_models: &[CacheLogicalModel],
    api_key: &CacheApiKey,
    group_access: ModelAvailabilityGroupAccess<'_>,
    downstream_protocol: DownstreamProtocol,
) -> Vec<CatalogModelView> {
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
            if !is_model_allowed(group_access, provider, model) {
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
                if downstream_protocol == DownstreamProtocol::Gemini {
                    direct_gemini_methods(catalog, provider, model, None)
                } else {
                    Vec::new()
                },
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
                        if downstream_protocol == DownstreamProtocol::Gemini {
                            direct_gemini_methods(catalog, provider, model, Some(&suffix))
                        } else {
                            Vec::new()
                        },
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
            group_access: Some(group_access),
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
                if downstream_protocol == DownstreamProtocol::Gemini {
                    logical_gemini_methods(
                        catalog,
                        api_key,
                        group_access,
                        public_name,
                        evaluated_at_ms,
                    )
                } else {
                    Vec::new()
                },
            );
        }
    }

    result.sort_by(|left, right| left.id.cmp(&right.id));
    result
}

fn push_model(
    result: &mut Vec<CatalogModelView>,
    seen_ids: &mut HashSet<String>,
    id: String,
    owned_by: &str,
    gemini_methods: Vec<GeminiMethod>,
) {
    if seen_ids.insert(id.clone()) {
        result.push(CatalogModelView {
            id,
            owned_by: owned_by.to_string(),
            gemini_methods,
        });
    }
}

fn is_model_allowed(
    access: ModelAvailabilityGroupAccess<'_>,
    provider: &CacheProvider,
    model: &CacheModel,
) -> bool {
    let Ok(physical) = PhysicalModelIdentity::try_new(provider.id, model.id) else {
        return false;
    };
    let decision = evaluate_user_model_access(
        access.user_id,
        &access.snapshot.members,
        &access.snapshot.groups,
        ModelAccessTarget::Direct(physical),
    );
    if decision.is_allowed() {
        true
    } else {
        debug!(
            "Model {}/{} denied for User ID {} by group access",
            provider.provider_key, model.model_name, access.user_id,
        );
        false
    }
}

#[cfg(test)]
fn test_allow_group_snapshot() -> cyder_database::user_group::GroupAccessSnapshot {
    use cyder_domain::user_group::{
        GroupAction, UserGroup, UserGroupMember, UserGroupState, UserModelAccessPolicy,
    };
    cyder_database::user_group::GroupAccessSnapshot {
        policy: UserModelAccessPolicy {
            default_group_id: None,
            access_revision: 1,
            updated_at: 0,
        },
        groups: vec![UserGroup {
            state: UserGroupState {
                id: 1,
                name: "fixture-access".into(),
                description: None,
                default_action: GroupAction::Allow,
                is_enabled: true,
                revision: 0,
                created_at: 0,
                updated_at: 0,
                deleted_at: None,
            },
            rules: vec![],
        }],
        members: vec![UserGroupMember {
            user_id: 1,
            group_id: 1,
        }],
    }
}

#[cfg(test)]
mod channel_tests {
    use super::*;
    use cyder_domain::{
        channel::{
            ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType,
            CompatibleApiRootConfig, KnownApiRootConfig,
        },
        enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
        logical_model::LogicalPublicNameEntry,
        request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
        user_group::{GroupAction, GroupModelRule, GroupRuleTarget},
    };

    fn api_key() -> CacheApiKey {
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
            is_enabled: true,
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
        }
    }

    fn catalog(channel_type: ChannelType, capability: &str) -> CacheModelsCatalog {
        let channel_config = match channel_type {
            ChannelType::Openai => ChannelConfig::Openai(KnownApiRootConfig::default()),
            ChannelType::Gemini => {
                ChannelConfig::Gemini(KnownApiRootConfig::for_channel(ChannelType::Gemini))
            }
            ChannelType::Siliconflow => ChannelConfig::Siliconflow(
                KnownApiRootConfig::for_channel(ChannelType::Siliconflow),
            ),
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
            let models = ids(&catalog, &api_key(), protocol);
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
        let models = ids(&catalog, &api_key(), DownstreamProtocol::Openai);
        assert!(models.contains(&"provider/physical".to_string()));
        assert!(!models.contains(&"provider/physical-fast".to_string()));
    }

    #[test]
    fn utility_kinds_are_only_listed_in_applicable_protocol_directories() {
        let embeddings = catalog(ChannelType::Openai, "EMBEDDING");
        assert!(
            ids(&embeddings, &api_key(), DownstreamProtocol::Openai)
                .contains(&"provider/physical".to_string())
        );
        for protocol in [
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            assert!(ids(&embeddings, &api_key(), protocol).is_empty());
        }

        let rerank = catalog(ChannelType::OpenaiCompatible, "RERANK");
        assert!(
            ids(&rerank, &api_key(), DownstreamProtocol::Openai)
                .contains(&"provider/physical".to_string())
        );
    }

    #[test]
    fn logical_directory_requires_both_group_layers_and_preserves_physical_target_identity() {
        let mut catalog = catalog(ChannelType::Openai, "CONVERSATION");
        catalog.request_patch_variants.extend([
            suffix_variant(50, ApiRequestContractId::Responses, true, true),
            suffix_variant(51, ApiRequestContractId::ChatCompletions, true, true),
        ]);
        logical(&mut catalog);
        let key = api_key();
        let mut access = test_allow_group_snapshot();
        access.groups[0].state.default_action = GroupAction::Deny;
        access.groups[0].rules = vec![
            GroupModelRule {
                effect: GroupAction::Allow,
                target: GroupRuleTarget::Model(3),
            },
            GroupModelRule {
                effect: GroupAction::Allow,
                target: GroupRuleTarget::LogicalModel(41),
            },
        ];
        let models = collect_accessible_models_from_snapshots(
            &catalog,
            &catalog.logical_models,
            &key,
            ModelAvailabilityGroupAccess {
                user_id: 1,
                snapshot: &access,
            },
            DownstreamProtocol::Openai,
        )
        .into_iter()
        .map(|model| model.id)
        .collect::<Vec<_>>();
        assert_eq!(
            models,
            vec!["public".to_string(), "public-fast".to_string()]
        );
        access.groups[0].rules.pop();
        assert!(
            collect_accessible_models_from_snapshots(
                &catalog,
                &catalog.logical_models,
                &key,
                ModelAvailabilityGroupAccess {
                    user_id: 1,
                    snapshot: &access
                },
                DownstreamProtocol::Openai,
            )
            .is_empty()
        );
    }

    #[test]
    fn protocol_response_shapes_preserve_only_public_directory_fields() {
        let models = vec![CatalogModelView {
            id: "public".to_string(),
            owned_by: "cyder".to_string(),
            gemini_methods: Vec::new(),
        }];
        let openai: serde_json::Value = serde_json::from_str(
            &render_models_response_for_test(DownstreamProtocol::Openai, &models).unwrap(),
        )
        .unwrap();
        assert_eq!(openai["data"][0]["id"], "public");
        assert_eq!(openai["data"][0]["owned_by"], "cyder");
        assert_eq!(openai["data"][0]["created"], 0);
        let anthropic: serde_json::Value = serde_json::from_str(
            &render_models_response_for_test(DownstreamProtocol::Anthropic, &models).unwrap(),
        )
        .unwrap();
        assert_eq!(anthropic["data"][0]["display_name"], "public");
        assert_eq!(
            anthropic["data"][0]["capabilities"],
            serde_json::Value::Null
        );
        let gemini: serde_json::Value = serde_json::from_str(
            &render_models_response_for_test(DownstreamProtocol::Gemini, &models).unwrap(),
        )
        .unwrap();
        assert_eq!(gemini["models"][0]["name"], "models/public");
    }

    #[test]
    fn downstream_api_projection_uses_only_public_identity_and_fixed_unknown_values() {
        let view = CatalogModelView {
            id: "public-name".to_string(),
            owned_by: "cyder".to_string(),
            gemini_methods: vec![GeminiMethod::GenerateContent, GeminiMethod::CountTokens],
        };
        let openai = serde_json::to_value(view.openai()).unwrap();
        assert_eq!(
            openai,
            serde_json::json!({
                "id":"public-name", "object":"model", "created":0, "owned_by":"cyder"
            })
        );
        let anthropic = serde_json::to_value(view.anthropic()).unwrap();
        assert_eq!(
            anthropic,
            serde_json::json!({
                "id":"public-name", "type":"model", "display_name":"public-name",
                "created_at":"1970-01-01T00:00:00Z", "capabilities":null,
                "max_input_tokens":null, "max_tokens":null
            })
        );
        let gemini = serde_json::to_value(view.gemini()).unwrap();
        assert_eq!(
            gemini,
            serde_json::json!({
                "name":"models/public-name", "baseModelId":"public-name", "version":"unknown",
                "displayName":"public-name", "supportedGenerationMethods":["generateContent","countTokens"]
            })
        );
        for (protocol, expected) in [
            (DownstreamProtocol::Openai, openai),
            (DownstreamProtocol::Anthropic, anthropic),
            (DownstreamProtocol::Gemini, gemini),
        ] {
            let list: serde_json::Value = serde_json::from_str(
                &render_models_response_for_test(protocol, std::slice::from_ref(&view)).unwrap(),
            )
            .unwrap();
            let item = if protocol == DownstreamProtocol::Gemini {
                &list["models"][0]
            } else {
                &list["data"][0]
            };
            assert_eq!(*item, expected);
        }
    }

    #[test]
    fn downstream_api_projection_gemini_methods_require_static_capability_and_stream_proof() {
        let mut catalog = catalog(ChannelType::Gemini, "CONVERSATION");
        catalog.models[0]
            .capabilities
            .push("COUNT_TOKENS".to_owned());
        let views = collect_accessible_models(&catalog, &api_key(), DownstreamProtocol::Gemini);
        assert_eq!(
            views
                .iter()
                .map(|view| view.id.as_str())
                .collect::<Vec<_>>(),
            ["provider/physical"]
        );
        assert_eq!(
            views[0].gemini_methods,
            [
                GeminiMethod::GenerateContent,
                GeminiMethod::StreamGenerateContent,
                GeminiMethod::CountTokens
            ]
        );

        let count_only = self::catalog(ChannelType::Gemini, "COUNT_TOKENS");
        let count_views =
            collect_accessible_models(&count_only, &api_key(), DownstreamProtocol::Gemini);
        assert_eq!(count_views.len(), 1);
        assert_eq!(count_views[0].gemini_methods, [GeminiMethod::CountTokens]);

        let nonstream = self::catalog(ChannelType::Siliconflow, "IMAGE_GENERATION");
        let static_stream = crate::service::channel_planner::evaluate_static_channel_apis(
            crate::service::channel_planner::StaticChannelApiInput {
                provider: &nonstream.providers[0],
                model: &nonstream.models[0],
                request_patch_variants: &nonstream.request_patch_variants,
                requested_patch_suffix: None,
                operation: RequestOperation::ImageGeneration,
                is_stream: true,
            },
        );
        assert!(static_stream.is_err(), "{static_stream:?}");
        let nonstream_views =
            collect_accessible_models(&nonstream, &api_key(), DownstreamProtocol::Gemini);
        assert_eq!(nonstream_views.len(), 1);
        assert!(nonstream_views[0].gemini_methods.is_empty());
        for (channel, capability) in [
            (ChannelType::Openai, "EMBEDDING"),
            (ChannelType::OpenaiCompatible, "RERANK"),
        ] {
            let utility_only = self::catalog(channel, capability);
            let openai_views =
                collect_accessible_models(&utility_only, &api_key(), DownstreamProtocol::Openai);
            assert_eq!(openai_views.len(), 1);
            assert!(openai_views[0].gemini_methods.is_empty());
            assert!(
                collect_accessible_models(&utility_only, &api_key(), DownstreamProtocol::Gemini,)
                    .is_empty()
            );
        }
    }

    #[test]
    fn downstream_api_projection_image_only_models_do_not_advertise_gemini_generation() {
        for capability in ["IMAGE_GENERATION", "IMAGE_EDIT"] {
            let mut catalog = catalog(ChannelType::Gemini, capability);
            let direct_views =
                collect_accessible_models(&catalog, &api_key(), DownstreamProtocol::Gemini);
            logical(&mut catalog);
            let logical_views =
                collect_accessible_models(&catalog, &api_key(), DownstreamProtocol::Gemini);
            for (views, expected_id) in [
                (direct_views, "provider/physical"),
                (logical_views, "public"),
            ] {
                assert_eq!(views.len(), 1, "{capability}");
                assert_eq!(views[0].id, expected_id);
                let response: serde_json::Value = serde_json::from_str(
                    &render_models_response_for_test(DownstreamProtocol::Gemini, &views).unwrap(),
                )
                .unwrap();
                assert_eq!(
                    response["models"][0]["supportedGenerationMethods"],
                    serde_json::json!([]),
                    "{capability}: {expected_id}"
                );
            }
        }
    }

    #[test]
    fn downstream_api_projection_logical_suffix_and_count_only_preserve_directory_membership() {
        let mut catalog = catalog(ChannelType::Gemini, "CONVERSATION");
        catalog.request_patch_variants.push(suffix_variant(
            50,
            ApiRequestContractId::GeminiGenerateContent,
            true,
            true,
        ));
        catalog.models[0]
            .capabilities
            .push("COUNT_TOKENS".to_owned());
        logical(&mut catalog);
        let views = collect_accessible_models(&catalog, &api_key(), DownstreamProtocol::Gemini);
        assert_eq!(
            views
                .iter()
                .map(|view| view.id.as_str())
                .collect::<Vec<_>>(),
            ["public", "public-fast"]
        );
        assert!(views.iter().all(|view| view.owned_by == "cyder"));
        assert_eq!(
            views[0].gemini_methods,
            [
                GeminiMethod::GenerateContent,
                GeminiMethod::StreamGenerateContent,
                GeminiMethod::CountTokens
            ]
        );
        assert_eq!(
            views[1].gemini_methods,
            [
                GeminiMethod::GenerateContent,
                GeminiMethod::StreamGenerateContent
            ],
            "CountTokens is not applicable to a Logical suffix cell"
        );

        let mut count_only = self::catalog(ChannelType::Gemini, "COUNT_TOKENS");
        logical(&mut count_only);
        assert!(
            collect_accessible_models(&count_only, &api_key(), DownstreamProtocol::Gemini,)
                .is_empty(),
            "CountTokens-only Logical cell remains non-directory-bearing"
        );
    }
}
