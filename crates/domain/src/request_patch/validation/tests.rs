use super::*;

#[test]
fn utility_contract_and_retired_source_dtos_are_rejected() {
    let utility = RequestPatchVariantInput {
        provider_id: 10,
        request_contract: ApiRequestContractId::OpenaiEmbeddings,
        model_id: None,
        suffix: Some("fast".into()),
        enabled: false,
        expose_in_models: false,
        rules: vec![],
    };
    assert!(normalize_variant_input(&utility).is_err());
    assert!(
        serde_json::from_value::<RequestPatchVariantInput>(serde_json::json!({
            "source_id": 10, "model_id": null, "suffix": "fast", "enabled": false,
            "expose_in_models": false, "rules": []
        }))
        .is_err()
    );
}
use crate::channel::ApiRequestContractId;
use serde_json::{Value, json};

fn rule(
    placement: RequestPatchPlacement,
    target: &str,
    operation: RequestPatchOperation,
    value_json: Option<Value>,
) -> RequestPatchRuleInput {
    RequestPatchRuleInput {
        placement,
        target: target.to_string(),
        operation,
        value_json: value_json.map(Some),
        description: None,
    }
}

#[test]
fn suffix_accepts_free_form_lowercase_tokens_without_prefix() {
    assert_eq!(
        normalize_suffix(Some("tool-use-v2")).expect("suffix should normalize"),
        Some("tool-use-v2".to_string())
    );
}

#[test]
fn suffix_rejects_invalid_tokens() {
    for suffix in [
        "",
        "-high",
        "high-",
        "high--fast",
        "High",
        "tool_use",
        "a.b",
    ] {
        assert!(
            normalize_suffix(Some(suffix)).is_err(),
            "{suffix} should be rejected"
        );
    }
}

#[test]
fn header_targets_are_normalized_and_reserved_targets_are_rejected() {
    assert_eq!(
        normalize_target(RequestPatchPlacement::Header, "X-Test").expect("header should normalize"),
        "x-test"
    );
    assert!(validate_reserved_target(RequestPatchPlacement::Header, "host").is_err());
    assert!(validate_reserved_target(RequestPatchPlacement::Header, "x-request-id").is_err());
    assert!(validate_reserved_target(RequestPatchPlacement::Header, "anthropic-version").is_err());
    assert!(validate_reserved_target(RequestPatchPlacement::Header, "anthropic-beta").is_ok());
}

#[test]
fn unsupported_observability_headers_are_reserved_for_every_operation_and_case() {
    for header in UNSUPPORTED_OBSERVABILITY_HEADERS {
        assert!(is_unsupported_observability_header(header));
        assert!(is_unsupported_observability_header(
            &header.to_ascii_uppercase()
        ));

        for operation in [RequestPatchOperation::Set, RequestPatchOperation::Remove] {
            for target in [header.to_string(), header.to_ascii_uppercase()] {
                let value = (operation == RequestPatchOperation::Set).then(|| json!("blocked"));
                let error = normalize_rules(&[rule(
                    RequestPatchPlacement::Header,
                    &target,
                    operation,
                    value,
                )])
                .expect_err("unsupported observability header must be reserved");
                assert!(
                    matches!(error, RequestPatchValidationError::ParamInvalid(Some(ref message))
                    if message == &format!(
                        "HEADER target '{header}' is reserved and cannot be modified"
                    )),
                    "{operation:?} {target}: {error}"
                );
            }
        }
    }

    for allowed in ["x-traceparent", "tracestate-extra", "baggage-item"] {
        assert!(!is_unsupported_observability_header(allowed));
        assert!(
            normalize_rules(&[rule(
                RequestPatchPlacement::Header,
                allowed,
                RequestPatchOperation::Set,
                Some(json!("allowed")),
            )])
            .is_ok(),
            "similar header {allowed} must remain allowed"
        );
    }
}

#[test]
fn unsupported_observability_header_makes_a_rule_batch_fail_closed() {
    let rules = vec![
        rule(
            RequestPatchPlacement::Header,
            "x-feature",
            RequestPatchOperation::Set,
            Some(json!("allowed")),
        ),
        rule(
            RequestPatchPlacement::Header,
            "TrAcEpArEnT",
            RequestPatchOperation::Remove,
            None,
        ),
    ];

    assert!(normalize_rules(&rules).is_err());
}

