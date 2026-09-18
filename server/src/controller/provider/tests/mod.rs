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
            "config": {"base_url_override": null, "use_proxy": false}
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
            "config": {"base_url": "https://compatible.example/v1", "use_proxy": true}
        }
    }))
    .unwrap();
    assert_eq!(parsed.channel_type, ChannelType::OpenaiCompatible);
    assert_eq!(
        parsed.channel_config,
        ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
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
            "config": {"use_proxy": false}
        }
    }))
    .unwrap();
    assert_eq!(
        missing.channel_config,
        ChannelConfig::Openai(KnownApiRootConfig {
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
            "config": {"base_url_override": null, "use_proxy": false}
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
    assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-r10.1"));

    for path in [
        "/ai/manager/api/provider/channel-definitions",
        "/ai/manager/api/provider/",
        "/ai/manager/api/provider/bootstrap",
        "/ai/manager/api/provider/{id}/channel-switch/preview",
        "/ai/manager/api/provider/{id}/check",
        "/ai/manager/api/provider/{id}/credentials/{key_id}/reveal",
        "/ai/manager/api/model/",
        "/ai/manager/api/model/{id}/channel",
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
    ] {
        assert!(!lower.contains(retired), "retired OpenAPI field {retired}");
    }
}
