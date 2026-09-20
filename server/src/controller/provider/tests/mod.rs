use super::*;
use cyder_domain::channel::{CompatibleApiRootConfig, KnownApiRootConfig};

#[tokio::test]
async fn channel_definition_endpoint_is_code_owned_and_has_one_generation_default() {
    let response = list_channel_definitions().await.unwrap();
    let value = serde_json::to_value(response.data).unwrap();
    let definitions = value.as_array().unwrap();
    assert_eq!(definitions.len(), ChannelType::ALL.len());
    for definition in definitions {
        assert_eq!(
            definition["config_structure_version"],
            CHANNEL_CONFIG_STRUCTURE_VERSION
        );
        let defaults = definition["apis"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|api| api["is_default_generation"] == true)
            .count();
        assert_eq!(defaults, 1);
    }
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
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-r10.8"));

    for path in [
        "/ai/manager/api/provider/channel-definitions",
        "/ai/manager/api/provider/",
        "/ai/manager/api/provider/bootstrap",
        "/ai/manager/api/provider/{id}/channel-switch/preview",
        "/ai/manager/api/provider/{id}/check",
        "/ai/manager/api/provider/{id}/credentials/{key_id}/reveal",
        "/ai/manager/api/model/",
        "/ai/manager/api/model/{id}/channel",
        "/ai/manager/api/model/{id}/billing-profile/{scene}",
        "/ai/manager/api/provider/{provider_id}/request-patches",
        "/ai/manager/api/provider/{provider_id}/models/{model_id}/request-patches",
    ] {
        assert!(
            document["paths"][path].is_mapping(),
            "missing current Manager path {path}"
        );
    }

    let channel_types = document["components"]["schemas"]["ChannelType"]["enum"]
        .as_sequence()
        .expect("ChannelType enum should be a sequence");
    assert_eq!(channel_types.len(), ChannelType::ALL.len());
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
