use super::*;

#[test]
fn go_fixed_session_switch_preview_clears_only_on_leaving_the_type() {
    let mut go = OpencodeGoChannelConfig::for_channel();
    go.options.fixed_session_id = Some("fixed-a".into());
    let current = ChannelConfig::OpencodeGo(go);
    assert!(
        current
            .plan_type_switch(ChannelType::OpencodeGo, None)
            .unwrap()
            .cleared_fields
            .is_empty()
    );
    let switched = current
        .plan_type_switch(ChannelType::CommandCode, None)
        .unwrap();
    assert_eq!(
        switched.cleared_fields,
        vec![ClearedChannelField::FixedSessionId]
    );
    assert_eq!(
        current
            .plan_type_switch_to(switched.config.clone())
            .unwrap()
            .cleared_fields,
        vec![ClearedChannelField::FixedSessionId]
    );
    let back = switched
        .config
        .plan_type_switch(ChannelType::OpencodeGo, None)
        .unwrap();
    let ChannelConfig::OpencodeGo(back) = back.config else {
        panic!("Go config")
    };
    assert_eq!(back.options.fixed_session_id, None);
}
use crate::enums::{RequestOperation, UpstreamProtocol};

#[test]
fn model_directory_capability_is_code_owned_and_separate_from_generation() {
    assert_eq!(ChannelType::ALL.len(), 18);
    for channel in ChannelType::ALL {
        let definition = channel.definition();
        assert_eq!(
            definition.model_discovery.supported,
            channel != ChannelType::VertexAi
        );
        assert_eq!(
            definition.model_discovery.public_catalog,
            matches!(channel, ChannelType::Clinepass | ChannelType::CommandCode)
        );
        assert!(!definition.apis.is_empty());
    }
}

#[test]
fn request_contracts_expose_explicit_multi_operation_sets() {
    assert_eq!(
        ApiRequestContractId::ChatCompletions.implemented_operations(),
        &[RequestOperation::Conversation]
    );
    assert_eq!(
        ApiRequestContractId::GeminiGenerateContent.implemented_operations(),
        &[
            RequestOperation::Conversation,
            RequestOperation::ImageGeneration,
            RequestOperation::ImageEdit,
        ]
    );
    let gemini = ChannelType::Gemini.definition();
    assert!(gemini.implements_request_operation(RequestOperation::Conversation));
    assert!(gemini.implements_request_operation(RequestOperation::ImageGeneration));
    assert!(gemini.implements_request_operation(RequestOperation::ImageEdit));
    assert!(!gemini.implements_request_operation(RequestOperation::Rerank));
    assert!(
        !ChannelType::Anthropic
            .definition()
            .implements_request_operation(RequestOperation::ImageGeneration)
    );
}

#[test]
fn known_parameter_validation_is_typed_bounded_and_does_not_filter_business_json() {
    use serde_json::json;
    for (channel, contract, target, maximum) in [
        (
            ChannelType::Openai,
            ApiRequestContractId::ChatCompletions,
            "/temperature",
            2.0,
        ),
        (
            ChannelType::ResponsesCompatible,
            ApiRequestContractId::Responses,
            "/temperature",
            2.0,
        ),
        (
            ChannelType::Anthropic,
            ApiRequestContractId::AnthropicMessages,
            "/temperature",
            1.0,
        ),
        (
            ChannelType::Gemini,
            ApiRequestContractId::GeminiGenerateContent,
            "/generationConfig/temperature",
            2.0,
        ),
        (
            ChannelType::VertexAi,
            ApiRequestContractId::GeminiGenerateContent,
            "/generationConfig/topP",
            1.0,
        ),
    ] {
        for value in [json!(0), json!(maximum)] {
            validate_channel_parameter_value(channel, contract, target, &value).unwrap();
        }
        for value in [
            json!(-0.1),
            json!(maximum + 0.1),
            json!(null),
            json!("1"),
            json!({"temperature":1}),
        ] {
            let violation =
                validate_channel_parameter_value(channel, contract, target, &value).unwrap_err();
            assert_eq!(violation.target, target);
            let diagnostic = serde_json::to_string(&violation).unwrap();
            assert!(!diagnostic.contains("value"));
        }
    }
    for target in [
        "/metadata/temperature",
        "/tools/0/function/parameters/properties/top_p",
        "/tools/0/input_schema/properties/n",
        "/contents/0/parts/0/text",
    ] {
        let value = json!({"temperature":999,"n":0,"private_extension":{"logit_bias":"user data"}});
        let before = value.clone();
        validate_channel_parameter_value(
            ChannelType::Gemini,
            ApiRequestContractId::ChatCompletions,
            target,
            &value,
        )
        .unwrap();
        assert_eq!(value, before);
    }
}

#[test]
fn known_integer_controls_reject_fractional_string_zero_and_negative_values() {
    use serde_json::json;
    for (contract, target) in [
        (ApiRequestContractId::ChatCompletions, "/n"),
        (ApiRequestContractId::Responses, "/max_output_tokens"),
        (ApiRequestContractId::AnthropicMessages, "/max_tokens"),
        (
            ApiRequestContractId::GeminiGenerateContent,
            "/generationConfig/maxOutputTokens",
        ),
    ] {
        validate_channel_parameter_value(
            ChannelType::OpenaiCompatible,
            contract,
            target,
            &json!(1),
        )
        .unwrap();
        for invalid in [json!(0), json!(-1), json!(1.5), json!("1")] {
            assert_eq!(
                validate_channel_parameter_value(
                    ChannelType::OpenaiCompatible,
                    contract,
                    target,
                    &invalid
                )
                .unwrap_err()
                .rule_id,
                ChannelParameterRuleId::PositiveInteger
            );
        }
    }
}

#[test]
fn stable_channels_have_unique_apis_and_one_generation_default() {
    let names = ChannelType::ALL.map(|c| serde_json::to_string(&c).unwrap());
    assert_eq!(
        names,
        [
            "\"OPENAI\"",
            "\"ANTHROPIC\"",
            "\"GEMINI\"",
            "\"VERTEX_AI\"",
            "\"OPENAI_COMPATIBLE\"",
            "\"RESPONSES_COMPATIBLE\"",
            "\"ANTHROPIC_COMPATIBLE\"",
            "\"GEMINI_COMPATIBLE\"",
            "\"DEEPSEEK\"",
            "\"CLINEPASS\"",
            "\"CLIPROXYAPI\"",
            "\"SILICONFLOW\"",
            "\"OPENROUTER\"",
            "\"OPENCODE_ZEN\"",
            "\"XAI\"",
            "\"NEW_API\"",
            "\"OPENCODE_GO\"",
            "\"COMMAND_CODE\""
        ]
    );
    let expected = [
        ChannelApiId::Responses,
        ChannelApiId::Messages,
        ChannelApiId::GenerateContent,
        ChannelApiId::GenerateContent,
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::Messages,
        ChannelApiId::GenerateContent,
        ChannelApiId::ChatCompletions,
        ChannelApiId::ChatCompletions,
        ChannelApiId::ChatCompletions,
        ChannelApiId::ChatCompletions,
        ChannelApiId::ChatCompletions,
        ChannelApiId::ChatCompletions,
        ChannelApiId::Responses,
        ChannelApiId::ChatCompletions,
        ChannelApiId::ChatCompletions,
        ChannelApiId::ChatCompletions,
    ];
    assert_eq!(ChannelType::ALL.len(), 18);
    assert_eq!(expected.len(), ChannelType::ALL.len());
    for (channel, default) in ChannelType::ALL.into_iter().zip(expected) {
        let definition = channel.definition();
        definition.validate().unwrap();
        assert_eq!(definition.default_generation_api().unwrap().id, default);
        assert_eq!(
            definition
                .apis
                .iter()
                .filter(|a| a.is_default_generation)
                .count(),
            1
        );
    }
    assert!(serde_json::from_str::<ChannelType>("\"GEMINI_OPENAI\"").is_err());
    assert!(serde_json::from_str::<ChannelType>("\"OLLAMA\"").is_err());
}

