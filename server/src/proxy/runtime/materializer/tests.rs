use super::*;
use std::sync::Arc;

use axum::http::HeaderValue;
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig,
        ChannelCredentialForm, ChannelType, CompatibleApiRootConfig, KnownApiRootConfig,
    },
    enums::{
        BillingMode, DownstreamProtocol, ModelKind, ProviderApiKeyMode, RequestPatchOperation,
        RequestPatchPlacement,
    },
    request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
};
use serde_json::json;

use crate::service::{
    cache::types::{CacheModel, CacheProvider, CacheProviderKey},
    channel_planner::{ChannelPlanningInput, plan_channel_api},
};

fn provider(channel_type: ChannelType) -> CacheProvider {
    let root = KnownApiRootConfig {
        generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(channel_type),
        base_url_override: Some("https://upstream.example/base".to_string()),
        use_proxy: false,
    };
    let channel_config = match channel_type {
        ChannelType::Openai => ChannelConfig::Openai(root),
        ChannelType::Anthropic => ChannelConfig::Anthropic(root),
        ChannelType::Gemini => ChannelConfig::Gemini(root),
        ChannelType::Deepseek => ChannelConfig::Deepseek(root),
        ChannelType::Clinepass => ChannelConfig::Clinepass(root),
        ChannelType::OpenaiCompatible => ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                cyder_domain::channel::ChannelType::OpenaiCompatible,
            ),
            base_url: "https://upstream.example/base".to_string(),
            use_proxy: false,
        }),
        _ => panic!("materializer fixture only needs the four public wire families"),
    };
    CacheProvider {
        id: 10,
        version_id: 11,
        provider_key: "provider".to_string(),
        name: "Provider".to_string(),
        provider_api_key_mode: ProviderApiKeyMode::Queue,
        channel_type,
        config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
        channel_config,
        is_enabled: true,
    }
}

fn model() -> CacheModel {
    CacheModel {
        id: 20,
        version_id: 21,
        provider_id: 10,
        model_name: "public-model".to_string(),
        real_model_name: Some("upstream-model".to_string()),
        model_kind: ModelKind::Chat,
        billing_mode: BillingMode::Metered,
        rate_card_binding: None,
        is_enabled: true,
        is_direct_access_enabled: true,
    }
}

fn credential() -> CacheProviderKey {
    CacheProviderKey {
        id: 30,
        provider_id: 10,
        credential_form: ChannelCredentialForm::ApiKey,
        key_prefix: "test".to_string(),
        key_last4: "test".to_string(),
        secret_ciphertext: vec![1],
        secret_nonce: vec![2],
        secret_format_version: 1,
        secret_key_fingerprint: "f".repeat(64),
    }
}

fn target(
    channel_type: ChannelType,
    downstream_protocol: DownstreamProtocol,
    body: &Value,
    is_stream: bool,
    variants: &[CatalogRequestPatchVariant],
) -> ExecutionTarget {
    let provider = provider(channel_type);
    let mut model = model();
    let upstream_model = if channel_type == ChannelType::Clinepass {
        "cline-pass/test-model"
    } else {
        "upstream-model"
    };
    model.real_model_name = Some(upstream_model.into());
    let credentials = [credential()];
    let transform_context =
        cyder_transform::TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)));
    let channel_api = plan_channel_api(ChannelPlanningInput {
        provider: &provider,
        model: &model,
        credentials: &credentials,
        request_patch_variants: variants,
        requested_patch_suffix: None,
        downstream_protocol,
        operation: RequestOperation::Generation,
        request_body: Some(body),
        upstream_model,
        is_stream,
        transform_context: &transform_context,
    })
    .expect("materializer fixture must produce one frozen Channel API plan");
    ExecutionTarget::for_materializer_test(provider, model, downstream_protocol, channel_api)
}

fn downstream_body(protocol: DownstreamProtocol, is_stream: bool) -> Value {
    match protocol {
        DownstreamProtocol::Openai => json!({
            "model": "public-model",
            "messages": [{"role": "user", "content": "hi"}],
            "stream": is_stream,
        }),
        DownstreamProtocol::Responses => json!({
            "model": "public-model",
            "input": "hi",
            "stream": is_stream,
        }),
        DownstreamProtocol::Anthropic => json!({
            "model": "public-model",
            "messages": [{"role": "user", "content": "hi"}],
            "max_tokens": 32,
            "stream": is_stream,
        }),
        DownstreamProtocol::Gemini => {
            json!({"contents": [{"role": "user", "parts": [{"text": "hi"}]}]})
        }
    }
}

