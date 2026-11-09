use super::*;
use cyder_domain::channel::{CompatibleApiRootConfig, KnownApiRootConfig};

mod balance;
mod detail;
mod xai_newapi_sources;
mod zen_sources;

#[tokio::test]
async fn delete_provider_handler_removes_provider_from_manager_list() {
    use crate::service::admin::provider::ProviderUpsertInput;
    use crate::service::app_state::create_test_app_state;
    use cyder_database::TestDatabase;
    use cyder_domain::enums::ProviderApiKeyMode;

    let database = TestDatabase::new_sqlite_default("provider-delete-handler.sqlite").await;
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish(
            database.database_url(),
            std::time::Duration::from_secs(5),
        )
        .unwrap(),
    );
    let state = create_test_app_state(database).await;
    let provider = state
        .admin()
        .provider
        .create_provider(ProviderUpsertInput {
            name: "Delete test".into(),
            key: "provider-delete-handler".into(),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    ChannelType::Openai,
                ),
                base_url_override: None,
                use_proxy: false,
            }),
        })
        .await
        .unwrap();

    let actor = VerifiedOperationActor::from_test_context(
        &cyder_database::user_auth::AuthRequestContext {
            user_id: 7,
            username: cyder_domain::user::Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: cyder_domain::user::UserRole::Manager,
            session_id: 1,

            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        cyder_domain::user::UserOperation::ProviderManagement,
    )
    .unwrap();
    delete_provider(
        State(state.clone()),
        AuditExtension(actor),
        Path(provider.id),
    )
    .await
    .unwrap();
    assert!(
        state
            .admin()
            .provider
            .list_provider_summaries()
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn channel_definition_endpoint_is_code_owned_and_has_one_generation_default() {
    let response = list_channel_definitions().await.unwrap();
    let value = serde_json::to_value(response.data).unwrap();
    let definitions = value.as_array().unwrap();
    assert_eq!(definitions.len(), ChannelType::ALL.len());
    for definition in definitions {
        assert_eq!(
            definition["model_discovery"]["supported"],
            definition["channel_type"] != "VERTEX_AI"
        );
        assert_eq!(
            definition["model_discovery"]["public_catalog"],
            matches!(
                definition["channel_type"].as_str(),
                Some("CLINEPASS" | "COMMAND_CODE")
            )
        );
        let fields = definition
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            fields,
            std::collections::BTreeSet::from([
                "channel_type",
                "credential_form",
                "config_shape",
                "options_shape",
                "default_base_url",
                "allows_base_url_override",
                "model_discovery",
                "apis",
                "generation_api_priority",
            ])
        );
        let defaults = definition["apis"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|api| api["is_default_generation"] == true)
            .count();
        assert_eq!(defaults, 1);
    }
    // Manager renders the typed option control from this code-owned marker,
    // so only OpenRouter may advertise the parameter-support option set.
    let option_shapes = definitions
        .iter()
        .map(|definition| {
            (
                definition["channel_type"].as_str().unwrap().to_owned(),
                definition["options_shape"].as_str().unwrap().to_owned(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        option_shapes
            .iter()
            .filter(|(_, shape)| shape == "OPENROUTER_PARAMETER_SUPPORT")
            .map(|(channel, _)| channel.as_str())
            .collect::<Vec<_>>(),
        ["OPENROUTER"]
    );
    assert_eq!(
        option_shapes
            .iter()
            .filter(|(_, shape)| shape != "OPENROUTER_PARAMETER_SUPPORT")
            .count(),
        ChannelType::ALL.len() - 1
    );
    assert_eq!(
        option_shapes
            .iter()
            .filter(|(_, shape)| shape == "OPENCODE_GO_FIXED_SESSION")
            .map(|(channel, _)| channel.as_str())
            .collect::<Vec<_>>(),
        ["OPENCODE_GO"]
    );
    assert_eq!(
        definitions.len(),
        18,
        "Go and Command append two channel definitions"
    );
}

#[test]
fn provider_payload_rejects_retired_source_and_path_fields() {
    let error = serde_json::from_value::<InsertProviderPayload>(serde_json::json!({
        "name": "Provider",
        "provider_key": "provider",
        "channel_type": "OPENAI",
        "channel_config": {
            "channel_type": "OPENAI",
            "config": {"base_url_override": null, "use_proxy": false, "generation_api_policy":{"default_api":"responses","disabled_apis":[]}}
        },
        "initial_source": {"base_url": "https://legacy.example/v1"},
        "chat_completions_path_override": "/chat/completions"
    }))
    .unwrap_err();
    assert!(error.to_string().contains("unknown field"));
}

#[test]
fn provider_payload_requires_matching_typed_config_shape() {
    let parsed = serde_json::from_value::<InsertProviderPayload>(serde_json::json!({
        "name": "Provider",
        "provider_key": "provider",
        "channel_type": "OPENAI_COMPATIBLE",
        "channel_config": {
            "channel_type": "OPENAI_COMPATIBLE",
            "config": {"base_url": "https://compatible.example/v1", "use_proxy": true, "generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}
        }
    }))
    .unwrap();
    assert_eq!(parsed.channel_type, ChannelType::OpenaiCompatible);
    assert_eq!(
        parsed.channel_config,
        ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                cyder_domain::channel::ChannelType::OpenaiCompatible
            ),
            base_url: "https://compatible.example/v1".to_string(),
            use_proxy: true,
        })
    );

    let missing = serde_json::from_value::<InsertProviderPayload>(serde_json::json!({
        "name": "Provider",
        "provider_key": "provider",
        "channel_type": "OPENAI",
        "channel_config": {
            "channel_type": "OPENAI",
            "config": {"use_proxy": false, "generation_api_policy":{"default_api":"responses","disabled_apis":[]}}
        }
    }))
    .unwrap();
    assert_eq!(
        missing.channel_config,
        ChannelConfig::Openai(KnownApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                cyder_domain::channel::ChannelType::Openai
            ),
            base_url_override: None,
            use_proxy: false,
        })
    );
}