#[test]
fn rule_input_rejects_duplicate_and_body_ancestor_targets() {
    let duplicate = vec![
        rule(
            RequestPatchPlacement::Header,
            "X-Test",
            RequestPatchOperation::Set,
            Some(json!(true)),
        ),
        rule(
            RequestPatchPlacement::Header,
            "x-test",
            RequestPatchOperation::Set,
            Some(json!(false)),
        ),
    ];
    assert!(normalize_rules(&duplicate).is_err());

    let body_conflict = vec![
        rule(
            RequestPatchPlacement::Body,
            "/generation_config",
            RequestPatchOperation::Set,
            Some(json!({"temperature": 1})),
        ),
        rule(
            RequestPatchPlacement::Body,
            "/generation_config/temperature",
            RequestPatchOperation::Set,
            Some(json!(1)),
        ),
    ];
    assert!(normalize_rules(&body_conflict).is_err());
}

#[test]
fn reserved_targets_are_always_rejected_without_confirmation_override() {
    for (placement, target) in [
        (RequestPatchPlacement::Header, "authorization"),
        (RequestPatchPlacement::Header, "proxy-authorization"),
        (RequestPatchPlacement::Header, "api-key"),
        (RequestPatchPlacement::Header, "x-api-key"),
        (RequestPatchPlacement::Header, "x-goog-api-key"),
        (RequestPatchPlacement::Header, "anthropic-version"),
        (RequestPatchPlacement::Header, "cookie"),
        (RequestPatchPlacement::Header, "openai-request-id"),
        (RequestPatchPlacement::Query, "key"),
        (RequestPatchPlacement::Query, "Key"),
        (RequestPatchPlacement::Query, "alt"),
        (RequestPatchPlacement::Query, "ALT"),
        (RequestPatchPlacement::Body, "/model"),
        (RequestPatchPlacement::Body, "/stream"),
        (RequestPatchPlacement::Body, "/stream_options"),
        (RequestPatchPlacement::Body, "/stream_options/include_usage"),
        (
            RequestPatchPlacement::Body,
            "/generationConfig/candidateCount",
        ),
        (RequestPatchPlacement::Body, "/generationConfig"),
    ] {
        let rules = vec![rule(
            placement,
            target,
            RequestPatchOperation::Set,
            Some(json!("forbidden")),
        )];
        assert!(normalize_rules(&rules).is_err(), "{placement:?} {target}");
    }

    assert!(
        normalize_rules(&[rule(
            RequestPatchPlacement::Body,
            "/messages/0/content",
            RequestPatchOperation::Set,
            Some(json!("allowed")),
        )])
        .is_ok()
    );
}

#[test]
fn responses_stateless_body_targets_and_descendants_are_reserved_for_all_operations() {
    for operation in [RequestPatchOperation::Set, RequestPatchOperation::Remove] {
        for target in [
            "/store",
            "/store/enabled",
            "/previous_response_id",
            "/previous_response_id/value",
            "/conversation",
            "/conversation/id",
            "/background",
            "/background/enabled",
        ] {
            let value = (operation == RequestPatchOperation::Set).then(|| json!(true));
            assert!(
                normalize_rules(&[rule(RequestPatchPlacement::Body, target, operation, value,)])
                    .is_err(),
                "{operation:?} {target}"
            );
        }
    }
}

#[test]
fn operation_value_contract_is_strict() {
    assert!(
        normalize_rules(&[rule(
            RequestPatchPlacement::Header,
            "x-test",
            RequestPatchOperation::Remove,
            Some(json!("not-allowed")),
        )])
        .is_err()
    );
    assert!(
        normalize_rules(&[rule(
            RequestPatchPlacement::Header,
            "x-test",
            RequestPatchOperation::Set,
            Some(json!({"object": true})),
        )])
        .is_err()
    );
    assert!(
        normalize_rules(&[rule(
            RequestPatchPlacement::Body,
            "/metadata/tag",
            RequestPatchOperation::Set,
            Some(Value::Null),
        )])
        .is_ok()
    );
}

#[test]
fn rule_input_deserialization_preserves_explicit_json_null_for_set() {
    let explicit_null = serde_json::from_value::<RequestPatchRuleInput>(json!({
        "placement": "BODY",
        "target": "/metadata/tag",
        "operation": "SET",
        "value_json": null,
        "description": null
    }))
    .expect("explicit JSON null should deserialize");
    assert_eq!(explicit_null.value_json, Some(None));
    let normalized = normalize_rules(&[explicit_null])
        .expect("explicit JSON null must satisfy the SET value contract");
    assert_eq!(normalized[0].value_json.as_deref(), Some("null"));

    let missing = serde_json::from_value::<RequestPatchRuleInput>(json!({
        "placement": "BODY",
        "target": "/metadata/tag",
        "operation": "SET",
        "description": null
    }))
    .expect("missing value_json should deserialize for domain validation");
    assert_eq!(missing.value_json, None);
    assert!(normalize_rules(&[missing]).is_err());
}