fn original_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer downstream"));
    headers.insert("x-api-key", HeaderValue::from_static("downstream"));
    headers.insert("x-goog-api-key", HeaderValue::from_static("downstream"));
    headers.insert("anthropic-version", HeaderValue::from_static("2099-01-01"));
    headers.insert("anthropic-beta", HeaderValue::from_static("fixture-beta"));
    headers.insert("x-client-feature", HeaderValue::from_static("preserved"));
    headers
}

#[tokio::test]
async fn four_wire_generation_materializes_one_frozen_non_stream_and_stream_request() {
    let cases = [
        (
            ChannelType::Openai,
            DownstreamProtocol::Openai,
            UpstreamProtocol::Openai,
            "/base/chat/completions",
        ),
        (
            ChannelType::Openai,
            DownstreamProtocol::Responses,
            UpstreamProtocol::Responses,
            "/base/responses",
        ),
        (
            ChannelType::Anthropic,
            DownstreamProtocol::Anthropic,
            UpstreamProtocol::Anthropic,
            "/base/messages",
        ),
        (
            ChannelType::Gemini,
            DownstreamProtocol::Gemini,
            UpstreamProtocol::Gemini,
            "/base/models/upstream-model:",
        ),
    ];

    for (channel_type, downstream, upstream, expected_path) in cases {
        for is_stream in [false, true] {
            let mut body = downstream_body(downstream, is_stream);
            let target = target(channel_type, downstream, &body, is_stream, &[]);
            body["late_mutation"] = json!("must-not-be-read");

            let mut materialized =
                materialize_generation_request(&target, is_stream, &original_headers())
                    .await
                    .unwrap_or_else(|error| panic!("{downstream:?}/{is_stream}: {error}"));
            assert_eq!(materialized.channel_target.upstream_protocol(), upstream);
            assert_eq!(
                materialized.channel_target.mode(),
                if is_stream {
                    ChannelRequestMode::Stream
                } else {
                    ChannelRequestMode::NonStream
                }
            );
            assert_eq!(materialized.channel_target.method(), reqwest::Method::POST);
            assert!(materialized.final_url.contains(expected_path));
            if upstream == UpstreamProtocol::Gemini {
                assert_eq!(
                    materialized.final_url.contains("streamGenerateContent"),
                    is_stream
                );
                assert_eq!(materialized.final_url.contains("alt=sse"), is_stream);
            }
            let final_body: Value = serde_json::from_slice(&materialized.final_body).unwrap();
            assert!(final_body.get("late_mutation").is_none());
            assert_eq!(
                materialized.final_headers.get("x-client-feature").unwrap(),
                "preserved"
            );
            assert!(!materialized.final_headers.contains_key(AUTHORIZATION));
            assert!(!materialized.final_headers.contains_key("x-api-key"));
            assert!(!materialized.final_headers.contains_key("x-goog-api-key"));
            assert_eq!(
                materialized.final_headers.contains_key("anthropic-beta"),
                downstream == DownstreamProtocol::Anthropic
                    && upstream == UpstreamProtocol::Anthropic
            );

            let credential = ProviderCredential::for_test(30, "upstream-secret");
            apply_provider_authentication(
                &mut materialized.final_headers,
                &materialized.channel_target,
                &credential,
            )
            .unwrap();
            match upstream {
                UpstreamProtocol::Openai | UpstreamProtocol::Responses => {
                    assert_eq!(
                        materialized.final_headers.get(AUTHORIZATION).unwrap(),
                        "Bearer upstream-secret"
                    );
                }
                UpstreamProtocol::Anthropic => {
                    assert_eq!(
                        materialized.final_headers.get("x-api-key").unwrap(),
                        "upstream-secret"
                    );
                    assert!(materialized.final_headers.contains_key("anthropic-version"));
                }
                UpstreamProtocol::Gemini => {
                    assert_eq!(
                        materialized.final_headers.get("x-goog-api-key").unwrap(),
                        "upstream-secret"
                    );
                }
            }
        }
    }
}

