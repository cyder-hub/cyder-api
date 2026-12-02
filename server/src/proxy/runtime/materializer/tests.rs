use super::*;

#[test]
fn forwarded_headers_drop_credentials_and_transport_ownership() {
    let mut input = HeaderMap::new();
    input.insert(AUTHORIZATION, HeaderValue::from_static("Bearer secret"));
    input.insert(CONTENT_LENGTH, HeaderValue::from_static("10"));
    input.insert(
        "content-type",
        HeaderValue::from_static("multipart/form-data; boundary=untrusted"),
    );
    input.insert("content-encoding", HeaderValue::from_static("gzip"));
    input.insert("x-operator", HeaderValue::from_static("kept"));
    let output = build_headers(&input, DownstreamProtocol::Openai, UpstreamProtocol::Openai);
    assert!(!output.contains_key(AUTHORIZATION));
    assert!(!output.contains_key(CONTENT_LENGTH));
    assert!(!output.contains_key("content-encoding"));
    assert_eq!(output.get(CONTENT_TYPE).unwrap(), "application/json");
    assert_eq!(output.get("x-operator").unwrap(), "kept");
}

#[tokio::test]
async fn go_command_final_materializer_rejects_invalid_cached_session_values() {
    use crate::service::{
        cache::types::CacheProviderKey,
        channel_planner::{ChannelPlanningInput, plan_channel_api},
    };
    use cyder_domain::channel::{
        ChannelConfig, ChannelCredentialForm, ChannelType, OpencodeGoChannelConfig,
    };
    let mut provider = cliproxyapi_provider();
    provider.channel_type = ChannelType::OpencodeGo;
    provider.channel_config = ChannelConfig::OpencodeGo(OpencodeGoChannelConfig::for_channel());
    let model = cliproxyapi_model();
    let body = cliproxyapi_body(DownstreamProtocol::Openai, false);
    let credentials = [CacheProviderKey {
        id: 730,
        provider_id: provider.id,
        credential_form: ChannelCredentialForm::ApiKey,
        key_mask: "masked".into(),
        revision: 1,
        description: None,
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
        secret_ciphertext: vec![1],
        secret_nonce: vec![2],
        secret_key_fingerprint: "f".repeat(64),
    }];
    let context = cyder_transform::TransformContext::new(std::sync::Arc::new(
        cyder_domain::id::IdGenerator::new(0),
    ));
    for invalid in [
        "".to_owned(),
        " leading".to_owned(),
        "trailing ".to_owned(),
        "bad\nvalue".to_owned(),
        "a".repeat(257),
    ] {
        let plan = plan_channel_api(ChannelPlanningInput {
            provider: &provider,
            model: &model,
            credentials: &credentials,
            request_patch_variants: &[],
            requested_patch_suffix: None,
            downstream_protocol: DownstreamProtocol::Openai,
            operation: RequestOperation::Conversation,
            request_body: Some(&body),
            upstream_model: "upstream-model",
            is_stream: false,
            transform_context: &context,
        })
        .unwrap();
        let mut target = ExecutionTarget::for_materializer_test(
            provider.clone(),
            model.clone(),
            DownstreamProtocol::Openai,
            plan,
        );
        let ChannelConfig::OpencodeGo(config) =
            &mut std::sync::Arc::make_mut(&mut target.provider).channel_config
        else {
            unreachable!()
        };
        config.options.fixed_session_id = Some(invalid);
        let error = match materialize_generation_request(&target, false, &HeaderMap::new()).await {
            Ok(_) => panic!("invalid cached session must fail before dispatch"),
            Err(error) => error,
        };
        assert_eq!(error.code(), ProxyErrorCode::ProviderConfigurationError);
    }
}

