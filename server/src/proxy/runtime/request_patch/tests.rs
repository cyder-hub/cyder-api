use super::*;
use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};
use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};
use cyder_domain::request_patch::{RequestPatchVariantOrigin, RuntimeResolvedRequestPatch};
use cyder_transform::validate_final_generation_request_for_downstream;

const ANTHROPIC_MESSAGES_API: ChannelApiIdentity = ChannelApiIdentity {
    channel_type: ChannelType::Anthropic,
    api_id: ChannelApiId::Messages,
};

fn runtime_rule(
    operation: RequestPatchOperation,
    target: &str,
    value_json: Option<&str>,
) -> RuntimeResolvedRequestPatch {
    RuntimeResolvedRequestPatch {
        placement: RequestPatchPlacement::Body,
        target: target.to_string(),
        operation,
        value_json: value_json.map(str::to_string),
        source: RequestPatchSource::Variant {
            variant_id: 1,
            version_id: 11,
            origin: RequestPatchVariantOrigin::ProviderBase,
        },
        source_rule_ordinal: Some(1),
        source_origin: Some(RequestPatchVariantOrigin::ProviderBase),
        overridden_rules: Vec::new(),
        overridden_sources: Vec::new(),
        description: None,
    }
}

#[test]
fn body_set_and_remove_use_json_pointer() {
    let mut body = serde_json::json!({"options": {"temperature": 0.1, "top_p": 0.9}});
    let mut url = Url::parse("https://example.test").unwrap();
    let mut headers = HeaderMap::new();
    apply_request_patches(
        &mut body,
        &mut url,
        &mut headers,
        &[
            runtime_rule(
                RequestPatchOperation::Set,
                "/options/temperature",
                Some("0.2"),
            ),
            runtime_rule(RequestPatchOperation::Remove, "/options/top_p", None),
        ],
    )
    .unwrap();
    assert_eq!(body["options"]["temperature"], serde_json::json!(0.2));
    assert!(body["options"].get("top_p").is_none());
}

#[test]
fn anthropic_max_tokens_patch_is_revalidated_after_synthesis() {
    let base = serde_json::json!({
        "model":"claude-real",
        "max_tokens":4096,
        "messages":[{"role":"user","content":"hello"}]
    });
    let mut url = Url::parse("https://api.anthropic.test/messages").unwrap();
    let mut headers = HeaderMap::new();

    let mut valid = base.clone();
    apply_request_patches(
        &mut valid,
        &mut url,
        &mut headers,
        &[runtime_rule(
            RequestPatchOperation::Set,
            "/max_tokens",
            Some("128"),
        )],
    )
    .expect("positive max_tokens Patch should apply");
    assert_eq!(valid["max_tokens"], 128);
    validate_final_generation_request_for_downstream(
        &valid,
        DownstreamProtocol::Openai,
        UpstreamProtocol::Anthropic,
        &ANTHROPIC_MESSAGES_API,
    )
    .expect("positive patched value should pass final validation");

    for (operation, value) in [
        (RequestPatchOperation::Set, Some("0")),
        (RequestPatchOperation::Set, Some("-1")),
        (RequestPatchOperation::Set, Some("1.5")),
        (RequestPatchOperation::Set, Some("4294967296")),
        (RequestPatchOperation::Remove, None),
    ] {
        let mut invalid = base.clone();
        apply_request_patches(
            &mut invalid,
            &mut url,
            &mut headers,
            &[runtime_rule(operation, "/max_tokens", value)],
        )
        .expect("syntactically valid Patch should reach final validation");
        let error = validate_final_generation_request_for_downstream(
            &invalid,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Anthropic,
            &ANTHROPIC_MESSAGES_API,
        )
        .expect_err("invalid patched max_tokens must fail closed");
        assert_eq!(error.path, "/max_tokens");
    }
}

