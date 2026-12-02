use super::*;
use serde_json::{Value, json};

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
        assert_eq!(definition.default_base_url, Some(root));
        assert_eq!(definition.generation_api_priority, apis);
        assert_eq!(definition.apis.len(), apis.len());
        assert_eq!(
            definition.model_discovery.public_catalog,
            channel == ChannelType::CommandCode
        );
        assert_eq!(definition.generation_api_priority[0], I::ChatCompletions);
        for api in definition.apis {
            assert_eq!(api.auth, ChannelApiAuth::BearerApiKey);
            assert_eq!(api.operations, &[RequestOperation::Conversation]);
            assert!(api.supports_streaming);
            assert_eq!(
                definition.api(api.id).unwrap().request_contract,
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
            ChannelConfig::from_json(channel, r#"{"base_url_override":null,"use_proxy":false}"#)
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
        let config = ChannelConfig::from_json(ChannelType::OpencodeGo, &go_json(options)).unwrap();
        let ChannelConfig::OpencodeGo(go) = &config else {
            panic!()
        };
        assert_eq!(go.options.fixed_session_id, expected);
        let persisted = config.to_json().unwrap();
        assert_eq!(
            ChannelConfig::from_json(ChannelType::OpencodeGo, &persisted).unwrap(),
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
    assert!(ChannelConfig::from_json(ChannelType::OpencodeGo, &missing_options).is_ok());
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
        assert!(ChannelConfig::from_json(ChannelType::OpencodeGo, &go_json(invalid)).is_err());
    }
    assert!(
        ChannelConfig::from_json(
            ChannelType::CommandCode,
            &go_json(json!({"fixed_session_id":"shared"}))
        )
        .is_err()
    );
    assert!(
        ChannelConfig::from_json(
            ChannelType::Openrouter,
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
    for (channel, config) in [
        (
            ChannelType::OpencodeGo,
            ChannelConfig::OpencodeGo(OpencodeGoChannelConfig::for_channel()),
        ),
        (
            ChannelType::CommandCode,
            ChannelConfig::CommandCode(KnownApiRootConfig::for_channel(ChannelType::CommandCode)),
        ),
    ] {
        let encoded = bincode::encode_to_vec(&config, bincode::config::standard()).unwrap();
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