#[test]
fn api_names_and_full_initial_operation_matrix_are_frozen() {
    use RequestOperation as O;
    let expected = [
        (
            ChannelType::Openai,
            vec![
                ("responses", vec![O::Conversation]),
                ("chat_completions", vec![O::Conversation]),
                ("images_generations", vec![O::ImageGeneration]),
                ("images_edits", vec![O::ImageEdit]),
                ("embeddings", vec![O::Embedding]),
            ],
        ),
        (
            ChannelType::Anthropic,
            vec![("messages", vec![O::Conversation])],
        ),
        (
            ChannelType::Gemini,
            vec![
                (
                    "generate_content",
                    vec![O::Conversation, O::ImageGeneration, O::ImageEdit],
                ),
                ("count_tokens", vec![O::CountTokens]),
                ("openai_chat", vec![O::Conversation]),
                ("openai_embeddings", vec![O::Embedding]),
            ],
        ),
        (
            ChannelType::VertexAi,
            vec![
                (
                    "generate_content",
                    vec![O::Conversation, O::ImageGeneration, O::ImageEdit],
                ),
                ("count_tokens", vec![O::CountTokens]),
            ],
        ),
        (
            ChannelType::OpenaiCompatible,
            vec![
                ("chat_completions", vec![O::Conversation]),
                ("images_generations", vec![O::ImageGeneration]),
                ("images_edits", vec![O::ImageEdit]),
                ("embeddings", vec![O::Embedding]),
                ("rerank", vec![O::Rerank]),
            ],
        ),
        (
            ChannelType::ResponsesCompatible,
            vec![("responses", vec![O::Conversation])],
        ),
        (
            ChannelType::AnthropicCompatible,
            vec![("messages", vec![O::Conversation])],
        ),
        (
            ChannelType::GeminiCompatible,
            vec![
                (
                    "generate_content",
                    vec![O::Conversation, O::ImageGeneration, O::ImageEdit],
                ),
                ("count_tokens", vec![O::CountTokens]),
            ],
        ),
        (
            ChannelType::Deepseek,
            vec![
                ("chat_completions", vec![O::Conversation]),
                ("responses", vec![O::Conversation]),
                ("messages", vec![O::Conversation]),
            ],
        ),
        (
            ChannelType::Clinepass,
            vec![("chat_completions", vec![O::Conversation])],
        ),
        (
            ChannelType::Cliproxyapi,
            vec![
                ("chat_completions", vec![O::Conversation]),
                ("responses", vec![O::Conversation]),
                ("messages", vec![O::Conversation]),
                ("generate_content", vec![O::Conversation]),
                ("images_generations", vec![O::ImageGeneration]),
                ("images_edits", vec![O::ImageEdit]),
            ],
        ),
        (
            ChannelType::Siliconflow,
            vec![
                ("chat_completions", vec![O::Conversation]),
                ("messages", vec![O::Conversation]),
                ("images_generations", vec![O::ImageGeneration, O::ImageEdit]),
                ("embeddings", vec![O::Embedding]),
                ("rerank", vec![O::Rerank]),
            ],
        ),
        (
            ChannelType::Openrouter,
            vec![
                ("chat_completions", vec![O::Conversation]),
                ("responses", vec![O::Conversation]),
                ("messages", vec![O::Conversation]),
                ("images_generations", vec![O::ImageGeneration, O::ImageEdit]),
                ("embeddings", vec![O::Embedding]),
                ("rerank", vec![O::Rerank]),
            ],
        ),
        (
            ChannelType::OpencodeZen,
            vec![
                ("chat_completions", vec![O::Conversation]),
                ("responses", vec![O::Conversation]),
                ("messages", vec![O::Conversation]),
                // Reusing the Gemini request contract neither publishes its
                // image operations nor grants independent image capability:
                // OpenCode Zen is a Conversation-only channel like CLIProxyAPI.
                ("generate_content", vec![O::Conversation]),
            ],
        ),
        (
            ChannelType::Xai,
            vec![
                ("responses", vec![O::Conversation]),
                ("chat_completions", vec![O::Conversation]),
                ("images_generations", vec![O::ImageGeneration]),
                ("images_edits", vec![O::ImageEdit]),
            ],
        ),
        (
            ChannelType::NewApi,
            vec![
                ("chat_completions", vec![O::Conversation]),
                ("responses", vec![O::Conversation]),
                ("messages", vec![O::Conversation]),
                ("generate_content", vec![O::Conversation]),
                ("images_generations", vec![O::ImageGeneration]),
                ("images_edits", vec![O::ImageEdit]),
                ("embeddings", vec![O::Embedding]),
                ("rerank", vec![O::Rerank]),
            ],
        ),
    ];
    for (channel, apis) in expected {
        let actual = channel
            .definition()
            .apis
            .iter()
            .map(|api| {
                (
                    serde_json::to_value(api.id)
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_owned(),
                    api.implemented_operations().to_vec(),
                )
            })
            .collect::<Vec<_>>();
        let expected = apis
            .into_iter()
            .map(|(id, operations)| (id.to_string(), operations))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }
}

#[test]
fn contract_reuse_does_not_conflate_channel_api_or_wire_identity() {
    let gemini = ChannelApiIdentity {
        channel_type: ChannelType::Gemini,
        api_id: ChannelApiId::OpenaiChat,
    };
    let openai = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    assert_ne!(gemini, openai);
    assert_eq!(
        gemini.definition().unwrap().request_contract,
        openai.definition().unwrap().request_contract
    );
    assert_eq!(
        gemini
            .definition()
            .unwrap()
            .request_contract
            .wire_protocol(),
        UpstreamProtocol::Openai
    );
    assert_ne!(
        gemini.definition().unwrap().constraint_policy,
        openai.definition().unwrap().constraint_policy
    );
    assert_eq!(
        ChannelType::Gemini
            .definition()
            .api(ChannelApiId::GenerateContent)
            .unwrap()
            .auth,
        ChannelApiAuth::GeminiApiKey
    );
    assert_eq!(
        gemini.definition().unwrap().auth,
        ChannelApiAuth::BearerApiKey
    );
    assert_eq!(
        ChannelType::Openai.definition().api(ChannelApiId::Rerank),
        Err(ChannelContractError::UnknownApi)
    );
}

#[test]
fn malformed_declarations_cannot_select_by_array_order() {
    const NO_DEFAULT: &[ChannelApiDefinition] = &[ChannelApiDefinition {
        is_default_generation: false,
        ..ChannelType::Anthropic.definition().apis[0]
    }];
    const WRONG_STREAM: &[ChannelApiDefinition] = &[
        ChannelApiDefinition {
            supports_streaming: true,
            ..ChannelType::Openai.definition().apis[2]
        },
        ChannelType::Openai.definition().apis[0],
    ];
    const DUPLICATE: &[ChannelApiDefinition] = &[
        ChannelApiDefinition {
            id: ChannelApiId::Responses,
            request_contract: ApiRequestContractId::Responses,
            operations: ApiRequestContractId::Responses.implemented_operations(),
            supports_streaming: true,
            is_default_generation: true,
            auth: ChannelApiAuth::BearerApiKey,
            endpoint: ChannelEndpoint::Responses,
            constraint_policy: ChannelConstraintPolicy::Openai,
            response_adapter: ChannelResponseAdapter::Responses,
        },
        ChannelApiDefinition {
            id: ChannelApiId::ChatCompletions,
            request_contract: ApiRequestContractId::Responses,
            operations: ApiRequestContractId::Responses.implemented_operations(),
            supports_streaming: true,
            is_default_generation: true,
            auth: ChannelApiAuth::BearerApiKey,
            endpoint: ChannelEndpoint::ChatCompletions,
            constraint_policy: ChannelConstraintPolicy::Openai,
            response_adapter: ChannelResponseAdapter::Responses,
        },
    ];
    let mut definition = ChannelType::Openai.definition();
    definition.apis = DUPLICATE;
    assert_eq!(
        definition.default_generation_api(),
        Err(ChannelContractError::InvalidDefinition)
    );
    definition.apis = &[];
    assert_eq!(
        definition.validate(),
        Err(ChannelContractError::InvalidDefinition)
    );
    definition = ChannelType::Anthropic.definition();
    definition.apis = NO_DEFAULT;
    assert_eq!(
        definition.validate(),
        Err(ChannelContractError::InvalidDefinition)
    );
    definition = ChannelType::Openai.definition();
    definition.apis = WRONG_STREAM;
    assert_eq!(
        definition.validate(),
        Err(ChannelContractError::InvalidDefinition)
    );
}

#[test]
fn incompatible_credentials_are_rejected_by_pure_rules() {
    for channel in ChannelType::ALL {
        let definition = channel.definition();
        let correct = definition.credential_form;
        let wrong = if correct == ChannelCredentialForm::ApiKey {
            ChannelCredentialForm::VertexServiceAccount
        } else {
            ChannelCredentialForm::ApiKey
        };
        definition.validate_credential(correct).unwrap();
        assert_eq!(
            definition.validate_credential(wrong),
            Err(ChannelContractError::IncompatibleCredential)
        );
    }
}