#[test]
fn runtime_rejects_persisted_forbidden_targets_before_mutation() {
    let mut body = serde_json::json!({"model": "safe-model", "messages": []});
    let mut url = Url::parse("https://example.test?existing=safe").unwrap();
    let mut headers = HeaderMap::new();

    let forbidden_body = runtime_rule(RequestPatchOperation::Set, "/model", Some("\"other\""));
    let error = apply_request_patches(
        &mut body,
        &mut url,
        &mut headers,
        std::slice::from_ref(&forbidden_body),
    )
    .expect_err("runtime must defend against a corrupted forbidden body Patch");
    assert!(error.operator_message().contains("/model"));
    assert_eq!(body["model"], "safe-model");

    let mut forbidden_header = runtime_rule(
        RequestPatchOperation::Set,
        "authorization",
        Some("\"Bearer leaked\""),
    );
    forbidden_header.placement = RequestPatchPlacement::Header;
    let error = apply_request_patches(
        &mut body,
        &mut url,
        &mut headers,
        std::slice::from_ref(&forbidden_header),
    )
    .expect_err("runtime must defend against a corrupted credential header Patch");
    assert!(error.operator_message().contains("authorization"));
    assert!(!headers.contains_key("authorization"));
    assert_eq!(url.query(), Some("existing=safe"));

    for target in cyder_domain::request_patch::UNSUPPORTED_OBSERVABILITY_HEADERS {
        for operation in [RequestPatchOperation::Set, RequestPatchOperation::Remove] {
            let mut forbidden_observability_header = runtime_rule(
                operation,
                &target.to_ascii_uppercase(),
                (operation == RequestPatchOperation::Set).then_some("\"blocked\""),
            );
            forbidden_observability_header.placement = RequestPatchPlacement::Header;
            let error = apply_request_patches(
                &mut body,
                &mut url,
                &mut headers,
                std::slice::from_ref(&forbidden_observability_header),
            )
            .expect_err("runtime must reject persisted observability Header Patch rules");
            assert!(error.operator_message().contains("reserved"), "{target}");
            assert!(!headers.contains_key(target), "{target}");
        }
    }

    for target in ["key", "Key", "alt", "ALT"] {
        let mut forbidden_query = runtime_rule(
            RequestPatchOperation::Set,
            target,
            Some("\"sentinel-secret\""),
        );
        forbidden_query.placement = RequestPatchPlacement::Query;
        let error = apply_request_patches(
            &mut body,
            &mut url,
            &mut headers,
            std::slice::from_ref(&forbidden_query),
        )
        .expect_err("runtime must defend against a corrupted Gemini target Query Patch");
        assert!(error.operator_message().contains("reserved"), "{target}");
        assert_eq!(url.query(), Some("existing=safe"), "{target}");
    }

    for target in ["/generationConfig/candidateCount", "/generationConfig"] {
        let original = body.clone();
        let forbidden_candidate = runtime_rule(
            RequestPatchOperation::Set,
            target,
            Some("{\"candidateCount\":2}"),
        );
        let error = apply_request_patches(
            &mut body,
            &mut url,
            &mut headers,
            std::slice::from_ref(&forbidden_candidate),
        )
        .expect_err("runtime must defend against candidate target override");
        assert!(error.operator_message().contains("reserved"), "{target}");
        assert_eq!(body, original, "{target}");
    }

    let mut forbidden_version = runtime_rule(
        RequestPatchOperation::Set,
        "anthropic-version",
        Some("\"2099-01-01\""),
    );
    forbidden_version.placement = RequestPatchPlacement::Header;
    let error = apply_request_patches(
        &mut body,
        &mut url,
        &mut headers,
        std::slice::from_ref(&forbidden_version),
    )
    .expect_err("runtime must defend against a corrupted Anthropic version Patch");
    assert!(error.operator_message().contains("anthropic-version"));
    assert!(!headers.contains_key("anthropic-version"));

    let mut allowed_beta = runtime_rule(
        RequestPatchOperation::Set,
        "anthropic-beta",
        Some("\"structured-outputs-2099-01-01\""),
    );
    allowed_beta.placement = RequestPatchPlacement::Header;
    apply_request_patches(
        &mut body,
        &mut url,
        &mut headers,
        std::slice::from_ref(&allowed_beta),
    )
    .expect("Source-bound Patch may explicitly set anthropic-beta");
    assert_eq!(
        headers
            .get("anthropic-beta")
            .and_then(|value| value.to_str().ok()),
        Some("structured-outputs-2099-01-01")
    );

    for (operation, target, value) in [
        (RequestPatchOperation::Set, "/store", Some("true")),
        (RequestPatchOperation::Remove, "/store/enabled", None),
        (
            RequestPatchOperation::Set,
            "/previous_response_id",
            Some("\"private-response-id\""),
        ),
        (RequestPatchOperation::Remove, "/conversation/id", None),
        (RequestPatchOperation::Set, "/background", Some("true")),
    ] {
        let original = body.clone();
        let forbidden = runtime_rule(operation, target, value);
        let error = apply_request_patches(
            &mut body,
            &mut url,
            &mut headers,
            std::slice::from_ref(&forbidden),
        )
        .expect_err("runtime must reject persisted stateful Responses target");
        assert!(error.operator_message().contains("reserved"), "{target}");
        assert_eq!(body, original, "{target}");
    }
}