fn cliproxyapi_provider() -> crate::service::cache::types::CacheProvider {
    use cyder_domain::channel::{
        ChannelConfig, ChannelType, DeploymentRootConfig, GenerationApiPolicy,
    };
    crate::service::cache::types::CacheProvider {
        id: 710,
        version_id: 711,
        provider_key: "cli".into(),
        name: "CLIProxyAPI".into(),
        provider_api_key_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
        channel_type: ChannelType::Cliproxyapi,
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
                key_mask: "sk-test****test".to_string(),
                revision: 1,
                description: None,
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                secret_ciphertext: vec![1],
                secret_nonce: vec![2],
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

#[tokio::test]
async fn image_counts_and_specs_survive_materialization_without_inventing_input_token_totals() {
    use crate::service::{
        cache::types::CacheProviderKey,
        channel_planner::{ChannelPlanningInput, plan_channel_api},
    };
    use cyder_domain::{channel::ChannelCredentialForm, enums::RequestOperation};
    use cyder_transform::images::ImagesOperation;
    use std::sync::Arc;
    for count in [1, 4] {
        let provider = cliproxyapi_provider();
        let mut model = cliproxyapi_model();
        model.capabilities = vec!["IMAGE_GENERATION".into()];
        let credentials = vec![CacheProviderKey {
            id: 730,
            provider_id: provider.id,
            credential_form: ChannelCredentialForm::ApiKey,
            key_mask: "sk-test****test".into(),
            revision: 1,
            description: None,
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            secret_ciphertext: vec![1],
            secret_nonce: vec![2],
            secret_key_fingerprint: "f".repeat(64),
        }];
        let body = serde_json::json!({"model":"public-model","prompt":"synthetic image","n":count,"size":"1024x1024"});
        let transform =
            cyder_transform::TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)));
        let plan = plan_channel_api(ChannelPlanningInput {
            provider: &provider,
            model: &model,
            credentials: &credentials,
            request_patch_variants: &[],
            requested_patch_suffix: None,
            downstream_protocol: DownstreamProtocol::Openai,
            operation: RequestOperation::ImageGeneration,
            request_body: Some(&body),
            upstream_model: "upstream-model",
            is_stream: false,
            transform_context: &transform,
        })
        .unwrap();
        let target = ExecutionTarget::for_materializer_test(
            provider,
            model,
            DownstreamProtocol::Openai,
            plan,
        );
        let request = ImagesRequest::parse_json(
            ImagesOperation::Generation,
            &serde_json::to_vec(&body).unwrap(),
        )
        .unwrap();
        let result =
            materialize_images_request(&target, &request, &[], &HeaderMap::new(), 1_000_000)
                .await
                .unwrap();
        let upstream: Value = serde_json::from_slice(&result.final_body).unwrap();
        assert_eq!(upstream["n"], count);
        assert_eq!(upstream["size"], "1024x1024");
        assert_eq!(result.known_price_facts.len(), 1);
        let fact = &result.known_price_facts[0];
        assert_eq!(
            fact.selector,
            PriceSelector::Usage {
                key: IMAGE_OUTPUT_FINAL
            }
        );
        assert_eq!(fact.tier_basis_quantity, None);
        assert_eq!(
            fact.image_spec
                .as_ref()
                .unwrap()
                .width
                .as_ref()
                .unwrap()
                .value,
            1024
        );
        assert_eq!(result.input_image_count, 0);
    }
}