#[test]
fn bounded_typed_json_rejects_retired_fields_and_wrong_types() {
    for channel in [
        ChannelType::Openai,
        ChannelType::Anthropic,
        ChannelType::Gemini,
    ] {
        let config = ChannelConfig::from_json(
            channel,
            1,
            r#"{"base_url_override":null,"use_proxy":false}"#,
        )
        .unwrap();
        assert_eq!(
            ChannelConfig::from_json(
                channel,
                CHANNEL_CONFIG_STRUCTURE_VERSION,
                &config.to_json().unwrap()
            )
            .unwrap(),
            config
        );
        for field in [
            "default_source_id",
            "sources",
            "chat_completions_enabled",
            "path_override",
            "reported_cost_profile",
            "project",
        ] {
            let json = format!(r#"{{"base_url_override":null,"use_proxy":false,"{field}":null}}"#);
            assert_eq!(
                ChannelConfig::from_json(channel, 1, &json),
                Err(ChannelConfigError::InvalidFields)
            );
        }
    }
    for channel in [
        ChannelType::OpenaiCompatible,
        ChannelType::ResponsesCompatible,
        ChannelType::AnthropicCompatible,
        ChannelType::GeminiCompatible,
    ] {
        assert!(ChannelConfig::from_json(channel, 1, r#"{"use_proxy":false}"#).is_err());
        assert_eq!(
            ChannelConfig::from_json(channel, 1, r#"{"base_url":"","use_proxy":false}"#),
            Err(ChannelConfigError::RequiredBaseUrl)
        );
        let config = ChannelConfig::from_json(
            channel,
            1,
            r#"{"base_url":"http://localhost:11434/v1","use_proxy":true}"#,
        )
        .unwrap();
        assert_eq!(
            ChannelConfig::from_json(
                channel,
                CHANNEL_CONFIG_STRUCTURE_VERSION,
                &config.to_json().unwrap()
            )
            .unwrap(),
            config
        );
        assert_eq!(
            config.resolved_api_root().unwrap().as_str(),
            "http://localhost:11434/v1"
        );
    }
    assert_eq!(
        ChannelConfig::from_json(ChannelType::Openai, 3, "{}"),
        Err(ChannelConfigError::UnsupportedVersion)
    );
    assert_eq!(
        ChannelConfig::from_json(
            ChannelType::Openai,
            1,
            &" ".repeat(MAX_CHANNEL_CONFIG_JSON_BYTES + 1)
        ),
        Err(ChannelConfigError::TooLarge)
    );
    assert!(
        ChannelConfig::from_json(
            ChannelType::Openai,
            1,
            r#"{"base_url_override":null,"use_proxy":"false"}"#
        )
        .is_err()
    );
    let config = ChannelConfig::Openai(KnownApiRootConfig::default());
    assert_eq!(
        config.validate_version(ChannelType::Gemini, 1),
        Err(ChannelConfigError::TypeMismatch)
    );
}

#[test]
fn root_validation_rejects_credentials_queries_and_normalized_path_escape() {
    for root in [
        "file:///v1",
        "https:///example.test/v1",
        "https://@example.test/v1",
        "https://user:pass@example.test/v1",
        "https://example.test/v1?key=secret",
        "https://example.test/v1#fragment",
        "https://example.test/v1/../escape",
        "https://example.test/v1/./escape",
        "https://example.test/v1/%2e%2e/escape",
        "https://example.test/v1/%2Fescape",
        "https://example.test/v1/%5cescape",
        "https://example.test/v1/%252e%252e",
        "https://example.test/v1\\escape",
        "https://example.test/v1\n",
        "https://example.test/%",
        "https://example.test/%00",
        "https://example.test/%3Fkey",
    ] {
        assert_eq!(
            validate_channel_api_root(root),
            Err(ChannelConfigError::InvalidBaseUrl),
            "{root:?}"
        );
    }
    for root in [
        "https://example.test/custom/api-root",
        "http://127.0.0.1:11434/v1/",
        "https://example.test/%61pi",
    ] {
        validate_channel_api_root(root).unwrap();
    }
}

#[test]
fn known_type_switch_uses_new_default_but_preserves_explicit_root_and_proxy() {
    let original = ChannelConfig::Openai(KnownApiRootConfig {
        generation_api_policy: crate::channel::GenerationApiPolicy::initial(
            crate::channel::ChannelType::Openai,
        ),
        base_url_override: None,
        use_proxy: true,
    });
    assert_eq!(
        original.resolved_api_root().unwrap().as_str(),
        "https://api.openai.com/v1"
    );
    let switched = original
        .plan_type_switch(ChannelType::Gemini, None)
        .unwrap();
    assert!(switched.config.use_proxy());
    assert!(switched.config.explicit_base_url().is_none());
    assert_eq!(
        switched.config.resolved_api_root().unwrap().as_str(),
        "https://generativelanguage.googleapis.com/v1beta"
    );
    assert_eq!(
        original.plan_type_switch(ChannelType::OpenaiCompatible, None),
        Err(ChannelConfigError::RequiredBaseUrl)
    );
    let explicit = ChannelConfig::Openai(KnownApiRootConfig {
        generation_api_policy: crate::channel::GenerationApiPolicy::initial(
            crate::channel::ChannelType::Openai,
        ),
        base_url_override: Some("https://example.test/custom/root/".into()),
        use_proxy: true,
    });
    let switched = explicit
        .plan_type_switch(ChannelType::GeminiCompatible, None)
        .unwrap();
    assert_eq!(
        switched.config.explicit_base_url(),
        explicit.explicit_base_url()
    );
    assert_eq!(
        switched.config.resolved_api_root().unwrap().as_str(),
        "https://example.test/custom/root/"
    );
    assert_eq!(
        switched
            .config
            .plan_type_switch(ChannelType::Openai, None)
            .unwrap()
            .config,
        explicit
    );
}

#[test]
fn manager_type_switch_accepts_valid_operator_supplied_required_target_values() {
    let original = ChannelConfig::Openai(KnownApiRootConfig::default());
    let compatible = ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
        generation_api_policy: crate::channel::GenerationApiPolicy::initial(
            crate::channel::ChannelType::OpenaiCompatible,
        ),
        base_url: "https://compatible.example/api/v1".into(),
        use_proxy: true,
    });
    let preview = original
        .plan_type_switch_to(compatible.clone())
        .expect("an explicit compatible API root should satisfy the target contract");
    assert_eq!(preview.config, compatible);
    assert!(preview.cleared_fields.is_empty());

    let vertex = ChannelConfig::VertexAi(VertexChannelConfig {
        generation_api_policy: crate::channel::GenerationApiPolicy::initial(
            crate::channel::ChannelType::VertexAi,
        ),
        project: "project-a".into(),
        location: "global".into(),
        use_proxy: false,
    });
    let back = vertex
        .plan_type_switch_to(ChannelConfig::Anthropic(KnownApiRootConfig::for_channel(
            crate::channel::ChannelType::Anthropic,
        )))
        .unwrap();
    assert_eq!(
        back.cleared_fields,
        [ClearedChannelField::Project, ClearedChannelField::Location]
    );
}

#[test]
fn vertex_deployment_is_required_fixed_and_cleared_only_on_type_switch() {
    let root = ChannelConfig::Openai(KnownApiRootConfig {
        generation_api_policy: crate::channel::GenerationApiPolicy::initial(
            crate::channel::ChannelType::Openai,
        ),
        base_url_override: Some("https://example.test/v1".into()),
        use_proxy: true,
    });
    assert_eq!(
        root.plan_type_switch(ChannelType::VertexAi, None),
        Err(ChannelConfigError::InvalidVertexDeployment)
    );
    let deployment = VertexChannelConfig {
        generation_api_policy: crate::channel::GenerationApiPolicy::initial(
            crate::channel::ChannelType::VertexAi,
        ),
        project: "test-project".into(),
        location: "us-central1".into(),
        use_proxy: false,
    };
    let switched = root
        .plan_type_switch(ChannelType::VertexAi, Some(deployment.clone()))
        .unwrap();
    assert_eq!(switched.cleared_fields, [ClearedChannelField::BaseUrl]);
    assert!(switched.config.use_proxy());
    assert_eq!(
        switched.config.resolved_api_root().unwrap().as_str(),
        "https://us-central1-aiplatform.googleapis.com/v1/projects/test-project/locations/us-central1/publishers/google"
    );
    assert_eq!(
        ChannelConfig::from_json(
            ChannelType::VertexAi,
            CHANNEL_CONFIG_STRUCTURE_VERSION,
            &switched.config.to_json().unwrap()
        )
        .unwrap(),
        switched.config
    );
    let back = switched
        .config
        .plan_type_switch(ChannelType::Anthropic, None)
        .unwrap();
    assert_eq!(
        back.cleared_fields,
        [ClearedChannelField::Project, ClearedChannelField::Location]
    );
    assert_eq!(
        back.config.resolved_api_root().unwrap().as_str(),
        "https://api.anthropic.com/v1"
    );
    let global = ChannelConfig::VertexAi(VertexChannelConfig {
        location: "global".into(),
        ..deployment.clone()
    });
    assert_eq!(
        global.resolved_api_root().unwrap().host_str(),
        Some("aiplatform.googleapis.com")
    );
    for (project, location) in [
        ("", "global"),
        ("p/../x", "global"),
        ("p", "global.example.test"),
        ("p", "../escape"),
        ("p", "-region"),
    ] {
        assert!(
            VertexChannelConfig {
                generation_api_policy: crate::channel::GenerationApiPolicy::initial(
                    crate::channel::ChannelType::VertexAi
                ),
                project: project.into(),
                location: location.into(),
                use_proxy: false
            }
            .validate()
            .is_err()
        );
    }
    assert!(ChannelConfig::from_json(ChannelType::VertexAi, 1, r#"{"project":"p","location":"global","use_proxy":false,"token_uri":"https://evil.test"}"#).is_err());
}

#[test]
fn deepseek_is_a_current_only_three_wire_generation_channel() {
    let channel = ChannelType::Deepseek;
    let definition = channel.definition();
    definition.validate().unwrap();
    assert_eq!(
        definition.default_base_url,
        Some("https://api.deepseek.com")
    );
    assert_eq!(
        channel.generation_api_priority(),
        &[
            ChannelApiId::ChatCompletions,
            ChannelApiId::Responses,
            ChannelApiId::Messages
        ]
    );
    assert_eq!(definition.apis.len(), 3);
    assert!(definition.apis.iter().all(|api| {
        api.implements_operation(RequestOperation::Conversation) && api.supports_streaming
    }));
    assert!(!definition.supports_operation(RequestOperation::Embedding));
    assert!(channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V1).is_err());
    let config = ChannelConfig::Deepseek(KnownApiRootConfig::for_channel(channel));
    let json = config.to_json().unwrap();
    assert_eq!(ChannelConfig::from_json(channel, 2, &json).unwrap(), config);
    assert!(config.validate_version(channel, 1).is_err());
    assert!(
        ChannelConfig::from_json(
            channel,
            1,
            r#"{"base_url_override":null,"use_proxy":false}"#
        )
        .is_err()
    );
}

#[test]
fn deepseek_patch_controls_share_final_parameter_constraints_and_leave_schema_properties_opaque() {
    use serde_json::json;
    for (contract, target, value) in [
        (
            ApiRequestContractId::ChatCompletions,
            "/user_id",
            json!("caller_123"),
        ),
        (
            ApiRequestContractId::Responses,
            "/user",
            json!("caller_123"),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/metadata",
            json!({"user_id":"caller_123"}),
        ),
        (
            ApiRequestContractId::ChatCompletions,
            "/reasoning_effort",
            json!("max"),
        ),
        (
            ApiRequestContractId::Responses,
            "/reasoning/effort",
            json!("max"),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/output_config/effort",
            json!("max"),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/temperature",
            json!(2),
        ),
    ] {
        validate_channel_parameter_value(ChannelType::Deepseek, contract, target, &value).unwrap();
        validate_channel_patch_parameter(
            ChannelType::Deepseek,
            contract,
            crate::enums::RequestPatchPlacement::Body,
            target,
            crate::enums::RequestPatchOperation::Set,
            Some(&value.to_string()),
        )
        .unwrap();
    }
    for contract in [
        ApiRequestContractId::ChatCompletions,
        ApiRequestContractId::Responses,
        ApiRequestContractId::AnthropicMessages,
    ] {
        assert!(
            validate_channel_patch_parameter(
                ChannelType::Deepseek,
                contract,
                crate::enums::RequestPatchPlacement::Body,
                "/undeclared_control",
                crate::enums::RequestPatchOperation::Set,
                Some("true")
            )
            .is_err()
        );
    }
    for (contract, target, value) in [
        (
            ApiRequestContractId::ChatCompletions,
            "/response_format",
            json!({"type":"json_schema","json_schema":{"strict":true}}),
        ),
        (
            ApiRequestContractId::Responses,
            "/parallel_tool_calls",
            json!(false),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/thinking/budget_tokens",
            json!(1024),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/thinking",
            json!({"type":"adaptive"}),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/thinking/type",
            json!("adaptive"),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/tool_choice/disable_parallel_tool_use",
            json!(true),
        ),
        (
            ApiRequestContractId::ChatCompletions,
            "/messages/0/prefix",
            json!(true),
        ),
        (
            ApiRequestContractId::ChatCompletions,
            "/tools/0/function/strict",
            json!(true),
        ),
        (
            ApiRequestContractId::Responses,
            "/tools/0/strict",
            json!(true),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/tools/0/strict",
            json!("true"),
        ),
        (
            ApiRequestContractId::ChatCompletions,
            "/user",
            json!("caller_123"),
        ),
        (
            ApiRequestContractId::Responses,
            "/user",
            json!("invalid@email.example"),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/metadata",
            json!({"user_id":"caller_123","unhonored_tag":"tag"}),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/output_config",
            json!(false),
        ),
    ] {
        assert!(
            validate_channel_parameter_value(ChannelType::Deepseek, contract, target, &value)
                .is_err()
        );
        assert!(
            validate_channel_patch_parameter(
                ChannelType::Deepseek,
                contract,
                crate::enums::RequestPatchPlacement::Body,
                target,
                crate::enums::RequestPatchOperation::Set,
                Some(&value.to_string())
            )
            .is_err()
        );
    }
    validate_channel_parameter_value(
        ChannelType::Deepseek,
        ApiRequestContractId::Responses,
        "/tools/0/parameters/properties/thinking",
        &json!({"const":{"budget_tokens":-1,"parallel_tool_calls":false}}),
    )
    .unwrap();
}

#[test]
fn clinepass_has_one_generation_api_and_its_own_known_root_config_and_rules_identity() {
    let channel = ChannelType::Clinepass;
    let definition = channel.definition();
    definition.validate().unwrap();
    assert_eq!(
        definition.default_base_url,
        Some("https://api.cline.bot/api/v1")
    );
    assert_eq!(definition.credential_form, ChannelCredentialForm::ApiKey);
    assert_eq!(definition.apis.len(), 1);
    let api = definition.default_generation_api().unwrap();
    assert_eq!(api.id, ChannelApiId::ChatCompletions);
    assert_eq!(api.auth, ChannelApiAuth::BearerApiKey);
    assert_eq!(api.endpoint, ChannelEndpoint::ChatCompletions);
    assert_eq!(
        api.constraint_policy,
        ChannelConstraintPolicy::ClinepassChat
    );
    assert!(api.supports_streaming);
    assert_eq!(
        channel.generation_api_priority(),
        &[ChannelApiId::ChatCompletions]
    );
    assert!(!definition.supports_operation(RequestOperation::Embedding));
    let config = ChannelConfig::Clinepass(KnownApiRootConfig::for_channel(channel));
    let json = config.to_json().unwrap();
    assert_eq!(ChannelConfig::from_json(channel, 2, &json).unwrap(), config);
    assert!(
        ChannelConfig::from_json(
            channel,
            1,
            r#"{"base_url_override":null,"use_proxy":false}"#
        )
        .is_err()
    );
    assert!(super::rules::channel_rules_definition(channel, HISTORICAL_CHANNEL_RULES_V1).is_err());
    assert_eq!(serde_json::to_string(&channel).unwrap(), "\"CLINEPASS\"");
}

#[test]
fn clinepass_static_patch_and_runtime_controls_use_the_same_constraints() {
    use crate::enums::{RequestPatchOperation, RequestPatchPlacement};
    for (path, value, valid) in [
        ("/temperature", serde_json::json!(1.5), true),
        ("/temperature", serde_json::Value::Null, true),
        ("/temperature", serde_json::json!(2.1), false),
        (
            "/model",
            serde_json::json!("cline-pass/provider/model"),
            true,
        ),
        ("/model", serde_json::json!("bare"), false),
        ("/stream/child", serde_json::json!(true), false),
        ("/temperature/child", serde_json::Value::Null, false),
        (
            "/stream_options/include_usage",
            serde_json::Value::Null,
            false,
        ),
        ("/n", serde_json::json!(1), true),
        ("/n", serde_json::json!(2), false),
        ("/stream", serde_json::json!(false), true),
        ("/stream", serde_json::json!(1), false),
        ("/reasoning_effort", serde_json::json!("max"), true),
        ("/reasoning_effort", serde_json::json!("future"), false),
        ("/max_tokens", serde_json::json!(128), true),
        ("/max_tokens", serde_json::json!(-1), false),
        (
            "/stream_options/include_usage",
            serde_json::json!(true),
            true,
        ),
        (
            "/stream_options/include_usage",
            serde_json::json!("true"),
            false,
        ),
        ("/store", serde_json::json!(false), true),
        ("/store", serde_json::json!(true), false),
        ("/conversation", serde_json::json!({"id":"remote"}), false),
        ("/modalities", serde_json::json!(["text"]), true),
        ("/modalities", serde_json::json!(["audio"]), false),
        (
            "/native_extension",
            serde_json::json!({"conversation":"business","stream":7}),
            true,
        ),
        (
            "/tools/0/function/parameters/properties/conversation",
            serde_json::json!({"type":"string"}),
            true,
        ),
    ] {
        let direct = validate_channel_parameter_value(
            ChannelType::Clinepass,
            ApiRequestContractId::ChatCompletions,
            path,
            &value,
        );
        let encoded = value.to_string();
        let patch = validate_channel_patch_parameter(
            ChannelType::Clinepass,
            ApiRequestContractId::ChatCompletions,
            RequestPatchPlacement::Body,
            path,
            RequestPatchOperation::Set,
            Some(&encoded),
        );
        assert_eq!(direct, patch, "{path}");
        assert_eq!(direct.is_ok(), valid, "{path}");
    }
}

#[test]
fn new_channels_have_exact_v4_operation_subsets_and_priority() {
    use ChannelApiId as I;
    use RequestOperation as O;

    let cli = ChannelType::Cliproxyapi.definition();
    cli.validate().unwrap();
    assert_eq!(cli.config_shape, ChannelConfigShape::DeploymentRoot);
    assert_eq!(cli.default_base_url, None);
    assert_eq!(cli.credential_form, ChannelCredentialForm::ApiKey);
    assert_eq!(
        cli.generation_api_priority,
        &[
            I::ChatCompletions,
            I::Responses,
            I::Messages,
            I::GenerateContent
        ]
    );
    assert_eq!(
        cli.api(I::GenerateContent)
            .unwrap()
            .implemented_operations(),
        &[O::Conversation]
    );
    assert!(
        !cli.api(I::GenerateContent)
            .unwrap()
            .implements_operation(O::ImageGeneration)
    );
    assert!(cli.api(I::ImagesGenerations).unwrap().supports_streaming);
    assert!(cli.api(I::ImagesEdits).unwrap().supports_streaming);

    let siliconflow = ChannelType::Siliconflow.definition();
    siliconflow.validate().unwrap();
    assert_eq!(
        siliconflow.default_base_url,
        Some("https://api.siliconflow.cn/v1")
    );
    assert_eq!(
        siliconflow.generation_api_priority,
        &[I::ChatCompletions, I::Messages]
    );
    let images = siliconflow.api(I::ImagesGenerations).unwrap();
    assert_eq!(
        images.request_contract,
        ApiRequestContractId::SiliconflowImages
    );
    assert_eq!(
        images.implemented_operations(),
        &[O::ImageGeneration, O::ImageEdit]
    );
    assert!(!images.supports_streaming);
    assert!(siliconflow.api(I::ImagesEdits).is_err());
}

#[test]
fn cliproxyapi_native_repetition_penalty_is_bounded_for_requests_and_patches() {
    use crate::enums::{RequestPatchOperation, RequestPatchPlacement};

    for (value, valid) in [
        (serde_json::json!(0.01), true),
        (serde_json::json!(1.1), true),
        (serde_json::json!(2.0), true),
        (serde_json::json!(0), false),
        (serde_json::json!(2.01), false),
        (serde_json::json!("1.1"), false),
    ] {
        let direct = validate_channel_parameter_value(
            ChannelType::Cliproxyapi,
            ApiRequestContractId::ChatCompletions,
            "/repetition_penalty",
            &value,
        );
        let encoded = value.to_string();
        let patch = validate_channel_patch_parameter(
            ChannelType::Cliproxyapi,
            ApiRequestContractId::ChatCompletions,
            RequestPatchPlacement::Body,
            "/repetition_penalty",
            RequestPatchOperation::Set,
            Some(&encoded),
        );
        assert_eq!(direct, patch);
        assert_eq!(direct.is_ok(), valid);
    }
}

#[test]
fn cliproxyapi_images_controls_share_request_and_patch_constraints() {
    use crate::enums::{RequestPatchOperation, RequestPatchPlacement};

    for contract in [
        ApiRequestContractId::ImagesGenerations,
        ApiRequestContractId::ImagesEdits,
    ] {
        for (target, value, valid) in [
            ("/seed", serde_json::json!(u32::MAX), true),
            ("/seed", serde_json::json!(-1), false),
            ("/num_inference_steps", serde_json::json!(1), true),
            ("/num_inference_steps", serde_json::json!(0), false),
            ("/response_format", serde_json::json!("url"), true),
            ("/response_format", serde_json::json!("bytes"), false),
            ("/guidance_scale", serde_json::json!(100.0), true),
            ("/guidance_scale", serde_json::json!(100.1), false),
            ("/batch_size", serde_json::json!(1), false),
        ] {
            let direct = validate_channel_parameter_value(
                ChannelType::Cliproxyapi,
                contract,
                target,
                &value,
            );
            let patch = validate_channel_patch_parameter(
                ChannelType::Cliproxyapi,
                contract,
                RequestPatchPlacement::Body,
                target,
                RequestPatchOperation::Set,
                Some(&value.to_string()),
            );
            assert_eq!(direct, patch, "{contract:?} {target}");
            assert_eq!(direct.is_ok(), valid, "{contract:?} {target}");
        }
    }
}

#[test]
fn siliconflow_conversation_constraints_are_contract_specific_and_patch_safe() {
    use crate::enums::{RequestPatchOperation, RequestPatchPlacement};

    for (contract, target, value) in [
        (
            ApiRequestContractId::ChatCompletions,
            "/enable_thinking",
            serde_json::json!(true),
        ),
        (
            ApiRequestContractId::ChatCompletions,
            "/thinking_budget",
            serde_json::json!(128),
        ),
        (
            ApiRequestContractId::ChatCompletions,
            "/reasoning_effort",
            serde_json::json!("max"),
        ),
        (
            ApiRequestContractId::ChatCompletions,
            "/min_p",
            serde_json::json!(0.25),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/temperature",
            serde_json::json!(2.0),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/top_k",
            serde_json::json!(50.5),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/thinking",
            serde_json::json!({"type":"enabled","budget_tokens":0}),
        ),
    ] {
        validate_channel_parameter_value(ChannelType::Siliconflow, contract, target, &value)
            .unwrap();
        validate_channel_patch_parameter(
            ChannelType::Siliconflow,
            contract,
            RequestPatchPlacement::Body,
            target,
            RequestPatchOperation::Set,
            Some(&value.to_string()),
        )
        .unwrap();
    }

    for (contract, target, value) in [
        (
            ApiRequestContractId::ChatCompletions,
            "/thinking_budget",
            serde_json::json!(127),
        ),
        (
            ApiRequestContractId::ChatCompletions,
            "/reasoning_effort",
            serde_json::json!("medium"),
        ),
        (
            ApiRequestContractId::ChatCompletions,
            "/repetition_penalty",
            serde_json::json!(1.1),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/temperature",
            serde_json::json!(2.1),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/thinking",
            serde_json::json!({"type":"enabled"}),
        ),
        (
            ApiRequestContractId::AnthropicMessages,
            "/undeclared_control",
            serde_json::json!(true),
        ),
    ] {
        assert!(
            validate_channel_parameter_value(ChannelType::Siliconflow, contract, target, &value,)
                .is_err(),
            "{contract:?} {target}"
        );
    }
}

#[test]
fn siliconflow_images_patch_contract_accepts_only_native_bounded_scalars() {
    use crate::enums::{RequestPatchOperation, RequestPatchPlacement};

    for (target, value) in [
        ("/image_size", serde_json::json!("1024x1024")),
        (
            "/image",
            serde_json::json!("https://example.test/input.png"),
        ),
        ("/image2", serde_json::json!("data:image/png;base64,AA==")),
        ("/seed", serde_json::json!(9_999_999_999_u64)),
        ("/negative_prompt", serde_json::json!("blur")),
        ("/num_inference_steps", serde_json::json!(100)),
        ("/guidance_scale", serde_json::json!(20.0)),
        ("/cfg", serde_json::json!(0.1)),
    ] {
        validate_channel_patch_parameter(
            ChannelType::Siliconflow,
            ApiRequestContractId::SiliconflowImages,
            RequestPatchPlacement::Body,
            target,
            RequestPatchOperation::Set,
            Some(&value.to_string()),
        )
        .unwrap_or_else(|error| panic!("{target}: {error:?}"));
    }
    for (target, value) in [
        ("/n", serde_json::json!(2)),
        ("/stream", serde_json::json!(true)),
        ("/batch_size", serde_json::json!(1)),
        ("/mask", serde_json::json!("https://example.test/mask.png")),
        ("/response_format", serde_json::json!("b64_json")),
        ("/seed", serde_json::json!(10_000_000_000_u64)),
        ("/num_inference_steps", serde_json::json!(0)),
        ("/guidance_scale", serde_json::json!(20.1)),
        ("/cfg", serde_json::json!(0.0)),
    ] {
        assert!(
            validate_channel_patch_parameter(
                ChannelType::Siliconflow,
                ApiRequestContractId::SiliconflowImages,
                RequestPatchPlacement::Body,
                target,
                RequestPatchOperation::Set,
                Some(&value.to_string()),
            )
            .is_err(),
            "{target}"
        );
    }
}

#[test]
fn deployment_root_is_required_and_never_accepts_a_protocol_version_root() {
    let policy = GenerationApiPolicy::initial(ChannelType::Cliproxyapi);
    for invalid in [
        "",
        "https://gateway.example/v1",
        "https://gateway.example/prefix/v1/",
        "https://gateway.example/V1BETA",
    ] {
        let config = ChannelConfig::Cliproxyapi(DeploymentRootConfig {
            base_url: invalid.to_string(),
            use_proxy: false,
            generation_api_policy: policy.clone(),
        });
        assert!(config.validate().is_err(), "root={invalid}");
    }
    let config = ChannelConfig::Cliproxyapi(DeploymentRootConfig {
        base_url: "https://gateway.example/reverse/cli".to_string(),
        use_proxy: true,
        generation_api_policy: policy,
    });
    config.validate().unwrap();
    assert_eq!(
        config.resolved_api_root().unwrap().as_str(),
        "https://gateway.example/reverse/cli"
    );
    let json = config.to_json().unwrap();
    assert_eq!(
        ChannelConfig::from_json(ChannelType::Cliproxyapi, 2, &json).unwrap(),
        config
    );
    assert!(ChannelConfig::from_json(ChannelType::Cliproxyapi, 1, &json).is_err());
}

#[test]
fn deployment_root_semantics_are_cleared_across_channel_type_switches() {
    let cli = ChannelConfig::Cliproxyapi(DeploymentRootConfig {
        base_url: "https://gateway.example/reverse/cli".to_string(),
        use_proxy: true,
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::Cliproxyapi),
    });
    let proposed =
        ChannelConfig::Siliconflow(KnownApiRootConfig::for_channel(ChannelType::Siliconflow));
    let preview = cli.plan_type_switch_to(proposed).unwrap();
    assert_eq!(preview.cleared_fields, vec![ClearedChannelField::BaseUrl]);
    assert_eq!(preview.config.explicit_base_url(), None);

    let known = ChannelConfig::Siliconflow(KnownApiRootConfig {
        base_url_override: Some("https://api.example/v1".to_string()),
        use_proxy: false,
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::Siliconflow),
    });
    let proposed = ChannelConfig::Cliproxyapi(DeploymentRootConfig {
        base_url: "https://gateway.example/cli".to_string(),
        use_proxy: false,
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::Cliproxyapi),
    });
    let preview = known.plan_type_switch_to(proposed).unwrap();
    assert_eq!(preview.cleared_fields, vec![ClearedChannelField::BaseUrl]);
    assert_eq!(
        preview.config.explicit_base_url(),
        Some("https://gateway.example/cli")
    );
}