#[test]
fn variant_shape_requires_rules_for_base_and_source_suffix() {
    let base = RequestPatchVariantInput {
        provider_id: 1,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id: None,
        suffix: None,
        enabled: true,
        expose_in_models: false,
        rules: Vec::new(),
    };
    assert!(validate_variant_shape(&base, &None, &[]).is_err());

    let source_suffix = RequestPatchVariantInput {
        suffix: Some("tools".to_string()),
        ..base.clone()
    };
    assert!(validate_variant_shape(&source_suffix, &source_suffix.suffix, &[]).is_err());

    let tombstone = RequestPatchVariantInput {
        model_id: Some(2),
        enabled: false,
        ..source_suffix
    };
    assert!(validate_variant_shape(&tombstone, &tombstone.suffix, &[]).is_ok());
}

fn nested_array(depth: usize) -> Value {
    (0..depth).fold(json!(true), |value, _| Value::Array(vec![value]))
}

#[test]
fn rule_count_target_and_description_limits_are_exact() {
    let rules = (0..MAX_REQUEST_PATCH_RULES)
        .map(|index| {
            rule(
                RequestPatchPlacement::Body,
                &format!("/metadata/field-{index}"),
                RequestPatchOperation::Set,
                Some(json!(true)),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        normalize_rules(&rules).unwrap().len(),
        MAX_REQUEST_PATCH_RULES
    );

    let mut too_many = rules;
    too_many.push(rule(
        RequestPatchPlacement::Body,
        "/metadata/overflow",
        RequestPatchOperation::Set,
        Some(json!(true)),
    ));
    assert!(normalize_rules(&too_many).is_err());

    let exact_target = format!("/{}", "x".repeat(MAX_REQUEST_PATCH_TARGET_BYTES - 1));
    assert_eq!(
        normalize_target(RequestPatchPlacement::Body, &exact_target)
            .unwrap()
            .len(),
        MAX_REQUEST_PATCH_TARGET_BYTES
    );
    assert!(
        normalize_target(
            RequestPatchPlacement::Body,
            &format!("/{}", "x".repeat(MAX_REQUEST_PATCH_TARGET_BYTES)),
        )
        .is_err()
    );

    let mut exact_description = rule(
        RequestPatchPlacement::Body,
        "/metadata/description",
        RequestPatchOperation::Set,
        Some(json!(true)),
    );
    exact_description.description = Some("界".repeat(MAX_REQUEST_PATCH_DESCRIPTION_CHARS));
    assert!(normalize_rules(&[exact_description.clone()]).is_ok());
    exact_description.description = Some("界".repeat(MAX_REQUEST_PATCH_DESCRIPTION_CHARS + 1));
    assert!(normalize_rules(&[exact_description]).is_err());
}

#[test]
fn set_value_byte_depth_and_integer_limits_are_exact() {
    let below = "x".repeat(MAX_REQUEST_PATCH_VALUE_BYTES - 3);
    let exact = "x".repeat(MAX_REQUEST_PATCH_VALUE_BYTES - 2);
    let above = "x".repeat(MAX_REQUEST_PATCH_VALUE_BYTES - 1);
    for value in [below, exact.clone()] {
        assert!(
            normalize_rules(&[rule(
                RequestPatchPlacement::Body,
                "/metadata/value",
                RequestPatchOperation::Set,
                Some(Value::String(value)),
            )])
            .is_ok()
        );
    }
    assert_eq!(
        normalize_rules(&[rule(
            RequestPatchPlacement::Body,
            "/metadata/value",
            RequestPatchOperation::Set,
            Some(Value::String(exact)),
        )])
        .unwrap()[0]
            .value_json
            .as_ref()
            .unwrap()
            .len(),
        MAX_REQUEST_PATCH_VALUE_BYTES
    );
    assert!(
        normalize_rules(&[rule(
            RequestPatchPlacement::Body,
            "/metadata/value",
            RequestPatchOperation::Set,
            Some(Value::String(above)),
        )])
        .is_err()
    );

    assert!(
        normalize_rules(&[rule(
            RequestPatchPlacement::Body,
            "/metadata/depth",
            RequestPatchOperation::Set,
            Some(nested_array(MAX_REQUEST_PATCH_JSON_DEPTH)),
        )])
        .is_ok()
    );
    assert!(
        normalize_rules(&[rule(
            RequestPatchPlacement::Body,
            "/metadata/depth",
            RequestPatchOperation::Set,
            Some(nested_array(MAX_REQUEST_PATCH_JSON_DEPTH + 1)),
        )])
        .is_err()
    );

    let normalized = normalize_rules(&[
        rule(
            RequestPatchPlacement::Body,
            "/metadata/i64",
            RequestPatchOperation::Set,
            Some(json!(i64::MIN)),
        ),
        rule(
            RequestPatchPlacement::Body,
            "/metadata/u64",
            RequestPatchOperation::Set,
            Some(json!(u64::MAX)),
        ),
    ])
    .unwrap();
    assert_eq!(
        normalized[0].value_json.as_deref(),
        Some("-9223372036854775808")
    );
    assert_eq!(
        normalized[1].value_json.as_deref(),
        Some("18446744073709551615")
    );

    let lossy_integer = serde_json::Number::from_f64(9_007_199_254_740_992.0).unwrap();
    assert!(
        normalize_rules(&[rule(
            RequestPatchPlacement::Body,
            "/metadata/lossy",
            RequestPatchOperation::Set,
            Some(Value::Number(lossy_integer)),
        )])
        .is_err()
    );
}

#[test]
fn set_value_byte_limit_counts_utf8_and_json_escaping() {
    let content_bytes = MAX_REQUEST_PATCH_VALUE_BYTES - 2;
    let mut utf8 = "界".repeat(content_bytes / 3);
    utf8.push_str(&"x".repeat(content_bytes % 3));
    let escaped = "\n".repeat(content_bytes / 2);

    for value in [utf8, escaped] {
        let normalized = normalize_rules(&[rule(
            RequestPatchPlacement::Body,
            "/metadata/encoded",
            RequestPatchOperation::Set,
            Some(Value::String(value)),
        )])
        .unwrap();
        assert_eq!(
            normalized[0].value_json.as_ref().unwrap().len(),
            MAX_REQUEST_PATCH_VALUE_BYTES
        );
    }
}

#[test]
fn contract_protection_distinguishes_images_background_and_responses_background() {
    let responses = RequestPatchProtectionContext {
        request_contract: ApiRequestContractId::Responses,

        multipart: false,
    };
    let images = RequestPatchProtectionContext {
        request_contract: ApiRequestContractId::ImagesGenerations,

        multipart: false,
    };
    assert!(
        validate_reserved_target_for_context(responses, RequestPatchPlacement::Body, "/background")
            .is_err()
    );
    assert!(
        validate_reserved_target_for_context(images, RequestPatchPlacement::Body, "/background")
            .is_ok()
    );
    for target in ["/tools", "/tools/0", "/tools/0/model"] {
        assert!(
            validate_reserved_target_for_context(responses, RequestPatchPlacement::Body, target)
                .is_err()
        );
    }
    let multipart = RequestPatchProtectionContext {
        multipart: true,
        ..images
    };
    for target in ["/image", "/image/0", "/mask", "/boundary"] {
        assert!(
            validate_reserved_target_for_context(multipart, RequestPatchPlacement::Body, target)
                .is_err()
        );
    }
}

#[test]
fn semantic_projection_detects_parent_replacement_removal_and_reordering() {
    let before = json!({
        "model": "public-main",
        "stream": false,
        "tools": [
            {"type":"image_generation", "model":"public-tool-a"},
            {"type":"function", "name":"lookup"},
            {"type":"image_generation", "model":"public-tool-b"}
        ]
    });
    assert!(validate_semantic_identity_unchanged(&before, &before).is_ok());
    for after in [
        json!({"model":"other", "stream":false, "tools":before["tools"]}),
        json!({"model":"public-main", "stream":true, "tools":before["tools"]}),
        json!({"model":"public-main", "stream":false, "tools":[]}),
        json!({"model":"public-main", "stream":false, "tools":[
            {"type":"image_generation", "model":"public-tool-b"},
            {"type":"image_generation", "model":"public-tool-a"}
        ]}),
    ] {
        assert!(validate_semantic_identity_unchanged(&before, &after).is_err());
    }
}

#[test]
fn codec_and_management_background_follow_contract_and_final_body_form() {
    use crate::request_patch::RequestPatchRulesPayload;
    for contract in [
        ApiRequestContractId::ImagesGenerations,
        ApiRequestContractId::ImagesEdits,
        ApiRequestContractId::OpenrouterImages,
        ApiRequestContractId::SiliconflowImages,
        ApiRequestContractId::GeminiGenerateContent,
        ApiRequestContractId::Responses,
    ] {
        let supports = matches!(
            contract,
            ApiRequestContractId::ImagesGenerations
                | ApiRequestContractId::ImagesEdits
                | ApiRequestContractId::OpenrouterImages
        );
        let rules = vec![rule(
            RequestPatchPlacement::Body,
            "/background",
            RequestPatchOperation::Set,
            Some(json!("transparent")),
        )];
        let input = RequestPatchVariantInput {
            provider_id: 1,
            request_contract: contract,
            model_id: None,
            suffix: None,
            enabled: true,
            expose_in_models: false,
            rules: rules.clone(),
        };
        assert_eq!(normalize_variant_input(&input).is_ok(), supports);
        let payload = RequestPatchRulesPayload::from_inputs(contract, &rules);
        assert_eq!(payload.is_ok(), supports);
        if let Ok(payload) = payload {
            assert!(RequestPatchRulesPayload::decode(contract, payload.canonical()).is_ok());
        }
        let context = RequestPatchProtectionContext {
            request_contract: contract,

            multipart: true,
        };
        assert!(normalize_rules_for_context(&rules, context).is_err());
        assert!(
            normalize_rules_for_context(
                &[rule(
                    RequestPatchPlacement::Body,
                    "/ordinary",
                    RequestPatchOperation::Remove,
                    None
                )],
                context
            )
            .is_err()
        );
        assert!(
            normalize_rules_for_context(
                &[rule(
                    RequestPatchPlacement::Header,
                    "x-custom",
                    RequestPatchOperation::Set,
                    Some(json!("accepted"))
                )],
                context
            )
            .is_ok()
        );
    }
    for value in [
        json!(null),
        json!(false),
        json!(""),
        json!("x".repeat(129)),
        json!("new\nline"),
    ] {
        assert!(
            crate::request_patch::RequestPatchRulesPayload::from_inputs(
                ApiRequestContractId::ImagesGenerations,
                &[rule(
                    RequestPatchPlacement::Body,
                    "/background",
                    RequestPatchOperation::Set,
                    Some(value)
                )]
            )
            .is_err()
        );
    }
    assert!(
        crate::request_patch::RequestPatchRulesPayload::from_inputs(
            ApiRequestContractId::ImagesGenerations,
            &[rule(
                RequestPatchPlacement::Body,
                "/background",
                RequestPatchOperation::Set,
                Some(json!("vendor-extension"))
            )]
        )
        .is_ok()
    );
    for format in ["png", "webp", "jpeg"] {
        let rules = [
            rule(
                RequestPatchPlacement::Body,
                "/background",
                RequestPatchOperation::Set,
                Some(json!("transparent")),
            ),
            rule(
                RequestPatchPlacement::Body,
                "/output_format",
                RequestPatchOperation::Set,
                Some(json!(format)),
            ),
        ];
        assert_eq!(
            crate::request_patch::RequestPatchRulesPayload::from_inputs(
                ApiRequestContractId::OpenrouterImages,
                &rules
            )
            .is_ok(),
            format != "jpeg"
        );
    }
}

#[test]
fn encoder_headers_and_empty_base_are_rejected_in_both_states() {
    for operation in [RequestPatchOperation::Set, RequestPatchOperation::Remove] {
        for target in ["Content-Type", "CONTENT-ENCODING"] {
            assert!(
                normalize_rules(&[rule(
                    RequestPatchPlacement::Header,
                    target,
                    operation,
                    if operation == RequestPatchOperation::Set {
                        Some(json!("value"))
                    } else {
                        None
                    }
                )])
                .is_err()
            );
        }
    }
    for enabled in [false, true] {
        for model_id in [None, Some(2)] {
            let input = RequestPatchVariantInput {
                provider_id: 1,
                request_contract: ApiRequestContractId::ChatCompletions,
                model_id,
                suffix: None,
                enabled,
                expose_in_models: false,
                rules: vec![],
            };
            assert!(normalize_variant_input(&input).is_err());
        }
    }
}
