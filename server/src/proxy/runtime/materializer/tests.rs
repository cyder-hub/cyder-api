use super::*;

#[test]
fn forwarded_headers_drop_credentials_and_transport_ownership() {
    let mut input = HeaderMap::new();
    input.insert(AUTHORIZATION, HeaderValue::from_static("Bearer secret"));
    input.insert(CONTENT_LENGTH, HeaderValue::from_static("10"));
    input.insert("x-operator", HeaderValue::from_static("kept"));
    let output = build_headers(&input, DownstreamProtocol::Openai, UpstreamProtocol::Openai);
    assert!(!output.contains_key(AUTHORIZATION));
    assert!(!output.contains_key(CONTENT_LENGTH));
    assert_eq!(output.get("x-operator").unwrap(), "kept");
}

fn cliproxyapi_provider() -> crate::service::cache::types::CacheProvider {
    use cyder_domain::channel::{
        CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, DeploymentRootConfig,
        GenerationApiPolicy,
    };
    crate::service::cache::types::CacheProvider {
        id: 710,
        version_id: 711,
        provider_key: "cli".into(),
        name: "CLIProxyAPI".into(),
        provider_api_key_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
        channel_type: ChannelType::Cliproxyapi,
        config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
        channel_config: ChannelConfig::Cliproxyapi(DeploymentRootConfig {
            base_url: "https://gateway.example/reverse/prefix".into(),
            use_proxy: false,
            generation_api_policy: GenerationApiPolicy::initial(ChannelType::Cliproxyapi),
        }),
        is_enabled: true,
    }
}

fn cliproxyapi_model() -> crate::service::cache::types::CacheModel {
    crate::service::cache::types::CacheModel {
        id: 720,
        version_id: 721,
        provider_id: 710,
        model_name: "public-model".into(),
        real_model_name: Some("upstream-model".into()),
        capabilities: vec!["CONVERSATION".into()],
        default_image_tool_model_id: None,
        billing_profiles: Vec::new(),
        is_enabled: true,
        is_direct_access_enabled: true,
    }
}

fn cliproxyapi_body(protocol: DownstreamProtocol, stream: bool) -> Value {
    match protocol {
        DownstreamProtocol::Openai => serde_json::json!({
            "model":"public-model","messages":[{"role":"user","content":"hi"}],"stream":stream
        }),
        DownstreamProtocol::Responses => serde_json::json!({
            "model":"public-model","input":"hi","stream":stream,"store":false
        }),
        DownstreamProtocol::Anthropic => serde_json::json!({
            "model":"public-model","messages":[{"role":"user","content":"hi"}],"max_tokens":64,"stream":stream
        }),
        DownstreamProtocol::Gemini => serde_json::json!({
            "contents":[{"parts":[{"text":"hi"}]}],"generationConfig":{"candidateCount":1}
        }),
    }
}

#[tokio::test]
async fn cliproxyapi_materialization_keeps_the_selected_path_stream_mode_and_bearer_auth() {
    use crate::service::{
        cache::types::CacheProviderKey,
        channel_planner::{ChannelPlanningInput, plan_channel_api},
    };
    use cyder_domain::{
        channel::{ChannelApiId, ChannelCredentialForm},
        enums::RequestOperation,
    };
    use std::sync::Arc;

    let mut cells = 0;
    for (protocol, expected_api, non_stream_path, stream_path) in [
        (
            DownstreamProtocol::Openai,
            ChannelApiId::ChatCompletions,
            "/v1/chat/completions",
            "/v1/chat/completions",
        ),
        (
            DownstreamProtocol::Responses,
            ChannelApiId::Responses,
            "/v1/responses",
            "/v1/responses",
        ),
        (
            DownstreamProtocol::Anthropic,
            ChannelApiId::Messages,
            "/v1/messages",
            "/v1/messages",
        ),
        (
            DownstreamProtocol::Gemini,
            ChannelApiId::GenerateContent,
            "/v1beta/models/upstream-model:generateContent",
            "/v1beta/models/upstream-model:streamGenerateContent?alt=sse",
        ),
    ] {
        for is_stream in [false, true] {
            let provider = cliproxyapi_provider();
            let model = cliproxyapi_model();
            let body = cliproxyapi_body(protocol, is_stream);
            let credentials = [CacheProviderKey {
                id: 730,
                provider_id: provider.id,
                credential_form: ChannelCredentialForm::ApiKey,
                key_prefix: "sk-test".into(),
                key_last4: "test".into(),
                secret_ciphertext: vec![1],
                secret_nonce: vec![2],
                secret_format_version: 1,
                secret_key_fingerprint: "f".repeat(64),
            }];
            let context = cyder_transform::TransformContext::new(Arc::new(
                cyder_domain::id::IdGenerator::new(0),
            ));
            let plan = plan_channel_api(ChannelPlanningInput {
                provider: &provider,
                model: &model,
                credentials: &credentials,
                request_patch_variants: &[],
                requested_patch_suffix: None,
                downstream_protocol: protocol,
                operation: RequestOperation::Conversation,
                request_body: Some(&body),
                upstream_model: "upstream-model",
                is_stream,
                transform_context: &context,
            })
            .unwrap();
            assert_eq!(plan.identity().api_id, expected_api);
            let target = ExecutionTarget::for_materializer_test(provider, model, protocol, plan);
            let mut materialized =
                materialize_generation_request(&target, is_stream, &HeaderMap::new())
                    .await
                    .unwrap();
            let expected_path = if is_stream {
                stream_path
            } else {
                non_stream_path
            };
            assert_eq!(
                materialized
                    .final_url
                    .strip_prefix("https://gateway.example/reverse/prefix")
                    .unwrap(),
                expected_path
            );
            assert_eq!(
                materialized.channel_target.identity(),
                target.channel_api.identity()
            );
            let credential = ProviderCredential::for_test(730, "synthetic-cli-secret");
            apply_provider_authentication(
                &mut materialized.final_headers,
                &materialized.channel_target,
                &credential,
            )
            .unwrap();
            assert_eq!(
                materialized.final_headers.get(AUTHORIZATION).unwrap(),
                "Bearer synthetic-cli-secret"
            );
            assert!(!materialized.final_headers.contains_key("x-api-key"));
            assert!(!materialized.final_headers.contains_key("x-goog-api-key"));
            let final_body: Value = serde_json::from_slice(&materialized.final_body).unwrap();
            if expected_api == ChannelApiId::GenerateContent {
                assert!(final_body.get("stream").is_none());
            } else {
                assert_eq!(final_body["stream"], is_stream);
            }
            cells += 1;
        }
    }
    assert_eq!(cells, 8);
}