#[tokio::test]
async fn final_image_encoding_allows_json_body_patch_and_rejects_multipart_body_before_dispatch() {
    use crate::service::{
        cache::types::CacheProviderKey,
        channel_planner::{ChannelPlanningInput, plan_channel_api},
    };
    use cyder_domain::{
        channel::{
            ApiRequestContractId, ChannelConfig, ChannelCredentialForm, ChannelType,
            KnownApiRootConfig,
        },
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
    };
    use cyder_transform::images::{ImageReference, ImagesOperation};
    for (multipart, body_patch) in [(false, true), (true, true), (true, false)] {
        let mut provider = cliproxyapi_provider();
        provider.channel_type = ChannelType::Openai;
        provider.channel_config =
            ChannelConfig::Openai(KnownApiRootConfig::for_channel(ChannelType::Openai));
        let mut model = cliproxyapi_model();
        model.capabilities = vec!["IMAGE_EDIT".into()];
        let credentials = [CacheProviderKey {
            id: 730,
            provider_id: provider.id,
            credential_form: ChannelCredentialForm::ApiKey,
            key_mask: "synthetic".into(),
            revision: 1,
            description: None,
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            secret_ciphertext: vec![1],
            secret_nonce: vec![2],
            secret_key_fingerprint: "f".repeat(64),
        }];
        let variants = [CatalogRequestPatchVariant {
            id: 740,
            version_id: 741,
            provider_id: provider.id,
            request_contract: ApiRequestContractId::ImagesEdits,
            model_id: None,
            suffix: None,
            enabled: true,
            expose_in_models: false,
            rules: vec![CatalogRequestPatchRule {
                variant_id: 740,
                version_id: 741,
                ordinal: 1,
                placement: if body_patch {
                    RequestPatchPlacement::Body
                } else {
                    RequestPatchPlacement::Header
                },
                target: if body_patch {
                    "/background"
                } else {
                    "x-operator"
                }
                .into(),
                operation: RequestPatchOperation::Set,
                value_json: Some("\"transparent\"".into()),
                description: None,
                created_at: 1,
                updated_at: 1,
            }],
        }];
        let body = serde_json::json!({"model":"public-model","prompt":"synthetic edit","image":"https://example.test/synthetic.png"});
        let transform = cyder_transform::TransformContext::new(std::sync::Arc::new(
            cyder_domain::id::IdGenerator::new(0),
        ));
        let plan = plan_channel_api(ChannelPlanningInput {
            provider: &provider,
            model: &model,
            credentials: &credentials,
            request_patch_variants: &variants,
            requested_patch_suffix: None,
            downstream_protocol: DownstreamProtocol::Openai,
            operation: RequestOperation::ImageEdit,
            request_body: Some(&body),
            upstream_model: "upstream-model",
            is_stream: false,
            transform_context: &transform,
        })
        .unwrap();
        let target = ExecutionTarget::for_materializer_test(
            provider,
            model,
            DownstreamProtocol::Openai,
            plan,
        );
        let mut request =
            ImagesRequest::parse_json(ImagesOperation::Edit, &serde_json::to_vec(&body).unwrap())
                .unwrap();
        let attachments = if multipart {
            request.images = vec![ImageReference::MultipartPart(0)];
            vec![MultipartAttachment {
                field_name: "image".into(),
                filename: "synthetic.png".into(),
                content_type: Some("image/png".into()),
                body: Bytes::from_static(b"synthetic opaque image bytes"),
            }]
        } else {
            vec![]
        };
        let mut original = HeaderMap::new();
        original.insert(CONTENT_TYPE, HeaderValue::from_static("application/forged"));
        original.insert("content-encoding", HeaderValue::from_static("gzip"));
        let result =
            materialize_images_request(&target, &request, &attachments, &original, 1_000_000).await;
        if multipart && body_patch {
            let error = match result {
                Err(error) => error,
                Ok(_) => {
                    panic!("multipart BODY Patch must fail before returning a sendable request")
                }
            };
            assert!(error.operator_message().contains("reserved"));
            continue;
        }
        let result = result.unwrap();
        assert!(!result.final_headers.contains_key("content-encoding"));
        let content_type = result.final_headers[CONTENT_TYPE].to_str().unwrap();
        if multipart {
            assert!(content_type.starts_with("multipart/form-data; boundary="));
            assert_eq!(result.final_headers["x-operator"], "transparent");
        } else {
            assert_eq!(content_type, "application/json");
            let body: Value = serde_json::from_slice(&result.final_body).unwrap();
            assert_eq!(body["background"], "transparent");
        }
    }
}