#[test]
fn r104_r107_new_channels_declare_exact_apis_auth_endpoints_and_priorities() {
    use ChannelApiAuth as A;
    use ChannelApiId as I;
    use ChannelEndpoint as E;
    use ChannelType as C;

    assert_eq!(C::Openrouter.as_str(), "OPENROUTER");
    assert_eq!(C::OpencodeZen.as_str(), "OPENCODE_ZEN");
    assert_eq!(
        C::Openrouter.definition().default_base_url,
        Some("https://openrouter.ai/api/v1")
    );
    assert_eq!(
        C::OpencodeZen.definition().default_base_url,
        Some("https://opencode.ai/zen/v1")
    );
    for channel in [C::Openrouter, C::OpencodeZen] {
        let definition = channel.definition();
        assert_eq!(definition.rules_version, CHANNEL_RULES_VERSION);
        assert_eq!(definition.credential_form, ChannelCredentialForm::ApiKey);
        assert_eq!(definition.config_shape, ChannelConfigShape::KnownApiRoot);
        assert!(definition.allows_base_url_override);
        definition.validate().unwrap();
    }
    assert_eq!(
        C::Openrouter.definition().options_shape,
        ChannelOptionsShape::OpenrouterParameterSupport
    );
    assert_eq!(
        C::OpencodeZen.definition().options_shape,
        ChannelOptionsShape::None
    );
    for channel in C::ALL {
        let expected = if channel == C::Openrouter {
            ChannelOptionsShape::OpenrouterParameterSupport
        } else if channel == C::OpencodeGo {
            ChannelOptionsShape::OpencodeGoFixedSession
        } else {
            ChannelOptionsShape::None
        };
        assert_eq!(channel.definition().options_shape, expected, "{channel:?}");
    }

    assert_eq!(
        C::Openrouter.generation_api_priority(),
        &[I::ChatCompletions, I::Responses, I::Messages]
    );
    assert_eq!(
        C::OpencodeZen.generation_api_priority(),
        &[
            I::ChatCompletions,
            I::Responses,
            I::Messages,
            I::GenerateContent
        ]
    );

    let openrouter = C::Openrouter.definition();
    assert_eq!(
        openrouter.api(I::ChatCompletions).unwrap().request_contract,
        ApiRequestContractId::ChatCompletions
    );
    assert_eq!(
        openrouter
            .api(I::ImagesGenerations)
            .unwrap()
            .request_contract,
        ApiRequestContractId::OpenrouterImages
    );
    assert_eq!(
        openrouter.api(I::ImagesGenerations).unwrap().endpoint,
        E::OpenrouterImages
    );
    assert_eq!(
        openrouter
            .api(I::ImagesGenerations)
            .unwrap()
            .response_adapter,
        ChannelResponseAdapter::OpenrouterImages
    );
    assert!(
        openrouter
            .api(I::ImagesGenerations)
            .unwrap()
            .supports_streaming
    );
    assert_eq!(
        openrouter.api(I::Embeddings).unwrap().request_contract,
        ApiRequestContractId::OpenaiEmbeddings
    );
    assert_eq!(
        openrouter.api(I::Rerank).unwrap().request_contract,
        ApiRequestContractId::CompatibleRerank
    );
    // Every OpenRouter entry, including Messages, uses the platform Bearer key.
    for api in openrouter.apis {
        assert_eq!(api.auth, A::BearerApiKey, "{:?}", api.id);
    }
    // One internal Images API serves both operations without an /images/edits route.
    assert_eq!(
        openrouter
            .api(I::ImagesGenerations)
            .unwrap()
            .implemented_operations(),
        &[
            RequestOperation::ImageGeneration,
            RequestOperation::ImageEdit
        ]
    );

    let zen = C::OpencodeZen.definition();
    assert_eq!(
        zen.api(I::Messages).unwrap().endpoint,
        E::Messages,
        "the shared Messages path is used, not a Zen-specific prefix"
    );
    assert_eq!(zen.api(I::ChatCompletions).unwrap().auth, A::BearerApiKey);
    assert_eq!(zen.api(I::Responses).unwrap().auth, A::BearerApiKey);
    assert_eq!(zen.api(I::Messages).unwrap().auth, A::AnthropicApiKey);
    assert_eq!(zen.api(I::GenerateContent).unwrap().auth, A::GeminiApiKey);
    assert_eq!(
        zen.api(I::GenerateContent).unwrap().endpoint,
        E::GeminiGenerateContent
    );
    assert_eq!(
        zen.api(I::GenerateContent).unwrap().request_contract,
        ApiRequestContractId::GeminiGenerateContent
    );
    for api in zen.apis {
        assert!(api.implements_operation(RequestOperation::Conversation));
    }
}

