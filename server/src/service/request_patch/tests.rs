use super::*;
use cyder_domain::{
    channel::ApiRequestContractId,
    enums::{RequestPatchOperation, RequestPatchPlacement},
};

#[test]
fn preview_cache_conversion_rejects_responses_stateless_targets() {
    for target in [
        "/store",
        "/previous_response_id/value",
        "/conversation/id",
        "/background",
    ] {
        let input = RequestPatchVariantInput {
            provider_id: 10,
            request_contract: ApiRequestContractId::Responses,
            model_id: None,
            suffix: Some("stateless".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![cyder_domain::request_patch::RequestPatchRuleInput {
                placement: RequestPatchPlacement::Body,
                target: target.to_string(),
                operation: RequestPatchOperation::Remove,
                value_json: None,
                description: None,
            }],
        };
        assert!(
            cache_variant_from_preview_input(&input, None).is_err(),
            "{target}"
        );
    }
}

#[test]
fn preview_cache_conversion_rejects_unsupported_observability_headers() {
    for target in cyder_domain::request_patch::UNSUPPORTED_OBSERVABILITY_HEADERS {
        for operation in [RequestPatchOperation::Set, RequestPatchOperation::Remove] {
            let input = RequestPatchVariantInput {
                provider_id: 10,
                request_contract: ApiRequestContractId::Responses,
                model_id: None,
                suffix: Some("observability-boundary".to_string()),
                enabled: true,
                expose_in_models: true,
                rules: vec![cyder_domain::request_patch::RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Header,
                    target: target.to_ascii_uppercase(),
                    operation,
                    value_json: (operation == RequestPatchOperation::Set)
                        .then(|| Some(serde_json::json!("blocked"))),
                    description: None,
                }],
            };
            assert!(
                cache_variant_from_preview_input(&input, None).is_err(),
                "{operation:?} {target}"
            );
        }
    }
}