#[test]
fn bootstrap_payload_rejects_legacy_source_contract() {
    let error = serde_json::from_value::<BootstrapProviderPayload>(serde_json::json!({
        "provider_key": "provider",
        "name": "Provider",
        "channel_type": "OPENAI",
        "channel_config": {
            "channel_type": "OPENAI",
            "config": {"base_url_override": null, "use_proxy": false, "generation_api_policy":{"default_api":"responses","disabled_apis":[]}}
        },
        "credential": "secret",
        "model_name": "model",
        "model_kind": "CHAT",
        "billing_mode": "FREE",
        "initial_source": {"profile_type": "OPENAI"}
    }))
    .unwrap_err();
    assert!(error.to_string().contains("unknown field"));
}

#[test]
fn manager_provider_openapi_matches_channel_routes_and_strict_fields() {
    let source = include_str!("../../../../../docs/openapi/manager-provider.openapi.yaml");
    let document: serde_yaml::Value =
        serde_yaml::from_str(source).expect("manager Provider OpenAPI should parse");
    assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
    assert_eq!(
        document["info"]["version"].as_str(),
        Some("1.0.0-r10.5-r10.9")
    );

    for path in [
        "/api/admin/provider/channel-definitions",
        "/api/admin/provider",
        "/api/admin/provider/bootstrap",
        "/api/admin/provider/{id}/channel-switch/preview",
        "/api/admin/provider/{id}/check",
        "/api/admin/provider/{id}/credentials/{key_id}/reveal",
        "/api/admin/model",
        "/api/admin/model/{id}",
        "/api/admin/model/{id}/billing-profile/{scene}",
        "/api/admin/provider/{provider_id}/request-patches",
        "/api/admin/provider/{provider_id}/models/{model_id}/request-patches",
    ] {
        assert!(
            document["paths"][path].is_mapping(),
            "missing current Manager path {path}"
        );
    }
    for retired_path in [
        "/api/admin/model/summary/list",
        "/api/admin/model/{id}/detail",
        "/api/admin/model/{id}/channel",
    ] {
        assert!(document["paths"][retired_path].is_null());
    }
    assert_eq!(
        document["paths"]["/api/admin/model/{id}"]["get"]["operationId"].as_str(),
        Some("getModelDetail")
    );
    assert_eq!(
        document["paths"]["/api/admin/provider/{id}"]["delete"]["operationId"].as_str(),
        Some("deleteProvider")
    );

    let channel_types = document["components"]["schemas"]["ChannelType"]["enum"]
        .as_sequence()
        .expect("ChannelType enum should be a sequence");
    assert_eq!(channel_types.len(), ChannelType::ALL.len());
    // The channel-definitions response is the typed source the console renders
    // from, so its option shape and published operations are documented here
    // rather than inferred by a client.
    let options_shape = document["components"]["schemas"]["ChannelOptionsShape"]["enum"]
        .as_sequence()
        .expect("ChannelOptionsShape enum should be a sequence");
    assert_eq!(
        options_shape
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect::<Vec<_>>(),
        vec![
            "NONE",
            "OPENROUTER_PARAMETER_SUPPORT",
            "OPENCODE_GO_FIXED_SESSION"
        ]
    );
    assert_eq!(
        document["components"]["schemas"]["ChannelDefinition"]["properties"]["options_shape"]["$ref"]
            .as_str(),
        Some("#/components/schemas/ChannelOptionsShape")
    );
    assert!(
        document["components"]["schemas"]["ChannelDefinition"]["properties"]["apis"]["items"]["$ref"]
            .as_str()
            .is_some_and(|reference| reference.ends_with("/ChannelApiDefinition"))
    );
    assert!(
        source.contains("never grants independent image or Utility capability"),
        "the published operation set must state that a reused contract grants nothing"
    );
    assert!(
        source.contains(
            "data: { type: array, items: { $ref: \"#/components/schemas/ChannelDefinition\" } }"
        ),
        "channel-definitions must publish the typed ChannelDefinition schema"
    );
    assert_eq!(
        document["components"]["schemas"]["ProviderCreate"]["properties"]
            ["credential_selection_mode"]["enum"][0]
            .as_str(),
        Some("QUEUE")
    );
    assert!(
        document["components"]["schemas"]["ProviderUpdate"]["properties"]["provider_key"].is_null(),
        "Provider update must not document immutable provider_key"
    );

    let lower = source.to_ascii_lowercase();
    for retired in [
        "upstream_source",
        "profile_type",
        "path_override:",
        "reported_cost:",
        "model_kind",
        "quick-publish",
        "deletion/preview",
    ] {
        assert!(!lower.contains(retired), "retired OpenAPI field {retired}");
    }
}

