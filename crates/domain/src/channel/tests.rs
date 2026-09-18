use super::*;
use crate::enums::{ModelKind, RequestOperation, UpstreamProtocol};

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
fn eight_stable_channels_have_unique_apis_and_one_generation_default() {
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
            "\"GEMINI_COMPATIBLE\""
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
    ];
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
        assert!(!definition.supports_operation(RequestOperation::ModelsList));
    }
    assert!(serde_json::from_str::<ChannelType>("\"GEMINI_OPENAI\"").is_err());
    assert!(serde_json::from_str::<ChannelType>("\"OLLAMA\"").is_err());
}

#[test]
fn api_names_and_full_initial_operation_matrix_are_frozen() {
    let expected: [(ChannelType, &[(&str, RequestOperation)]); 8] = [
        (
            ChannelType::Openai,
            &[
                ("responses", RequestOperation::Generation),
                ("chat_completions", RequestOperation::Generation),
                ("embeddings", RequestOperation::Embedding),
            ],
        ),
        (
            ChannelType::Anthropic,
            &[("messages", RequestOperation::Generation)],
        ),
        (
            ChannelType::Gemini,
            &[
                ("generate_content", RequestOperation::Generation),
                ("count_tokens", RequestOperation::CountTokens),
                ("openai_chat", RequestOperation::Generation),
                ("openai_embeddings", RequestOperation::Embedding),
            ],
        ),
        (
            ChannelType::VertexAi,
            &[
                ("generate_content", RequestOperation::Generation),
                ("count_tokens", RequestOperation::CountTokens),
            ],
        ),
        (
            ChannelType::OpenaiCompatible,
            &[
                ("chat_completions", RequestOperation::Generation),
                ("embeddings", RequestOperation::Embedding),
                ("rerank", RequestOperation::Rerank),
            ],
        ),
        (
            ChannelType::ResponsesCompatible,
            &[("responses", RequestOperation::Generation)],
        ),
        (
            ChannelType::AnthropicCompatible,
            &[("messages", RequestOperation::Generation)],
        ),
        (
            ChannelType::GeminiCompatible,
            &[
                ("generate_content", RequestOperation::Generation),
                ("count_tokens", RequestOperation::CountTokens),
            ],
        ),
    ];
    for (channel, apis) in expected {
        let actual = channel
            .definition()
            .apis
            .iter()
            .map(|a| {
                (
                    serde_json::to_value(a.id)
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_owned(),
                    a.operation,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            actual,
            apis.iter()
                .map(|(id, op)| (id.to_string(), *op))
                .collect::<Vec<_>>()
        );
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
            operation: RequestOperation::Generation,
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
            operation: RequestOperation::Generation,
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
fn incompatible_models_and_credentials_are_rejected_by_pure_rules() {
    for channel in ChannelType::ALL {
        let definition = channel.definition();
        assert!(
            definition
                .validate_model_operation(ModelKind::Chat, RequestOperation::Generation)
                .is_ok()
        );
        assert!(
            definition
                .validate_model_operation(ModelKind::Embedding, RequestOperation::Generation)
                .is_err()
        );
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
        for (kind, operation) in [
            (ModelKind::Embedding, RequestOperation::Embedding),
            (ModelKind::Rerank, RequestOperation::Rerank),
            (ModelKind::Chat, RequestOperation::CountTokens),
        ] {
            assert_eq!(
                definition.validate_model_operation(kind, operation).is_ok(),
                definition.supports_operation(operation)
            );
        }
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
            ChannelConfig::from_json(channel, 1, &config.to_json().unwrap()).unwrap(),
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
            ChannelConfig::from_json(channel, 1, &config.to_json().unwrap()).unwrap(),
            config
        );
        assert_eq!(
            config.resolved_api_root().unwrap().as_str(),
            "http://localhost:11434/v1"
        );
    }
    assert_eq!(
        ChannelConfig::from_json(ChannelType::Openai, 2, "{}"),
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
        base_url: "https://compatible.example/api/v1".into(),
        use_proxy: true,
    });
    let preview = original
        .plan_type_switch_to(compatible.clone())
        .expect("an explicit compatible API root should satisfy the target contract");
    assert_eq!(preview.config, compatible);
    assert!(preview.cleared_fields.is_empty());

    let vertex = ChannelConfig::VertexAi(VertexChannelConfig {
        project: "project-a".into(),
        location: "global".into(),
        use_proxy: false,
    });
    let back = vertex
        .plan_type_switch_to(ChannelConfig::Anthropic(KnownApiRootConfig::default()))
        .unwrap();
    assert_eq!(
        back.cleared_fields,
        [ClearedChannelField::Project, ClearedChannelField::Location]
    );
}

#[test]
fn vertex_deployment_is_required_fixed_and_cleared_only_on_type_switch() {
    let root = ChannelConfig::Openai(KnownApiRootConfig {
        base_url_override: Some("https://example.test/v1".into()),
        use_proxy: true,
    });
    assert_eq!(
        root.plan_type_switch(ChannelType::VertexAi, None),
        Err(ChannelConfigError::InvalidVertexDeployment)
    );
    let deployment = VertexChannelConfig {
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
            1,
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