#[tokio::test]
async fn persisted_current_patch_versions_keep_four_layers_real_identities_and_tombstone() {
    use cyder_database::{
        TestDatabase,
        provider::{NewProvider, ProviderRepository},
        request_patch::{
            RequestPatchVariantRepository, RequestPatchVersionedRepository as Reads,
            RequestPatchVersionedWriter as Writes,
        },
    };
    use cyder_domain::{
        channel::{
            CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, KnownApiRootConfig,
        },
        enums::ProviderApiKeyMode,
        model::*,
        request_patch::*,
    };
    const NOW: i64 = 1_700_000_000_000;
    fn model(id: i64, provider_id: i64, caps: &[ModelCapability]) -> VersionedCapabilityModel {
        VersionedCapabilityModel {
            root: CapabilityModelRoot {
                id,
                provider_id,
                current_version_id: id + 1000,
                current_public_name: format!("Model {id}"),
                revision: 0,
                deleted_at: None,
                created_at: NOW,
                updated_at: NOW,
            },
            current: CapabilityModelVersion {
                id: id + 1000,
                model_id: id,
                provider_id,
                public_name: format!("Model {id}"),
                upstream_model_name: format!("upstream-{id}"),
                is_enabled: true,
                direct_access_enabled: true,
                capabilities: ModelCapabilitySet::try_from_vec(caps.to_vec()).unwrap(),
                default_image_tool_model_id: None,
                created_at: NOW,
            },
        }
    }
    async fn provider(db: &TestDatabase, id: i64) {
        ProviderRepository::create(
            &db.runtime(),
            &NewProvider {
                id,
                provider_key: format!("patch-provider-{id}"),
                name: format!("Provider {id}"),
                is_enabled: true,
                created_at: NOW,
                updated_at: NOW,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openai,
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
            },
        )
        .await
        .unwrap();
    }
    fn rule(target: &str, value: serde_json::Value) -> RequestPatchRuleInput {
        RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: target.into(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(value)),
            description: None,
        }
    }
    fn aggregate(
        id: i64,
        provider_id: i64,
        suffix: Option<&str>,
        rules: Vec<RequestPatchRuleInput>,
    ) -> VersionedRequestPatchVariant {
        let payload = RequestPatchRulesPayload::from_inputs(&rules).unwrap();
        VersionedRequestPatchVariant {
            root: RequestPatchVariantRoot {
                id,
                provider_id,
                request_contract: ApiRequestContractId::ChatCompletions,
                model_id: None,
                current_version_id: id + 1000,
                current_suffix: suffix.map(str::to_owned),
                revision: 0,
                deleted_at: None,
                created_at: NOW,
                updated_at: NOW,
            },
            current: RequestPatchVariantVersion {
                id: id + 1000,
                variant_id: id,
                suffix: suffix.map(str::to_owned),
                is_enabled: true,
                expose_in_models: suffix.is_some(),
                rules_schema_version: REQUEST_PATCH_RULES_SCHEMA_VERSION,
                rules_payload: payload.canonical().into(),
                payload_hash: payload.digest(),
                created_at: NOW,
            },
        }
    }
    let db =
        TestDatabase::new_sqlite_phase1_for_test("patch-service-current-layers.sqlite", NOW).await;
    provider(&db, 1).await;
    let runtime = db.runtime();
    cyder_database::catalog_v2::CatalogV2Repository::insert_model(
        &runtime,
        model(20, 1, &[ModelCapability::Conversation]),
    )
    .await
    .unwrap();
    for (id, model_id, suffix, label) in [
        (10, None, None, "provider_base"),
        (11, Some(20), None, "model_base"),
        (12, None, Some("fast"), "provider_suffix"),
        (13, Some(20), Some("fast"), "model_suffix"),
    ] {
        let mut value = aggregate(
            id,
            1,
            suffix,
            vec![
                rule("/metadata/winner", serde_json::json!(label)),
                rule(&format!("/metadata/{label}"), serde_json::json!(true)),
            ],
        );
        value.root.model_id = model_id;
        Writes::create(&runtime, value).await.unwrap();
    }
    let catalog = RequestPatchVariantRepository::list_by_provider(&runtime, 1)
        .await
        .unwrap()
        .into_iter()
        .map(crate::service::cache::types::catalog_request_patch_variant)
        .collect::<Vec<_>>();
    let plan = resolve_request_patch_plan(
        &catalog,
        1,
        ChannelType::Openai,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(plan.executable);
    assert!(plan.exposed_in_models);
    assert_eq!(plan.effective_rules.len(), 5);
    assert_eq!(
        plan.layers
            .iter()
            .map(|layer| layer.origin.clone())
            .collect::<Vec<_>>(),
        vec![
            RequestPatchVariantOrigin::ProviderBase,
            RequestPatchVariantOrigin::ModelBase,
            RequestPatchVariantOrigin::ProviderSuffix,
            RequestPatchVariantOrigin::ModelSuffix
        ]
    );
    let winner = plan
        .effective_rules
        .iter()
        .find(|rule| rule.target == "/metadata/winner")
        .unwrap();
    assert_eq!(winner.source_version_id, 1013);
    assert_eq!(winner.source_rule_ordinal, 1);
    assert_eq!(winner.value_json.as_deref(), Some("\"model_suffix\""));
    assert_eq!(
        plan.explain
            .iter()
            .filter(|entry| entry.status == RequestPatchExplainStatus::Overridden)
            .count(),
        3
    );
    let current = Reads::get(&runtime, 13).await.unwrap();
    let disabled = RequestPatchVariantInput {
        provider_id: 1,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id: Some(20),
        suffix: Some("fast".into()),
        enabled: false,
        expose_in_models: false,
        rules: vec![],
    };
    let mutation = current
        .plan_update(
            0,
            3000,
            NOW + 1,
            disabled.clone(),
            RequestPatchScopeState {
                provider_id: 1,
                model_provider_id: Some(1),
            },
        )
        .unwrap();
    Writes::commit_version(&runtime, current.root, mutation, NOW + 1)
        .await
        .unwrap();
    let catalog = RequestPatchVariantRepository::list_by_provider(&runtime, 1)
        .await
        .unwrap()
        .into_iter()
        .map(crate::service::cache::types::catalog_request_patch_variant)
        .collect::<Vec<_>>();
    let masked = resolve_request_patch_plan(
        &catalog,
        1,
        ChannelType::Openai,
        ApiRequestContractId::ChatCompletions,
        Some(20),
        Some("fast"),
    );
    assert!(!masked.executable);
    assert!(!masked.exposed_in_models);
    assert!(masked.layers.iter().any(|layer| layer.origin
        == RequestPatchVariantOrigin::ProviderSuffix
        && layer.status == RequestPatchExplainStatus::Masked));
    assert!(
        masked
            .layers
            .iter()
            .any(|layer| layer.version_id == Some(3000))
    );
    let foreign = resolve_request_patch_plan(
        &catalog,
        1,
        ChannelType::Openai,
        ApiRequestContractId::Responses,
        Some(20),
        Some("fast"),
    );
    assert!(!foreign.executable);
    assert!(foreign.effective_rules.is_empty());
    runtime.close_and_drain().await;
}
