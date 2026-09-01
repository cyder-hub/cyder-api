use super::*;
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
        source_id: 1,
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