#[test]
fn provider_openapi_requires_instance_policy_and_documents_switch_outcome() {
    let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-provider.openapi.yaml"
    ))
    .unwrap();
    let schemas = &document["components"]["schemas"];
    for name in [
        "KnownApiRootConfig",
        "CompatibleApiRootConfig",
        "DeploymentRootConfig",
        "VertexDeploymentConfig",
    ] {
        assert!(
            schemas[name]["required"]
                .as_sequence()
                .unwrap()
                .iter()
                .any(|field| field.as_str() == Some("generation_api_policy"))
        );
        assert_eq!(
            schemas[name]["properties"]["generation_api_policy"]["$ref"].as_str(),
            Some("#/components/schemas/GenerationApiPolicy")
        );
    }
    assert_eq!(
        schemas["GenerationApiPolicy"]["properties"]["disabled_apis"]["uniqueItems"].as_bool(),
        Some(true)
    );
    assert!(
        schemas["ChannelSwitchGenerationPolicyImpact"]["required"]
            .as_sequence()
            .unwrap()
            .iter()
            .any(|field| field.as_str() == Some("issues"))
    );
    for field in ["current_api_enabled", "api_enabled"] {
        assert!(
            schemas["ChannelSwitchPatchImpact"]["required"]
                .as_sequence()
                .unwrap()
                .iter()
                .any(|item| item.as_str() == Some(field))
        );
        assert_eq!(
            schemas["ChannelSwitchPatchImpact"]["properties"][field]["type"].as_str(),
            Some("boolean")
        );
    }
}

