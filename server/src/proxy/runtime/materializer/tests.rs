use super::*;
use crate::schema::enum_def::UpstreamProfileType;

fn gemini_source(base_url: &str, profile_type: UpstreamProfileType) -> CacheUpstreamSource {
    CacheUpstreamSource {
        id: 1,
        profile_type,
        reported_cost_profile: crate::schema::enum_def::ReportedCostProfile::None,
        base_url: base_url.to_string(),
        use_proxy: false,
        chat_completions_enabled: Some(false),
        chat_completions_path_override: None,
        embeddings_enabled: Some(false),
        embeddings_path_override: None,
        rerank_enabled: Some(false),
        rerank_path_override: None,
        is_enabled: true,
        is_default: true,
    }
}

#[test]
fn gemini_generation_prepare_kind_owns_exact_typed_operation() {
    assert_eq!(
        select_generation_prepare_kind(UpstreamProtocol::Gemini, false)
            .expect("Gemini non-stream prepare kind"),
        GenerationPrepareKind::Gemini {
            operation: GeminiModelOperation::GenerateContent,
        }
    );
    assert_eq!(
        select_generation_prepare_kind(UpstreamProtocol::Gemini, true)
            .expect("Gemini stream prepare kind"),
        GenerationPrepareKind::Gemini {
            operation: GeminiModelOperation::StreamGenerateContent,
        }
    );
}

#[test]
fn responses_generation_prepare_kind_uses_one_native_path_for_both_modes() {
    for is_stream in [false, true] {
        let kind = select_generation_prepare_kind(UpstreamProtocol::Responses, is_stream)
            .expect("Responses generation should be materializable");
        assert!(
            matches!(kind, GenerationPrepareKind::Llm { path: "responses" }),
            "is_stream={is_stream}"
        );
    }
}

#[test]
fn anthropic_generation_prepare_kind_uses_messages_for_both_modes() {
    for is_stream in [false, true] {
        let kind = select_generation_prepare_kind(UpstreamProtocol::Anthropic, is_stream)
            .expect("Anthropic generation should be materializable");
        assert!(
            matches!(
                kind,
                GenerationPrepareKind::Llm {
                    path: ANTHROPIC_MESSAGES_OPERATION
                }
            ),
            "is_stream={is_stream}"
        );
    }
}

