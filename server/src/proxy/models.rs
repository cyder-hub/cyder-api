use std::{collections::HashSet, sync::Arc};

use axum::{body::Body, response::Response};
use chrono::Utc;
use serde::Serialize;

use super::{
    ExecutionStage, ProxyError, ProxyErrorCode, ResponseVisibility,
    auth::admit_api_key_request_with_evidence, auth::evaluate_access_control,
    request_context::ProxyRequestContext,
};
use cyder_tools::log::{debug, error};
use {
    crate::service::{
        app_state::AppState,
        cache::types::{
            CacheApiKey, CacheLogicalModel, CacheModel, CacheModelsCatalog, CacheProvider,
        },
        model_availability::{
            ModelAvailabilityInput, evaluate_model_availability,
            evaluate_selected_source_capability,
        },
        request_patch::resolve_request_patch_plan,
        source_selector::select_source,
    },
    cyder_domain::{
        enums::{DownstreamProtocol, ModelKind, RequestOperation},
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
    let evidence = request_context
        .evidence()
        .expect("authenticated request evidence should be attached");
    let request_lease =
        admit_api_key_request_with_evidence(&app_state, &api_key, &evidence).await?;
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
            let Ok(selection) = select_source(provider, model, downstream_protocol) else {
                continue;
            };
            if !is_selected_model_statically_executable(
                model,
                &selection.source,
                downstream_protocol,
            ) {
                continue;
            }
            push_model(
                &mut result,
                &mut seen_ids,
                format!("{}/{}", provider.provider_key, model.model_name),
                &provider.provider_key,
            );

            if model.model_kind != ModelKind::Chat {
                continue;
            }

            let mut suffixes = catalog
                .request_patch_variants
                .iter()
                .filter(|variant| {
                    variant.enabled
                        && variant.source_id == selection.source.id
                        && (variant.model_id.is_some_and(|id| id == model.id)
                            || variant.model_id.is_none())
                })
                .filter_map(|variant| variant.suffix.clone())
                .collect::<Vec<_>>();
            suffixes
                .sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
            suffixes.dedup();
            for suffix in suffixes {
                let evaluation = resolve_request_patch_plan(
                    &catalog.request_patch_variants,
                    selection.source.id,
                    Some(model.id),
                    Some(&suffix),
                );
                if evaluation.executable && evaluation.exposed_in_models {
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
        let operation = match logical_model.model_kind {
            ModelKind::Chat => RequestOperation::Generation,
            ModelKind::Embedding => RequestOperation::Embedding,
            ModelKind::Rerank => RequestOperation::Rerank,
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

fn is_selected_model_statically_executable(
    model: &CacheModel,
    source: &crate::service::cache::types::CacheUpstreamSource,
    downstream_protocol: DownstreamProtocol,
) -> bool {
    let operation = match model.model_kind {
        ModelKind::Chat => RequestOperation::Generation,
        ModelKind::Embedding => RequestOperation::Embedding,
        ModelKind::Rerank => RequestOperation::Rerank,
    };
    AvailabilityCellKey::try_new(downstream_protocol, operation)
        .is_ok_and(|cell| evaluate_selected_source_capability(cell, source).executable())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::cache::types::{CacheApiKeyAclRule, CacheUpstreamSource};
    use cyder_domain::enums::{
        Action, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement, RuleScope,
        UpstreamProfileType,
    };
    use cyder_domain::logical_model::{
        LogicalPublicNameEntry, LogicalPublicNameProvenance, LogicalPublicNameProvenanceKind,
    };
    use cyder_domain::request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant};

    fn allow_all_api_key() -> CacheApiKey {
        CacheApiKey {
            id: 10,
            version_id: 100,
            credential_id: 101,
            revision: 0,
            api_key_hash: "hash".to_string(),
            key_prefix: "prefix".to_string(),
            key_last4: "last4".to_string(),
            name: "test".to_string(),
            description: None,
            default_action: Action::Allow,
            is_enabled: true,
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: vec![],
        }
    }

    fn catalog(source_enabled: bool, with_suffix: bool) -> CacheModelsCatalog {
        let variants = with_suffix.then(|| CatalogRequestPatchVariant {
            id: 4,
            version_id: 40,
            source_id: 2,
            model_id: None,
            suffix: Some("fast".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![CatalogRequestPatchRule {
                variant_id: 4,
                version_id: 40,
                ordinal: 1,
                placement: RequestPatchPlacement::Body,
                target: "/temperature".to_string(),
                operation: RequestPatchOperation::Set,
                value_json: Some("0.2".to_string()),
                description: None,
                created_at: 1,
                updated_at: 1,
            }],
        });
        CacheModelsCatalog {
            providers: vec![CacheProvider {
                id: 1,
                version_id: 10,
                provider_key: "openai".to_string(),
                name: "OpenAI".to_string(),
                provider_api_key_mode: ProviderApiKeyMode::Queue,
                is_enabled: true,
                upstream_sources: vec![CacheUpstreamSource {
                    id: 2,
                    version_id: 20,
                    profile_type: UpstreamProfileType::Openai,
                    reported_cost_profile: cyder_domain::enums::ReportedCostProfile::None,
                    base_url: "https://example.test".to_string(),
                    use_proxy: false,
                    chat_completions_enabled: Some(true),
                    chat_completions_path_override: None,
                    embeddings_enabled: Some(true),
                    embeddings_path_override: None,
                    rerank_enabled: Some(false),
                    rerank_path_override: None,
                    is_enabled: source_enabled,
                    is_default: true,
                }],
            }],
            models: vec![CacheModel {
                id: 3,
                version_id: 30,
                provider_id: 1,
                model_name: "gpt-4o".to_string(),
                real_model_name: None,
                model_kind: cyder_domain::enums::ModelKind::Chat,
                billing_mode: cyder_domain::enums::BillingMode::Metered,
                source_selection_mode: "INHERIT_ALL".to_string(),
                source_bindings: vec![],
                rate_card_binding: None,
                is_enabled: true,
                is_direct_access_enabled: true,
            }],
            logical_models: vec![],
            logical_public_names: vec![],
            request_patch_variants: variants.into_iter().collect(),
        }
    }

    fn logical_model(
        id: i64,
        name: &str,
        target_model_id: i64,
        model_kind: ModelKind,
        is_enabled: bool,
    ) -> CacheLogicalModel {
        CacheLogicalModel {
            id,
            version_id: id * 10,
            name: name.to_string(),
            model_kind,
            target_model_id,
            is_enabled,
            revision: 0,
        }
    }

    fn logical_public_name(
        logical_model_id: i64,
        base_name: &str,
        suffix: Option<&str>,
    ) -> LogicalPublicNameEntry {
        LogicalPublicNameEntry {
            public_name: suffix.map_or_else(
                || base_name.to_string(),
                |suffix| format!("{base_name}-{suffix}"),
            ),
            logical_model_id,
            base_name: base_name.to_string(),
            suffix: suffix.map(str::to_string),
            provenance: Vec::new(),
        }
    }

    #[test]
    fn models_listing_uses_selected_source_and_exposure() {
        let disabled = collect_accessible_models(
            &catalog(false, true),
            &allow_all_api_key(),
            DownstreamProtocol::Openai,
        );
        assert!(disabled.is_empty());

        let enabled = collect_accessible_models(
            &catalog(true, true),
            &allow_all_api_key(),
            DownstreamProtocol::Openai,
        );
        assert!(enabled.iter().any(|model| model.id == "openai/gpt-4o"));
        assert!(enabled.iter().any(|model| model.id == "openai/gpt-4o-fast"));
    }

    #[test]
    fn direct_access_flag_hides_physical_family_but_keeps_logical_name_in_all_protocols() {
        let mut catalog = catalog(true, true);
        catalog.models[0].is_direct_access_enabled = false;
        catalog.logical_models = vec![logical_model(11, "public-chat", 3, ModelKind::Chat, true)];
        catalog.logical_public_names = vec![
            logical_public_name(11, "public-chat", None),
            logical_public_name(11, "public-chat", Some("fast")),
        ];

        for protocol in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let models = collect_accessible_models(&catalog, &allow_all_api_key(), protocol);
            assert!(models.iter().all(|model| model.id != "openai/gpt-4o"));
            assert!(models.iter().all(|model| model.id != "openai/gpt-4o-fast"));
            assert!(models.iter().any(|model| model.id == "public-chat"));
            assert!(models.iter().any(|model| model.id == "public-chat-fast"));
        }

        catalog.models[0].is_direct_access_enabled = true;
        let reopened =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai);
        assert!(reopened.iter().any(|model| model.id == "openai/gpt-4o"));
        assert!(
            reopened
                .iter()
                .any(|model| model.id == "openai/gpt-4o-fast")
        );
        assert!(reopened.iter().any(|model| model.id == "public-chat"));
        assert!(reopened.iter().any(|model| model.id == "public-chat-fast"));
    }

    #[test]
    fn r54_models_directory_consumes_shared_availability_directory_flags() {
        let mut catalog = catalog(true, true);
        catalog.models[0].is_direct_access_enabled = false;
        catalog.logical_models = vec![logical_model(11, "public-chat", 3, ModelKind::Chat, true)];
        catalog.logical_public_names = vec![
            logical_public_name(11, "public-chat", None),
            logical_public_name(11, "public-chat", Some("fast")),
        ];
        let api_key = allow_all_api_key();

        for protocol in DownstreamProtocol::ALL {
            let directory = collect_accessible_models(&catalog, &api_key, protocol);
            let cell = match protocol {
                DownstreamProtocol::Openai => {
                    cyder_domain::logical_model::AvailabilityCellKey::OPENAI_GENERATION
                }
                DownstreamProtocol::Responses => {
                    cyder_domain::logical_model::AvailabilityCellKey::RESPONSES_GENERATION
                }
                DownstreamProtocol::Anthropic => {
                    cyder_domain::logical_model::AvailabilityCellKey::ANTHROPIC_GENERATION
                }
                DownstreamProtocol::Gemini => {
                    cyder_domain::logical_model::AvailabilityCellKey::GEMINI_GENERATION
                }
            };
            for public_name in &catalog.logical_public_names {
                let shared = crate::service::model_availability::evaluate_model_availability(
                    crate::service::model_availability::ModelAvailabilityInput {
                        catalog: &catalog,
                        public_name,
                        cell,
                        api_key: Some(&api_key),
                        now_ms: 1_000,
                    },
                )
                .unwrap();
                assert_eq!(
                    directory
                        .iter()
                        .any(|model| model.id == public_name.public_name),
                    shared.cell.directory_visible
                        && shared.cell.request_directory_visible == Some(true),
                    "directory parity failed for {protocol:?}/{}",
                    public_name.public_name
                );
            }
        }
    }

    #[test]
    fn models_listing_excludes_disabled_masked_and_hidden_suffix_aliases() {
        let mut disabled = catalog(true, true);
        disabled.request_patch_variants[0].enabled = false;
        assert!(
            collect_accessible_models(&disabled, &allow_all_api_key(), DownstreamProtocol::Openai,)
                .iter()
                .all(|model| model.id != "openai/gpt-4o-fast")
        );

        let mut masked = catalog(true, true);
        masked
            .request_patch_variants
            .push(CatalogRequestPatchVariant {
                id: 6,
                version_id: 60,
                source_id: 2,
                model_id: Some(3),
                suffix: Some("fast".to_string()),
                enabled: false,
                expose_in_models: false,
                rules: Vec::new(),
            });
        assert!(
            collect_accessible_models(&masked, &allow_all_api_key(), DownstreamProtocol::Openai)
                .iter()
                .all(|model| model.id != "openai/gpt-4o-fast")
        );

        let mut hidden = catalog(true, true);
        hidden.request_patch_variants[0].expose_in_models = false;
        assert!(
            collect_accessible_models(&hidden, &allow_all_api_key(), DownstreamProtocol::Openai)
                .iter()
                .all(|model| model.id != "openai/gpt-4o-fast")
        );
    }

    #[test]
    fn models_listing_applies_base_acl_once_to_base_and_suffix_aliases() {
        let mut denied = allow_all_api_key();
        denied.default_action = Action::Deny;
        let models =
            collect_accessible_models(&catalog(true, true), &denied, DownstreamProtocol::Openai);
        assert!(models.is_empty());
    }

    #[test]
    fn models_listing_filters_model_kinds_and_source_operations_without_exposing_kind() {
        let mut catalog = catalog(true, true);
        catalog.models.push(CacheModel {
            id: 4,
            version_id: 40,
            provider_id: 1,
            model_name: "embed-small".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Embedding,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            source_selection_mode: "INHERIT_ALL".to_string(),
            source_bindings: Vec::new(),
            rate_card_binding: None,
            is_enabled: true,
            is_direct_access_enabled: true,
        });
        catalog.models.push(CacheModel {
            id: 5,
            version_id: 50,
            provider_id: 1,
            model_name: "rerank-small".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Rerank,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            source_selection_mode: "INHERIT_ALL".to_string(),
            source_bindings: Vec::new(),
            rate_card_binding: None,
            is_enabled: true,
            is_direct_access_enabled: true,
        });

        let openai =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai);
        let openai_ids = openai
            .iter()
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>();
        assert!(openai_ids.contains(&"openai/gpt-4o"));
        assert!(openai_ids.contains(&"openai/gpt-4o-fast"));
        assert!(openai_ids.contains(&"openai/embed-small"));
        assert!(!openai_ids.contains(&"openai/embed-small-fast"));
        assert!(!openai_ids.contains(&"openai/rerank-small"));

        catalog.providers[0].upstream_sources[0].profile_type =
            UpstreamProfileType::OpenaiCompatible;
        catalog.providers[0].upstream_sources[0].rerank_enabled = Some(true);
        let compatible =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai);
        assert!(
            compatible
                .iter()
                .any(|model| model.id == "openai/rerank-small")
        );

        for protocol in [
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let ids = collect_accessible_models(&catalog, &allow_all_api_key(), protocol)
                .into_iter()
                .map(|model| model.id)
                .collect::<Vec<_>>();
            assert!(ids.contains(&"openai/gpt-4o".to_string()));
            assert!(!ids.contains(&"openai/embed-small".to_string()));
            assert!(!ids.contains(&"openai/rerank-small".to_string()));
        }

        let rendered = render_models_response(DownstreamProtocol::Openai, &compatible)
            .expect("OpenAI models response should render");
        assert!(!rendered.contains("model_kind"));
    }

    #[test]
    fn model_exposure_override_is_respected_without_disabling_explicit_resolution() {
        let mut catalog = catalog(true, true);
        catalog
            .request_patch_variants
            .push(CatalogRequestPatchVariant {
                id: 7,
                version_id: 70,
                source_id: 2,
                model_id: Some(3),
                suffix: Some("fast".to_string()),
                enabled: true,
                expose_in_models: false,
                rules: vec![CatalogRequestPatchRule {
                    variant_id: 7,
                    version_id: 70,
                    ordinal: 1,
                    placement: RequestPatchPlacement::Query,
                    target: "mode".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some("\"fast\"".to_string()),
                    description: None,
                    created_at: 1,
                    updated_at: 1,
                }],
            });
        let models =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai);
        assert!(models.iter().any(|model| model.id == "openai/gpt-4o"));
        assert!(models.iter().all(|model| model.id != "openai/gpt-4o-fast"));
    }

    #[test]
    fn models_listing_uses_the_protocol_selected_source_for_suffix_exposure() {
        let mut catalog = catalog(true, true);
        catalog.providers[0]
            .upstream_sources
            .push(CacheUpstreamSource {
                id: 3,
                version_id: 31,
                profile_type: UpstreamProfileType::Gemini,
                reported_cost_profile: cyder_domain::enums::ReportedCostProfile::None,
                base_url: "https://gemini.example".to_string(),
                use_proxy: false,
                chat_completions_enabled: None,
                chat_completions_path_override: None,
                embeddings_enabled: None,
                embeddings_path_override: None,
                rerank_enabled: None,
                rerank_path_override: None,
                is_enabled: true,
                is_default: false,
            });
        catalog
            .request_patch_variants
            .push(CatalogRequestPatchVariant {
                id: 9,
                version_id: 90,
                source_id: 3,
                model_id: None,
                suffix: Some("fast".to_string()),
                enabled: true,
                expose_in_models: true,
                rules: vec![CatalogRequestPatchRule {
                    variant_id: 9,
                    version_id: 90,
                    ordinal: 1,
                    placement: RequestPatchPlacement::Body,
                    target: "/generationConfig/temperature".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some("0.2".to_string()),
                    description: None,
                    created_at: 1,
                    updated_at: 1,
                }],
            });

        let openai =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai);
        let gemini =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Gemini);
        assert!(openai.iter().any(|model| model.id == "openai/gpt-4o-fast"));
        assert!(gemini.iter().any(|model| model.id == "openai/gpt-4o-fast"));
        assert_eq!(openai.len(), gemini.len());
    }

    #[test]
    fn models_listing_merges_logical_names_with_global_sort_and_protocol_shapes() {
        let mut catalog = catalog(true, true);
        catalog.logical_models = vec![
            logical_model(11, "z-public", 3, ModelKind::Chat, true),
            logical_model(12, "a-public", 3, ModelKind::Chat, true),
            logical_model(14, "disabled-public", 3, ModelKind::Chat, false),
        ];
        catalog.logical_public_names = vec![
            logical_public_name(12, "a-public", None),
            logical_public_name(12, "a-public", Some("fast")),
            logical_public_name(14, "disabled-public", None),
            logical_public_name(11, "z-public", None),
            logical_public_name(11, "z-public", Some("fast")),
        ];

        for protocol in [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
        ] {
            let models = collect_accessible_models(&catalog, &allow_all_api_key(), protocol);
            let ids = models
                .iter()
                .map(|model| model.id.as_str())
                .collect::<Vec<_>>();
            assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
            assert_eq!(ids.iter().filter(|id| **id == "a-public").count(), 1);
            assert_eq!(ids.iter().filter(|id| **id == "a-public-fast").count(), 1);
            assert!(!ids.contains(&"disabled-public"));
            assert!(ids.contains(&"openai/gpt-4o"));
            assert!(ids.contains(&"openai/gpt-4o-fast"));
            assert_eq!(
                models
                    .iter()
                    .find(|model| model.id == "a-public")
                    .map(|model| model.owned_by.as_str()),
                Some("cyder")
            );
            assert_eq!(
                models
                    .iter()
                    .find(|model| model.id == "a-public-fast")
                    .map(|model| model.owned_by.as_str()),
                Some("cyder")
            );
            let rendered = render_models_response(protocol, &models).unwrap();
            let rendered: serde_json::Value = serde_json::from_str(&rendered).unwrap();
            let logical = rendered["data"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["id"] == "a-public")
                .unwrap();
            assert_eq!(
                logical,
                &serde_json::json!({
                    "id": "a-public",
                    "object": "model",
                    "owned_by": "cyder"
                })
            );
        }

        let models =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Gemini);
        let rendered = render_models_response(DownstreamProtocol::Gemini, &models).unwrap();
        let rendered: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        assert!(
            rendered["models"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!({"name": "models/a-public"}))
        );
        assert!(
            rendered["models"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!({"name": "models/a-public-fast"}))
        );
    }

    #[test]
    fn logical_directory_acl_is_independent_from_physical_acl() {
        let mut catalog = catalog(true, true);
        catalog.logical_models = vec![logical_model(11, "public-chat", 3, ModelKind::Chat, true)];
        catalog.logical_public_names = vec![
            logical_public_name(11, "public-chat", None),
            logical_public_name(11, "public-chat", Some("fast")),
        ];
        let mut api_key = allow_all_api_key();
        api_key.default_action = Action::Deny;
        api_key.acl_rules = vec![CacheApiKeyAclRule {
            id: 20,
            effect: Action::Allow,
            priority: 1,
            scope: RuleScope::Model,
            provider_id: Some(1),
            model_id: Some(3),
            logical_model_id: None,
            is_enabled: true,
            description: None,
        }];
        let physical_only =
            collect_accessible_models(&catalog, &api_key, DownstreamProtocol::Openai);
        assert!(
            physical_only
                .iter()
                .any(|model| model.id == "openai/gpt-4o")
        );
        assert!(physical_only.iter().all(|model| model.id != "public-chat"));
        assert!(
            physical_only
                .iter()
                .all(|model| model.id != "public-chat-fast")
        );

        api_key.acl_rules = vec![
            CacheApiKeyAclRule {
                id: 21,
                effect: Action::Deny,
                priority: 1,
                scope: RuleScope::Model,
                provider_id: Some(1),
                model_id: Some(3),
                logical_model_id: None,
                is_enabled: true,
                description: None,
            },
            CacheApiKeyAclRule {
                id: 22,
                effect: Action::Allow,
                priority: 2,
                scope: RuleScope::LogicalModel,
                provider_id: None,
                model_id: None,
                logical_model_id: Some(11),
                is_enabled: true,
                description: None,
            },
        ];
        let logical_only =
            collect_accessible_models(&catalog, &api_key, DownstreamProtocol::Openai);
        assert!(logical_only.iter().all(|model| model.id != "openai/gpt-4o"));
        assert!(
            logical_only
                .iter()
                .all(|model| model.id != "openai/gpt-4o-fast")
        );
        assert!(logical_only.iter().any(|model| model.id == "public-chat"));
        assert!(
            logical_only
                .iter()
                .any(|model| model.id == "public-chat-fast"),
            "one Logical ACL decision covers the executable derived family"
        );

        api_key.default_action = Action::Allow;
        api_key.acl_rules = vec![CacheApiKeyAclRule {
            id: 23,
            effect: Action::Deny,
            priority: 1,
            scope: RuleScope::LogicalModel,
            provider_id: None,
            model_id: None,
            logical_model_id: Some(11),
            is_enabled: true,
            description: None,
        }];
        let explicit_logical_deny =
            collect_accessible_models(&catalog, &api_key, DownstreamProtocol::Openai);
        assert!(
            explicit_logical_deny
                .iter()
                .any(|model| model.id == "openai/gpt-4o")
        );
        assert!(
            explicit_logical_deny
                .iter()
                .all(|model| model.id != "public-chat")
        );
        assert!(
            explicit_logical_deny
                .iter()
                .all(|model| model.id != "public-chat-fast")
        );
    }

    #[test]
    fn logical_directory_uses_physical_kind_source_and_target_invariants_without_suffixes() {
        let mut catalog = catalog(true, true);
        catalog.models.push(CacheModel {
            id: 4,
            version_id: 40,
            provider_id: 1,
            model_name: "embed-small".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Embedding,
            billing_mode: cyder_domain::enums::BillingMode::Metered,
            source_selection_mode: "INHERIT_ALL".to_string(),
            source_bindings: Vec::new(),
            rate_card_binding: None,
            is_enabled: true,
            is_direct_access_enabled: true,
        });
        catalog.logical_models = vec![
            logical_model(11, "public-chat", 3, ModelKind::Chat, true),
            logical_model(12, "public-embed", 4, ModelKind::Embedding, true),
            logical_model(13, "missing-target", 999, ModelKind::Chat, true),
            logical_model(14, "kind-corrupt", 3, ModelKind::Embedding, true),
        ];
        catalog.logical_public_names = vec![
            logical_public_name(14, "kind-corrupt", None),
            logical_public_name(13, "missing-target", None),
            logical_public_name(11, "public-chat", None),
            logical_public_name(11, "public-chat", Some("fast")),
            logical_public_name(12, "public-embed", None),
            logical_public_name(12, "public-embed", Some("fast")),
        ];

        let openai =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai);
        assert!(openai.iter().any(|model| model.id == "public-chat"));
        assert!(openai.iter().any(|model| model.id == "public-embed"));
        assert!(openai.iter().any(|model| model.id == "public-chat-fast"));
        assert!(openai.iter().all(|model| model.id != "missing-target"));
        assert!(openai.iter().all(|model| model.id != "kind-corrupt"));

        for protocol in [
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ] {
            let ids = collect_accessible_models(&catalog, &allow_all_api_key(), protocol)
                .into_iter()
                .map(|model| model.id)
                .collect::<Vec<_>>();
            assert!(ids.contains(&"public-chat".to_string()));
            assert!(ids.contains(&"public-chat-fast".to_string()));
            assert!(!ids.contains(&"public-embed".to_string()));
        }

        catalog.providers[0].upstream_sources[0].chat_completions_enabled = Some(false);
        let unavailable =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai);
        assert!(unavailable.iter().all(|model| model.id != "public-chat"));
        assert!(unavailable.iter().any(|model| model.id == "public-embed"));

        catalog.providers[0].upstream_sources[0].chat_completions_enabled = Some(true);
        catalog.models[0].is_enabled = false;
        let disabled_target =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai);
        assert!(
            disabled_target
                .iter()
                .all(|model| model.id != "public-chat")
        );
        assert!(
            disabled_target
                .iter()
                .any(|model| model.id == "public-embed")
        );

        catalog.models[0].is_enabled = true;
        catalog.providers[0].is_enabled = false;
        assert!(
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai)
                .is_empty()
        );
    }

    #[test]
    fn r53_logical_suffix_directory_uses_selected_source_exposure_and_deduplicates_registry_entry()
    {
        let mut catalog = catalog(true, true);
        catalog.providers[0]
            .upstream_sources
            .push(CacheUpstreamSource {
                id: 20,
                version_id: 200,
                profile_type: UpstreamProfileType::Gemini,
                reported_cost_profile: cyder_domain::enums::ReportedCostProfile::None,
                base_url: "https://gemini.example".to_string(),
                use_proxy: false,
                chat_completions_enabled: None,
                chat_completions_path_override: None,
                embeddings_enabled: None,
                embeddings_path_override: None,
                rerank_enabled: None,
                rerank_path_override: None,
                is_enabled: true,
                is_default: false,
            });
        catalog.logical_models = vec![logical_model(11, "public-chat", 3, ModelKind::Chat, true)];
        let mut derived = logical_public_name(11, "public-chat", Some("fast"));
        derived.provenance = vec![
            LogicalPublicNameProvenance {
                source_id: 2,
                variant_id: 4,
                kind: LogicalPublicNameProvenanceKind::SourceSuffix,
            },
            LogicalPublicNameProvenance {
                source_id: 20,
                variant_id: 21,
                kind: LogicalPublicNameProvenanceKind::SourceSuffix,
            },
        ];
        catalog.logical_public_names = vec![logical_public_name(11, "public-chat", None), derived];

        let openai =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Openai);
        assert_eq!(
            openai
                .iter()
                .filter(|model| model.id == "public-chat-fast")
                .count(),
            1,
            "multiple Registry provenance rows never duplicate a public name"
        );
        let gemini =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Gemini);
        assert!(gemini.iter().any(|model| model.id == "public-chat"));
        assert!(gemini.iter().all(|model| model.id != "public-chat-fast"));

        catalog
            .request_patch_variants
            .push(CatalogRequestPatchVariant {
                id: 21,
                version_id: 210,
                source_id: 20,
                model_id: None,
                suffix: Some("fast".to_string()),
                enabled: true,
                expose_in_models: true,
                rules: vec![CatalogRequestPatchRule {
                    variant_id: 21,
                    version_id: 210,
                    ordinal: 1,
                    placement: RequestPatchPlacement::Body,
                    target: "/generationConfig/temperature".to_string(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some("0.2".to_string()),
                    description: None,
                    created_at: 1,
                    updated_at: 1,
                }],
            });
        let gemini =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Gemini);
        assert_eq!(
            gemini
                .iter()
                .filter(|model| model.id == "public-chat-fast")
                .count(),
            1
        );

        catalog
            .request_patch_variants
            .last_mut()
            .unwrap()
            .expose_in_models = false;
        let hidden =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Gemini);
        assert!(hidden.iter().all(|model| model.id != "public-chat-fast"));

        catalog
            .request_patch_variants
            .last_mut()
            .unwrap()
            .expose_in_models = true;
        catalog
            .request_patch_variants
            .push(CatalogRequestPatchVariant {
                id: 23,
                version_id: 230,
                source_id: 20,
                model_id: Some(3),
                suffix: Some("fast".to_string()),
                enabled: false,
                expose_in_models: false,
                rules: Vec::new(),
            });
        let tombstoned =
            collect_accessible_models(&catalog, &allow_all_api_key(), DownstreamProtocol::Gemini);
        assert!(
            tombstoned
                .iter()
                .all(|model| model.id != "public-chat-fast")
        );
    }
}
