use super::*;
use serde_json::{Value, json};

#[test]
fn channel_go_command_preserves_literal_v6_and_old_config_bytes() {
    // Captured from 3bf12089 before enum or live-rule changes, never from live expectations.
    let baseline: Value =
        serde_json::from_str(include_str!("fixtures/rules_v6_config_v2.json")).unwrap();
    assert_eq!(baseline["baseline"], "3bf12089");
    let channels = baseline["channels"].as_array().unwrap();
    assert_eq!(channels.len(), 16);
    for saved in channels {
        let channel: ChannelType =
            serde_json::from_value(saved["definition"]["channel_type"].clone()).unwrap();
        let frozen = channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V6).unwrap();
        assert_eq!(
            serde_json::to_value(frozen.credential_form()).unwrap(),
            saved["definition"]["credential_form"]
        );
        assert_eq!(
            serde_json::to_value(frozen.initial_default_api()).unwrap(),
            saved["definition"]["generation_api_priority"][0]
        );
        let apis: Vec<_> = frozen.apis().iter().map(|api| json!({"api_id":api.api_id,"request_contract":api.request_contract,"supports_streaming":api.supports_streaming,"operations":api.operations})).collect();
        assert_eq!(json!(apis), saved["rules_apis"], "frozen {channel:?}");
        let mut definition = serde_json::to_value(channel.definition()).unwrap();
        definition["rules_version"] = json!(6);
        assert_eq!(
            definition, saved["definition"],
            "existing channel {channel:?}"
        );
        let config: ChannelConfig = serde_json::from_value(saved["config"].clone()).unwrap();
        config.validate().unwrap();
        let bytes: Vec<u8> = serde_json::from_value(saved["config_bincode"].clone()).unwrap();
        let (decoded, read): (ChannelConfig, usize) =
            bincode::decode_from_slice(&bytes, bincode::config::standard()).unwrap();
        assert_eq!(read, bytes.len());
        assert_eq!(decoded, config);
        assert_eq!(
            bincode::encode_to_vec(config, bincode::config::standard()).unwrap(),
            bytes
        );
        let bytes: Vec<u8> = serde_json::from_value(saved["channel_bincode"].clone()).unwrap();
        assert_eq!(
            bincode::encode_to_vec(channel, bincode::config::standard()).unwrap(),
            bytes
        );
        let (decoded, read): (ChannelType, usize) =
            bincode::decode_from_slice(&bytes, bincode::config::standard()).unwrap();
        assert_eq!(decoded, channel);
        assert_eq!(read, bytes.len());
    }
}

#[test]
fn channel_go_command_registry_has_only_declared_conversation_apis_and_current_rules() {
    use crate::enums::RequestOperation;
    use ChannelApiId as I;
    for (channel, apis, root) in [
        (
            ChannelType::OpencodeGo,
            vec![
                I::ChatCompletions,
                I::Responses,
                I::Messages,
                I::GenerateContent,
            ],
            "https://opencode.ai/inference/go",
        ),
        (
            ChannelType::CommandCode,
            vec![I::ChatCompletions, I::Responses, I::Messages],
            "https://api.commandcode.ai/provider/v1",
        ),
    ] {
        let definition = channel.definition();
        definition.validate().unwrap();
        assert_eq!(definition.rules_version, ChannelRulesVersion(7));
        assert_eq!(definition.default_base_url, Some(root));
        assert_eq!(definition.generation_api_priority, apis);
        assert_eq!(definition.apis.len(), apis.len());
        assert_eq!(
            definition.model_discovery.public_catalog,
            channel == ChannelType::CommandCode
        );
        for version in 1..=6 {
            assert_eq!(
                channel_rules_definition(channel, ChannelRulesVersion(version)),
                Err(ChannelRulesRegistryError::UnsupportedRulesVersion)
            );
        }
        let frozen = channel_rules_definition(channel, ChannelRulesVersion(7)).unwrap();
        assert_eq!(frozen.initial_default_api(), I::ChatCompletions);
        for api in definition.apis {
            assert_eq!(api.auth, ChannelApiAuth::BearerApiKey);
            assert_eq!(api.operations, &[RequestOperation::Conversation]);
            assert!(api.supports_streaming);
            assert_eq!(
                frozen.api(api.id).unwrap().request_contract,
                api.request_contract
            );
        }
        let policy = GenerationApiPolicy::initial(channel);
        assert_eq!(policy.default_api(), I::ChatCompletions);
        assert!(
            GenerationApiPolicy::try_new(channel, I::ChatCompletions, [I::ChatCompletions])
                .is_err()
        );
        assert!(GenerationApiPolicy::try_new(channel, I::ChatCompletions, [I::Messages]).is_ok());
        assert!(
            GenerationApiPolicy::try_new(channel, I::ChatCompletions, [I::ImagesGenerations])
                .is_err()
        );
        assert!(
            ChannelConfig::from_json(
                channel,
                1,
                r#"{"base_url_override":null,"use_proxy":false}"#
            )
            .is_err()
        );
    }
}