#[test]
fn anthropic_header_policy_fixes_version_and_scopes_client_beta_to_same_wire() {
    let mut original = HeaderMap::new();
    original.insert(
        ANTHROPIC_VERSION_HEADER,
        HeaderValue::from_static("2099-01-01"),
    );
    original.insert(
        ANTHROPIC_BETA_HEADER,
        HeaderValue::from_static("future-beta"),
    );
    original.insert(AUTHORIZATION, HeaderValue::from_static("Bearer downstream"));
    original.insert("x-api-key", HeaderValue::from_static("downstream-secret"));
    original.insert("x-client-feature", HeaderValue::from_static("preserved"));

    let same_wire = build_new_headers(
        &original,
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
    )
    .expect("same-wire headers");
    assert_eq!(
        same_wire
            .get(ANTHROPIC_VERSION_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some(ANTHROPIC_VERSION)
    );
    assert_eq!(
        same_wire
            .get(ANTHROPIC_BETA_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some("future-beta")
    );
    assert_eq!(
        same_wire
            .get("x-client-feature")
            .and_then(|value| value.to_str().ok()),
        Some("preserved")
    );
    assert!(!same_wire.contains_key(AUTHORIZATION));
    assert!(!same_wire.contains_key("x-api-key"));
    assert_eq!(
        same_wire.get_all(ANTHROPIC_VERSION_HEADER).iter().count(),
        1
    );

    for downstream in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Gemini,
    ] {
        let cross_wire = build_new_headers(&original, downstream, UpstreamProtocol::Anthropic)
            .expect("cross-wire headers");
        assert_eq!(
            cross_wire
                .get(ANTHROPIC_VERSION_HEADER)
                .and_then(|value| value.to_str().ok()),
            Some(ANTHROPIC_VERSION),
            "{downstream:?}"
        );
        assert!(
            !cross_wire.contains_key(ANTHROPIC_BETA_HEADER),
            "{downstream:?}"
        );
    }

    let non_anthropic = build_new_headers(
        &original,
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Openai,
    )
    .expect("non-Anthropic target headers");
    assert!(!non_anthropic.contains_key(ANTHROPIC_VERSION_HEADER));
    assert!(!non_anthropic.contains_key(ANTHROPIC_BETA_HEADER));
}

#[test]
fn anthropic_version_finalization_replaces_duplicate_or_mutated_values() {
    let mut headers = HeaderMap::new();
    headers.append(
        ANTHROPIC_VERSION_HEADER,
        HeaderValue::from_static("2020-01-01"),
    );
    headers.append(
        ANTHROPIC_VERSION_HEADER,
        HeaderValue::from_static("2099-01-01"),
    );

    enforce_anthropic_version_header(&mut headers);

    assert_eq!(
        headers
            .get(ANTHROPIC_VERSION_HEADER)
            .and_then(|value| value.to_str().ok()),
        Some(ANTHROPIC_VERSION)
    );
    assert_eq!(headers.get_all(ANTHROPIC_VERSION_HEADER).iter().count(), 1);
}

#[test]
fn final_typed_wire_payload_counts_each_image_occurrence_without_deduplication() {
    let repeated_url = "https://example.invalid/repeated.png";
    let cases = [
        (
            UpstreamProtocol::Openai,
            json!({"messages": [{"content": [
                {"type": "image_url", "image_url": {"url": repeated_url}},
                {"type": "text", "text": "ignore"},
                {"type": "image_url", "image_url": {"url": repeated_url}}
            ]}]}),
            2,
        ),
        (
            UpstreamProtocol::Responses,
            json!({"input": [{"content": [
                {"type": "input_image", "image_url": repeated_url},
                {"type": "input_text", "text": "ignore"},
                {"type": "input_image", "image_url": repeated_url}
            ]}]}),
            2,
        ),
        (
            UpstreamProtocol::Anthropic,
            json!({"messages": [{"content": [
                {"type": "image", "source": {"type": "url", "url": repeated_url}},
                {"type": "text", "text": "ignore"},
                {"type": "image", "source": {"type": "url", "url": repeated_url}}
            ]}]}),
            2,
        ),
        (
            UpstreamProtocol::Gemini,
            json!({"contents": [{"parts": [
                {"inlineData": {"mimeType": "image/png", "data": "a"}},
                {"inlineData": {"mimeType": "audio/wav", "data": "ignore"}},
                {"file_data": {"mime_type": "image/jpeg", "file_uri": repeated_url}}
            ]}]}),
            2,
        ),
    ];

    for (protocol, body, expected) in cases {
        assert_eq!(
            materialized_input_image_count(protocol, &body).unwrap(),
            expected,
            "{protocol:?}",
        );
        assert_eq!(
            materialized_input_image_count(protocol, &json!({})).unwrap(),
            0,
            "{protocol:?} empty payload",
        );
    }

    let count_tokens = json!({
        "generateContentRequest": {"contents": [{"parts": [
            {"fileData": {"mimeType": "image/webp", "fileUri": repeated_url}},
            {"fileData": {"mimeType": "image/webp", "fileUri": repeated_url}}
        ]}]}
    });
    assert_eq!(
        materialized_input_image_count(UpstreamProtocol::Gemini, &count_tokens).unwrap(),
        2,
    );
}

#[test]
fn gemini_runtime_url_uses_shared_typed_operation_builder_for_both_profiles() {
    let cases = [
        (
            gemini_source(
                "https://generativelanguage.googleapis.com/v1beta/models/",
                UpstreamProfileType::Gemini,
            ),
            GeminiModelOperation::GenerateContent,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-fixture:generateContent",
        ),
        (
            gemini_source(
                "https://region-aiplatform.googleapis.com/v1/projects/p/locations/r/publishers/google/models",
                UpstreamProfileType::Vertex,
            ),
            GeminiModelOperation::StreamGenerateContent,
            "https://region-aiplatform.googleapis.com/v1/projects/p/locations/r/publishers/google/models/gemini-fixture:streamGenerateContent?alt=sse",
        ),
        (
            gemini_source(
                "http://127.0.0.1:9000/proxy/models",
                UpstreamProfileType::Gemini,
            ),
            GeminiModelOperation::CountTokens,
            "http://127.0.0.1:9000/proxy/models/gemini-fixture:countTokens",
        ),
    ];

    for (source, operation, expected) in cases {
        let url = build_gemini_operation_url(&source, "gemini-fixture", operation)
            .expect("typed Gemini URL");
        assert_eq!(url.as_str(), expected);
    }

    let invalid = gemini_source(
        "https://api.example/v1beta/models?key=sentinel-secret",
        UpstreamProfileType::Gemini,
    );
    let error = build_gemini_operation_url(
        &invalid,
        "models/sentinel-model",
        GeminiModelOperation::GenerateContent,
    )
    .expect_err("unsafe Gemini URL");
    assert!(!error.operator_message().contains("sentinel"));
    assert!(!error.operator_message().contains("https://"));
}