fn malformed_messages_patch() -> CatalogRequestPatchVariant {
    CatalogRequestPatchVariant {
        id: 40,
        version_id: 41,
        provider_id: 10,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id: None,
        suffix: None,
        enabled: true,
        expose_in_models: false,
        rules: vec![CatalogRequestPatchRule {
            variant_id: 40,
            version_id: 41,
            ordinal: 1,
            placement: RequestPatchPlacement::Body,
            target: "/messages".to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some("42".to_string()),
            description: None,
            created_at: 1,
            updated_at: 1,
        }],
    }
}

#[tokio::test]
async fn final_patch_validation_rejects_invalid_control_before_a_request_exists() {
    let body = downstream_body(DownstreamProtocol::Openai, false);
    let variant = malformed_messages_patch();
    let target = target(
        ChannelType::OpenaiCompatible,
        DownstreamProtocol::Openai,
        &body,
        false,
        &[variant],
    );
    let error = match materialize_generation_request(&target, false, &HeaderMap::new()).await {
        Ok(_) => panic!("out-of-range final control must fail before dispatch"),
        Err(error) => error,
    };
    assert_eq!(error.stage(), ExecutionStage::Patch);
}

#[test]
fn final_typed_wire_payload_counts_each_image_occurrence_without_deduplication() {
    let repeated_url = "https://example.invalid/repeated.png";
    let cases = [
        (
            UpstreamProtocol::Openai,
            json!({"messages": [{"content": [
                {"type": "image_url", "image_url": {"url": repeated_url}},
                {"type": "image_url", "image_url": {"url": repeated_url}}
            ]}]}),
        ),
        (
            UpstreamProtocol::Responses,
            json!({"input": [{"content": [
                {"type": "input_image", "image_url": repeated_url},
                {"type": "input_image", "image_url": repeated_url}
            ]}]}),
        ),
        (
            UpstreamProtocol::Anthropic,
            json!({"messages": [{"content": [
                {"type": "image", "source": {"type": "url", "url": repeated_url}},
                {"type": "image", "source": {"type": "url", "url": repeated_url}}
            ]}]}),
        ),
        (
            UpstreamProtocol::Gemini,
            json!({"contents": [{"parts": [
                {"inlineData": {"mimeType": "image/png", "data": "a"}},
                {"file_data": {"mime_type": "image/jpeg", "file_uri": repeated_url}}
            ]}]}),
        ),
    ];
    for (protocol, body) in cases {
        assert_eq!(materialized_input_image_count(protocol, &body).unwrap(), 2);
        assert_eq!(
            materialized_input_image_count(protocol, &json!({})).unwrap(),
            0
        );
    }
}

#[tokio::test]
async fn dedicated_channel_profiles_follow_the_frozen_materialized_api_in_both_modes() {
    for (channel, downstream, expected) in [
        (
            ChannelType::Deepseek,
            DownstreamProtocol::Openai,
            UsageProducerProfile::DeepseekChatGeneration,
        ),
        (
            ChannelType::Deepseek,
            DownstreamProtocol::Responses,
            UsageProducerProfile::DeepseekResponsesGeneration,
        ),
        (
            ChannelType::Deepseek,
            DownstreamProtocol::Anthropic,
            UsageProducerProfile::DeepseekMessagesGeneration,
        ),
        (
            ChannelType::Clinepass,
            DownstreamProtocol::Openai,
            UsageProducerProfile::ClinepassChatGeneration,
        ),
    ] {
        for stream in [false, true] {
            let body = downstream_body(downstream, stream);
            let target = target(channel, downstream, &body, stream, &[]);
            let request = materialize_generation_request(&target, stream, &original_headers())
                .await
                .unwrap();
            assert_eq!(request.usage_profile, expected);
            assert_eq!(
                request.channel_target.identity(),
                target.channel_api.identity()
            );
            assert_eq!(request.input_image_count, 0);
            let materialized: Value = serde_json::from_slice(&request.final_body).unwrap();
            assert_eq!(materialized["stream"], stream);
            if channel == ChannelType::Clinepass {
                assert_eq!(materialized["model"], "cline-pass/test-model");
            }
        }
    }
}