#[test]
fn provider_update_rejects_retired_root_balance_config() {
    let mut value = serde_json::json!({"expected_revision":0,"name":"Renamed","is_enabled":true,"credential_selection_mode":"QUEUE","channel_type":"OPENAI",
        "channel_config":{"channel_type":"OPENAI","config":{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"responses","disabled_apis":[]}}}});
    serde_json::from_value::<UpdateProviderPayload>(value.clone()).unwrap();
    value["balance_query_config"] = serde_json::Value::Null;
    assert!(
        serde_json::from_value::<UpdateProviderPayload>(value)
            .unwrap_err()
            .to_string()
            .contains("unknown field")
    );
    let doc: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-provider.openapi.yaml"
    ))
    .unwrap();
    assert!(
        doc["components"]["schemas"]["ProviderUpdate"]["properties"]["balance_query_config"]
            .is_null()
    );
}

#[test]
fn provider_credential_write_contract_requires_revision_and_rejects_secret_updates() {
    use super::{DeleteProviderCredentialPayload, UpdateProviderCredentialPayload};
    let update: UpdateProviderCredentialPayload = serde_json::from_value(
        serde_json::json!({"expected_revision": 7, "description": "label", "is_enabled": false}),
    )
    .unwrap();
    assert_eq!(update.expected_revision, 7);
    assert!(
        serde_json::from_value::<UpdateProviderCredentialPayload>(
            serde_json::json!({"description": null, "is_enabled": true})
        )
        .is_err()
    );
    for field in [
        "api_key",
        "key_mask",
        "key_prefix",
        "key_last4",
        "secret_hmac",
        "secret_ciphertext",
    ] {
        let mut payload =
            serde_json::json!({"expected_revision": 7, "description": null, "is_enabled": true});
        payload[field] = serde_json::json!("forbidden");
        assert!(serde_json::from_value::<UpdateProviderCredentialPayload>(payload).is_err());
    }
    let delete: DeleteProviderCredentialPayload =
        serde_json::from_value(serde_json::json!({"expected_revision": 8})).unwrap();
    assert_eq!(delete.expected_revision, 8);
    assert!(
        serde_json::from_value::<DeleteProviderCredentialPayload>(serde_json::json!({})).is_err()
    );
    assert!(
        serde_json::from_value::<DeleteProviderCredentialPayload>(
            serde_json::json!({"expected_revision": 8, "key_mask": "forbidden"})
        )
        .is_err()
    );
    let schema: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-provider.openapi.yaml"
    ))
    .unwrap();
    assert!(schema["paths"]["/api/admin/provider/{id}/credentials/{key_id}"]["delete"]["requestBody"]["required"].as_bool().unwrap());
    assert_eq!(schema["components"]["schemas"]["ProviderCredentialDelete"]["properties"]["expected_revision"]["minimum"].as_i64(), Some(1));
    assert!(
        schema["components"]["schemas"]["ProviderCredentialSummary"]["properties"]
            .get("key_prefix")
            .is_none()
    );
}

#[test]
fn provider_openapi_internal_references_resolve() {
    let root: serde_yaml::Value = serde_yaml::from_str(include_str!(
        "../../../../../docs/openapi/manager-provider.openapi.yaml"
    ))
    .unwrap();
    fn visit(node: &serde_yaml::Value, root: &serde_yaml::Value) {
        match node {
            serde_yaml::Value::Mapping(mapping) => {
                if let Some(reference) = node.get("$ref").and_then(serde_yaml::Value::as_str) {
                    if let Some(path) = reference.strip_prefix("#/") {
                        let mut current = root;
                        for part in path.split('/') {
                            let key = part.replace("~1", "/").replace("~0", "~");
                            current = current
                                .get(key.as_str())
                                .unwrap_or_else(|| panic!("unresolved reference {reference}"));
                        }
                    }
                }
                for child in mapping.values() {
                    visit(child, root);
                }
            }
            serde_yaml::Value::Sequence(values) => {
                for child in values {
                    visit(child, root);
                }
            }
            _ => {}
        }
    }
    visit(&root, &root);
}