fn go_json(options: Value) -> String {
    json!({"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":options}).to_string()
}

#[test]
fn channel_go_command_fixed_session_config_is_bounded_normalized_and_channel_owned() {
    for (options, expected) in [
        (json!({}), None),
        (json!({"fixed_session_id":null}), None),
        (json!({"fixed_session_id":""}), None),
        (
            json!({"fixed_session_id":"shared-session"}),
            Some("shared-session".to_owned()),
        ),
        (
            json!({"fixed_session_id":"s".repeat(256)}),
            Some("s".repeat(256)),
        ),
    ] {
        let config =
            ChannelConfig::from_json(ChannelType::OpencodeGo, 2, &go_json(options)).unwrap();
        let ChannelConfig::OpencodeGo(go) = &config else {
            panic!()
        };
        assert_eq!(go.options.fixed_session_id, expected);
        let persisted = config.to_json().unwrap();
        assert_eq!(
            ChannelConfig::from_json(ChannelType::OpencodeGo, 2, &persisted).unwrap(),
            config
        );
        let encoded = bincode::encode_to_vec(&config, bincode::config::standard()).unwrap();
        let (decoded, read): (ChannelConfig, usize) =
            bincode::decode_from_slice(&encoded, bincode::config::standard()).unwrap();
        assert_eq!(decoded, config);
        assert_eq!(read, encoded.len());
        let same = config
            .plan_type_switch(ChannelType::OpencodeGo, None)
            .unwrap()
            .config;
        assert_eq!(same, config);
        let switched = config
            .plan_type_switch(ChannelType::CommandCode, None)
            .unwrap()
            .config;
        assert!(!switched.to_json().unwrap().contains("options"));
        let back = switched
            .plan_type_switch(ChannelType::OpencodeGo, None)
            .unwrap()
            .config;
        let ChannelConfig::OpencodeGo(back) = back else {
            panic!()
        };
        assert_eq!(back.options.fixed_session_id, None);
    }
    let missing_options = json!({"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}).to_string();
    assert!(ChannelConfig::from_json(ChannelType::OpencodeGo, 2, &missing_options).is_ok());
    for invalid in [
        json!(1),
        json!(false),
        json!([]),
        json!({}),
        json!(" leading"),
        json!("trailing "),
        json!("   "),
        json!("s".repeat(257)),
        json!(format!("{}x", "é".repeat(128))),
        json!("a\rb"),
        json!("a\nb"),
        json!("a\tb"),
        json!("a\u{7f}b"),
        json!("a\u{85}b"),
    ] {
        assert!(
            ChannelConfig::from_json(
                ChannelType::OpencodeGo,
                2,
                &go_json(json!({"fixed_session_id":invalid}))
            )
            .is_err()
        );
    }
    for invalid in [
        json!(null),
        json!({"unknown":true}),
        json!({"enforce_parameter_support":false}),
    ] {
        assert!(ChannelConfig::from_json(ChannelType::OpencodeGo, 2, &go_json(invalid)).is_err());
    }
    assert!(
        ChannelConfig::from_json(
            ChannelType::CommandCode,
            2,
            &go_json(json!({"fixed_session_id":"shared"}))
        )
        .is_err()
    );
    assert!(
        ChannelConfig::from_json(
            ChannelType::Openrouter,
            2,
            &go_json(json!({"fixed_session_id":"shared"}))
        )
        .is_err()
    );
    let mut manual = OpencodeGoChannelConfig::for_channel();
    manual.options.fixed_session_id = Some("bad\nheader".into());
    assert_eq!(
        ChannelConfig::OpencodeGo(manual).validate(),
        Err(ChannelConfigError::InvalidFixedSessionId)
    );
    for (channel, ordinal, config) in [
        (
            ChannelType::OpencodeGo,
            16,
            ChannelConfig::OpencodeGo(OpencodeGoChannelConfig::for_channel()),
        ),
        (
            ChannelType::CommandCode,
            17,
            ChannelConfig::CommandCode(KnownApiRootConfig::for_channel(ChannelType::CommandCode)),
        ),
    ] {
        assert_eq!(
            bincode::encode_to_vec(channel, bincode::config::standard()).unwrap(),
            vec![ordinal]
        );
        let encoded = bincode::encode_to_vec(&config, bincode::config::standard()).unwrap();
        assert_eq!(encoded[0], ordinal);
        let (decoded, read): (ChannelConfig, usize) =
            bincode::decode_from_slice(&encoded, bincode::config::standard()).unwrap();
        assert_eq!(decoded, config);
        assert_eq!(read, encoded.len());
        assert_eq!(
            serde_json::from_value::<ChannelType>(json!(channel.as_str())).unwrap(),
            channel
        );
    }
}