#[test]
fn r104_r107_openrouter_options_normalize_absent_preserve_false_and_reject_bad_shapes() {
    use ChannelType as C;
    type Error = ChannelConfigError;

    // `options` and the flag inside it are normalized to true when absent.
    let minimal = r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}"#;
    let config =
        ChannelConfig::from_json(C::Openrouter, CHANNEL_CONFIG_STRUCTURE_VERSION, minimal).unwrap();
    let ChannelConfig::Openrouter(parsed) = &config else {
        panic!("OpenRouter parses into its own variant");
    };
    assert!(parsed.options.enforce_parameter_support);
    assert_eq!(
        parsed.options,
        OpenRouterOptions {
            enforce_parameter_support: true
        }
    );
    let normalized = config.to_json().unwrap();
    assert!(
        normalized.contains(r#""options":{"enforce_parameter_support":true}"#),
        "the normalized JSON writes the full boolean: {normalized}"
    );
    assert!(
        normalized.contains(r#""options":{"enforce_parameter_support":true}"#)
            && !normalized.contains(r#""options":null"#)
            && !normalized.contains(r#""enforce_parameter_support":null"#),
        "a missing value is normalized, never persisted as null"
    );

    let empty_options = r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":{}}"#;
    assert_eq!(
        ChannelConfig::from_json(
            C::Openrouter,
            CHANNEL_CONFIG_STRUCTURE_VERSION,
            empty_options
        )
        .unwrap(),
        config
    );

    // An explicit false survives every round trip.
    let disabled = r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":{"enforce_parameter_support":false}}"#;
    let disabled_config =
        ChannelConfig::from_json(C::Openrouter, CHANNEL_CONFIG_STRUCTURE_VERSION, disabled)
            .unwrap();
    assert!(
        disabled_config
            .to_json()
            .unwrap()
            .contains(r#""enforce_parameter_support":false"#)
    );
    assert_eq!(
        ChannelConfig::from_json(
            C::Openrouter,
            CHANNEL_CONFIG_STRUCTURE_VERSION,
            &disabled_config.to_json().unwrap()
        )
        .unwrap(),
        disabled_config
    );
    assert_ne!(disabled_config, config);

    for invalid in [
        // null is not a missing value.
        r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":{"enforce_parameter_support":null}}"#,
        r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":null}"#,
        // wrong types
        r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":{"enforce_parameter_support":"true"}}"#,
        r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":{"enforce_parameter_support":1}}"#,
        // unknown option or unknown sibling field
        r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":{"future_option":true}}"#,
        r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":{"enforce_parameter_support":true,"extra":1}}"#,
        // a retired/unknown top-level field is still refused
        r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"extra_config":{}}"#,
    ] {
        assert_eq!(
            ChannelConfig::from_json(C::Openrouter, CHANNEL_CONFIG_STRUCTURE_VERSION, invalid),
            Err(Error::InvalidFields),
            "{invalid}"
        );
    }
}

#[test]
fn r104_r107_options_never_apply_to_another_channel_and_config_v1_is_refused() {
    use ChannelType as C;
    type Error = ChannelConfigError;

    // Zen has no option package, so carrying the OpenRouter option is a
    // rejected unknown field rather than a silently ignored one.
    let zen_with_option = r#"{"base_url_override":null,"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]},"options":{"enforce_parameter_support":true}}"#;
    assert_eq!(
        ChannelConfig::from_json(
            C::OpencodeZen,
            CHANNEL_CONFIG_STRUCTURE_VERSION,
            zen_with_option
        ),
        Err(Error::InvalidFields)
    );
    let v1 = r#"{"base_url_override":null,"use_proxy":false}"#;
    for channel in C::ALL {
        let current = ChannelConfig::from_json(
            channel,
            CHANNEL_CONFIG_STRUCTURE_VERSION,
            &default_config_json(channel),
        );
        assert!(current.is_ok(), "{channel:?} must accept Config V2");
        let config = current.unwrap();
        assert_eq!(config.channel_type(), channel);
        assert_eq!(
            ChannelConfig::from_json(
                channel,
                CHANNEL_CONFIG_STRUCTURE_VERSION,
                &config.to_json().unwrap()
            )
            .unwrap(),
            config,
            "{channel:?} Config V2 must round trip"
        );
        if matches!(channel, C::Openrouter | C::OpencodeZen | C::Cliproxyapi) {
            assert_eq!(
                ChannelConfig::from_json(channel, 1, v1),
                Err(Error::UnsupportedVersion),
                "{channel:?} has no Config V1 shape"
            );
        }
    }
    // V1 remains readable for exactly the channels that had a V1 shape.
    for channel in [C::Openai, C::Anthropic, C::Gemini] {
        let legacy = ChannelConfig::from_json(channel, 1, v1).unwrap();
        assert_eq!(
            legacy.generation_api_policy(),
            &GenerationApiPolicy::initial(channel)
        );
    }
    for channel in [C::OpenaiCompatible, C::GeminiCompatible] {
        let legacy = ChannelConfig::from_json(
            channel,
            1,
            r#"{"base_url":"https://compatible.example/v1","use_proxy":false}"#,
        )
        .unwrap();
        assert_eq!(
            legacy.explicit_base_url(),
            Some("https://compatible.example/v1")
        );
        assert_eq!(
            legacy.generation_api_policy(),
            &GenerationApiPolicy::initial(channel)
        );
        // The V1 body has no policy field, so a V2 read of it is still refused.
        assert_eq!(
            ChannelConfig::from_json(
                channel,
                CHANNEL_CONFIG_STRUCTURE_VERSION,
                r#"{"base_url":"https://compatible.example/v1","use_proxy":false}"#
            ),
            Err(Error::InvalidFields)
        );
    }
    for channel in [C::Deepseek, C::Clinepass, C::Siliconflow] {
        assert_eq!(
            ChannelConfig::from_json(channel, 1, v1),
            Err(Error::UnsupportedVersion),
            "{channel:?} was introduced after Config V1"
        );
    }
}

/// The smallest legal Config V2 body for a channel, used to prove that every
/// declared channel can round trip its own JSON without another channel's shape.
fn default_config_json(channel: ChannelType) -> String {
    let known = || KnownApiRootConfig::for_channel(channel);
    let config = match channel {
        ChannelType::Openai => ChannelConfig::Openai(known()),
        ChannelType::Anthropic => ChannelConfig::Anthropic(known()),
        ChannelType::Gemini => ChannelConfig::Gemini(known()),
        ChannelType::Deepseek => ChannelConfig::Deepseek(known()),
        ChannelType::Clinepass => ChannelConfig::Clinepass(known()),
        ChannelType::Siliconflow => ChannelConfig::Siliconflow(known()),
        ChannelType::OpencodeZen => ChannelConfig::OpencodeZen(known()),
        ChannelType::Xai => ChannelConfig::Xai(known()),
        ChannelType::CommandCode => ChannelConfig::CommandCode(known()),
        ChannelType::OpencodeGo => {
            ChannelConfig::OpencodeGo(OpencodeGoChannelConfig::for_channel())
        }
        ChannelType::NewApi => ChannelConfig::NewApi(DeploymentRootConfig {
            base_url: "https://gateway.example/new-api".to_string(),
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(channel),
        }),
        ChannelType::Openrouter => {
            ChannelConfig::Openrouter(OpenrouterChannelConfig::for_channel())
        }
        ChannelType::VertexAi => ChannelConfig::VertexAi(VertexChannelConfig {
            project: "project-1".to_string(),
            location: "us-central1".to_string(),
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(channel),
        }),
        ChannelType::OpenaiCompatible => ChannelConfig::OpenaiCompatible(compatible(channel)),
        ChannelType::ResponsesCompatible => ChannelConfig::ResponsesCompatible(compatible(channel)),
        ChannelType::AnthropicCompatible => ChannelConfig::AnthropicCompatible(compatible(channel)),
        ChannelType::GeminiCompatible => ChannelConfig::GeminiCompatible(compatible(channel)),
        ChannelType::Cliproxyapi => ChannelConfig::Cliproxyapi(DeploymentRootConfig {
            base_url: "https://gateway.example/cli".to_string(),
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(channel),
        }),
    };
    config.to_json().unwrap()
}

fn compatible(channel: ChannelType) -> CompatibleApiRootConfig {
    CompatibleApiRootConfig {
        base_url: "https://compatible.example/v1".to_string(),
        use_proxy: false,
        generation_api_policy: GenerationApiPolicy::initial(channel),
    }
}

#[test]
fn r104_r107_generation_policy_rejects_disabled_default_all_disabled_and_utility_mix() {
    use ChannelApiId as I;
    use ChannelType as C;
    use GenerationApiPolicyError as E;

    assert!(matches!(
        GenerationApiPolicy::try_new(C::Openrouter, I::ChatCompletions, [I::ChatCompletions]),
        Err(E::DefaultDisabled { .. })
    ));
    assert!(matches!(
        GenerationApiPolicy::try_new(C::Openrouter, I::ChatCompletions, [I::Embeddings]),
        Err(E::UtilityApi { .. })
    ));
    assert!(matches!(
        GenerationApiPolicy::try_new(C::Openrouter, I::ImagesGenerations, []),
        Err(E::UtilityApi { .. })
    ));
    assert!(matches!(
        GenerationApiPolicy::try_new(C::OpencodeZen, I::Embeddings, []),
        Err(E::UnknownApi { .. })
    ));
    let all_openrouter: GenerationApiPolicy = serde_json::from_str(
        r#"{"default_api":"chat_completions","disabled_apis":["chat_completions","responses","messages"]}"#,
    )
    .unwrap();
    assert!(
        all_openrouter
            .issues_for(C::Openrouter)
            .contains(&E::AllDisabled)
    );
    assert!(all_openrouter.validate_for(C::Openrouter).is_err());
    let all_zen: GenerationApiPolicy = serde_json::from_str(
        r#"{"default_api":"chat_completions","disabled_apis":["chat_completions","responses","messages","generate_content"]}"#,
    )
    .unwrap();
    assert!(all_zen.issues_for(C::OpencodeZen).contains(&E::AllDisabled));
    // A Zen-only entry is not an OpenRouter entry.
    assert!(matches!(
        GenerationApiPolicy::try_new(C::Openrouter, I::GenerateContent, []),
        Err(E::UnknownApi { .. })
    ));
    // Utility APIs never participate in the initial policy of either channel.
    for channel in [C::Openrouter, C::OpencodeZen] {
        let policy = GenerationApiPolicy::initial(channel);
        assert_eq!(
            policy.default_api(),
            channel.generation_api_priority()[0],
            "{channel:?}"
        );
        assert!(policy.disabled_apis().is_empty());
        assert!(!policy.is_enabled(channel, I::ImagesGenerations));
        assert!(!policy.is_enabled(channel, I::Embeddings));
        assert!(!policy.is_enabled(channel, I::Rerank));
        assert!(policy.is_enabled(channel, I::ChatCompletions));
    }
}

#[test]
fn r104_r107_type_switch_never_carries_another_channels_options_or_unknown_apis() {
    use ChannelApiId as I;
    use ChannelType as C;

    let mut openrouter = OpenrouterChannelConfig::for_channel();
    openrouter.options.enforce_parameter_support = false;
    openrouter.base_url_override = Some("https://gateway.example/or".to_string());
    openrouter.use_proxy = true;
    openrouter.generation_api_policy =
        GenerationApiPolicy::try_new(C::Openrouter, I::Responses, [I::Messages]).unwrap();
    let source = ChannelConfig::Openrouter(openrouter);

    let preview = source.plan_type_switch(C::OpencodeZen, None).unwrap();
    let ChannelConfig::OpencodeZen(zen) = &preview.config else {
        panic!("switch target keeps its own shape");
    };
    assert_eq!(
        zen.base_url_override.as_deref(),
        Some("https://gateway.example/or")
    );
    assert!(zen.use_proxy);
    // Chat/Responses/Messages survive by request contract; the Zen-only Gemini
    // entry is enabled by the destination default, never invented from source.
    assert_eq!(
        preview.generation_policy_switch.policy.default_api(),
        I::Responses
    );
    assert!(
        preview
            .generation_policy_switch
            .policy
            .disabled_apis()
            .contains(&I::Messages)
    );
    assert!(
        preview
            .generation_policy_switch
            .policy
            .is_enabled(C::OpencodeZen, I::GenerateContent)
    );

    // Switching back produces the channel's own default option again: the
    // OpenRouter option set is never inherited from a different type.
    let back = preview
        .config
        .plan_type_switch(C::Openrouter, None)
        .unwrap();
    let ChannelConfig::Openrouter(round_trip) = &back.config else {
        panic!("switch target keeps its own shape");
    };
    assert!(
        round_trip.options.enforce_parameter_support,
        "a switch into OpenRouter starts from the code-owned default"
    );

    // A same-channel preview keeps the administrator's explicit option.
    let same = source.plan_type_switch_to(source.clone()).unwrap();
    let ChannelConfig::Openrouter(kept) = &same.config else {
        panic!("same channel keeps its shape");
    };
    assert!(!kept.options.enforce_parameter_support);
    assert!(same.cleared_fields.is_empty());
}

#[test]
fn r104_r107_config_json_budget_is_unchanged_and_sized_bound() {
    assert_eq!(MAX_CHANNEL_CONFIG_JSON_BYTES, 8_192);
    assert_eq!(CHANNEL_CONFIG_STRUCTURE_VERSION, 2);
    let mut config = OpenrouterChannelConfig::for_channel();
    // A maximal legal root still fits the unchanged budget.
    config.base_url_override = Some(format!("https://gateway.example/{}", "a".repeat(2_000)));
    let json = ChannelConfig::Openrouter(config.clone()).to_json().unwrap();
    assert!(json.len() <= MAX_CHANNEL_CONFIG_JSON_BYTES);
    assert_eq!(
        ChannelConfig::from_json(
            ChannelType::Openrouter,
            CHANNEL_CONFIG_STRUCTURE_VERSION,
            &json
        )
        .unwrap(),
        ChannelConfig::Openrouter(config)
    );

    let oversized = format!(
        r#"{{"base_url_override":"https://gateway.example/{}","use_proxy":false,"generation_api_policy":{{"default_api":"chat_completions","disabled_apis":[]}}}}"#,
        "a".repeat(MAX_CHANNEL_CONFIG_JSON_BYTES)
    );
    assert_eq!(
        ChannelConfig::from_json(
            ChannelType::Openrouter,
            CHANNEL_CONFIG_STRUCTURE_VERSION,
            &oversized
        ),
        Err(ChannelConfigError::TooLarge)
    );
}

#[test]
fn r105_r109_channels_have_exact_operation_stream_and_patch_contracts() {
    use ChannelApiId as I;
    use ChannelType as C;
    use RequestOperation as O;
    let xai = C::Xai.definition();
    assert_eq!(xai.rules_version, ChannelRulesVersion(7));
    assert_eq!(xai.default_base_url, Some("https://api.x.ai/v1"));
    assert_eq!(xai.config_shape, ChannelConfigShape::KnownApiRoot);
    assert_eq!(xai.options_shape, ChannelOptionsShape::None);
    assert_eq!(
        xai.generation_api_priority,
        &[I::Responses, I::ChatCompletions]
    );
    assert_eq!(xai.apis.len(), 4);
    for (id, operation, stream, contract) in [
        (
            I::Responses,
            O::Conversation,
            true,
            ApiRequestContractId::Responses,
        ),
        (
            I::ChatCompletions,
            O::Conversation,
            true,
            ApiRequestContractId::ChatCompletions,
        ),
        (
            I::ImagesGenerations,
            O::ImageGeneration,
            false,
            ApiRequestContractId::XaiImagesGenerations,
        ),
        (
            I::ImagesEdits,
            O::ImageEdit,
            false,
            ApiRequestContractId::XaiImagesEdits,
        ),
    ] {
        let api = xai.api(id).unwrap();
        assert_eq!(api.operations, &[operation]);
        assert_eq!(api.supports_streaming, stream);
        assert_eq!(api.request_contract, contract);
        assert_eq!(api.auth, ChannelApiAuth::BearerApiKey);
    }
    assert!(!ApiRequestContractId::XaiImagesGenerations.accepts_patch());
    assert!(!ApiRequestContractId::XaiImagesEdits.accepts_patch());
    assert!(ApiRequestContractId::ImagesGenerations.accepts_patch());

    let new_api = C::NewApi.definition();
    assert_eq!(new_api.config_shape, ChannelConfigShape::DeploymentRoot);
    assert_eq!(new_api.default_base_url, None);
    assert_eq!(new_api.options_shape, ChannelOptionsShape::None);
    assert_eq!(new_api.apis.len(), 8);
    assert_eq!(
        new_api.generation_api_priority,
        &[
            I::ChatCompletions,
            I::Responses,
            I::Messages,
            I::GenerateContent
        ]
    );
    for (id, operation, stream) in [
        (I::ChatCompletions, O::Conversation, true),
        (I::Responses, O::Conversation, true),
        (I::Messages, O::Conversation, true),
        (I::GenerateContent, O::Conversation, true),
        (I::ImagesGenerations, O::ImageGeneration, true),
        (I::ImagesEdits, O::ImageEdit, true),
        (I::Embeddings, O::Embedding, false),
        (I::Rerank, O::Rerank, false),
    ] {
        let api = new_api.api(id).unwrap();
        assert_eq!(api.operations, &[operation]);
        assert_eq!(api.supports_streaming, stream);
        assert_eq!(api.auth, ChannelApiAuth::BearerApiKey);
    }
    assert!(!new_api.supports_operation(O::CountTokens));
}

#[test]
fn r105_r109_config_v1_is_refused_and_deployment_switch_preserves_only_compatible_root() {
    use ChannelType as C;
    for channel in [C::Xai, C::NewApi] {
        let json = default_config_json(channel);
        let config =
            ChannelConfig::from_json(channel, CHANNEL_CONFIG_STRUCTURE_VERSION, &json).unwrap();
        assert_eq!(config.to_json().unwrap(), json);
        assert_eq!(
            ChannelConfig::from_json(channel, 1, &json),
            Err(ChannelConfigError::UnsupportedVersion)
        );
        assert_eq!(
            config.validate_version(channel, 1),
            Err(ChannelConfigError::UnsupportedVersion)
        );
    }
    let new_api = ChannelConfig::from_json(C::NewApi, 2, &default_config_json(C::NewApi)).unwrap();
    let cli = new_api.plan_type_switch(C::Cliproxyapi, None).unwrap();
    assert_eq!(
        cli.config.explicit_base_url(),
        Some("https://gateway.example/new-api")
    );
    assert!(cli.cleared_fields.is_empty());
    let xai = new_api.plan_type_switch(C::Xai, None).unwrap();
    assert_eq!(xai.config.explicit_base_url(), None);
    assert_eq!(xai.cleared_fields, vec![ClearedChannelField::BaseUrl]);
    assert_eq!(
        xai.config.plan_type_switch(C::NewApi, None),
        Err(ChannelConfigError::RequiredBaseUrl)
    );
    let malformed = default_config_json(C::NewApi).replace(
        "https://gateway.example/new-api",
        "https://gateway.example/v1",
    );
    assert_eq!(
        ChannelConfig::from_json(C::NewApi, 2, &malformed),
        Err(ChannelConfigError::InvalidDeploymentRoot)
    );
}

#[test]
fn r105_r109_generation_policy_refuses_disabled_defaults_and_all_disabled() {
    use ChannelApiId as I;
    use ChannelType as C;
    for (channel, all_conversation) in [
        (C::Xai, vec![I::Responses, I::ChatCompletions]),
        (
            C::NewApi,
            vec![
                I::ChatCompletions,
                I::Responses,
                I::Messages,
                I::GenerateContent,
            ],
        ),
    ] {
        let initial = GenerationApiPolicy::initial(channel);
        initial.validate_for(channel).unwrap();
        assert!(initial.is_enabled(channel, initial.default_api()));
        assert!(!initial.is_enabled(channel, I::ImagesGenerations));
        let disabled_default =
            GenerationApiPolicy::try_new(channel, initial.default_api(), [initial.default_api()]);
        assert!(matches!(
            disabled_default,
            Err(GenerationApiPolicyError::DefaultDisabled { .. })
        ));
        let all_disabled =
            GenerationApiPolicy::try_new(channel, initial.default_api(), all_conversation);
        assert!(all_disabled.is_err());
        let raw = if channel == C::Xai {
            r#"{"default_api":"responses","disabled_apis":["responses","chat_completions"]}"#
        } else {
            r#"{"default_api":"chat_completions","disabled_apis":["chat_completions","responses","messages","generate_content"]}"#
        };
        let all_disabled: GenerationApiPolicy = serde_json::from_str(raw).unwrap();
        assert!(
            all_disabled
                .issues_for(channel)
                .contains(&GenerationApiPolicyError::AllDisabled)
        );
        assert!(matches!(
            GenerationApiPolicy::try_new(channel, I::ImagesGenerations, []),
            Err(GenerationApiPolicyError::UtilityApi { .. })
        ));
    }
}
