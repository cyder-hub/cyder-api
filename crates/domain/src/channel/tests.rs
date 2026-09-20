use super::*;
use crate::enums::{RequestOperation, UpstreamProtocol};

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
            "\"CLINEPASS\""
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
    ];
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
