use std::sync::Arc;

use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelApiId, ChannelConfig,
        ChannelCredentialForm, ChannelType, CompatibleApiRootConfig, DeploymentRootConfig,
        KnownApiRootConfig,
    },
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    request_evidence::ChannelApiSelectionReason,
    request_patch::CatalogRequestPatchVariant,
};

use super::*;

fn provider(channel_type: ChannelType) -> CacheProvider {
    let channel_config = match channel_type {
        ChannelType::Openai => ChannelConfig::Openai(KnownApiRootConfig::default()),
        ChannelType::Deepseek => {
            ChannelConfig::Deepseek(KnownApiRootConfig::for_channel(ChannelType::Deepseek))
        }
        ChannelType::Gemini => ChannelConfig::Gemini(KnownApiRootConfig::for_channel(
            cyder_domain::channel::ChannelType::Gemini,
        )),
        ChannelType::OpenaiCompatible => ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                cyder_domain::channel::ChannelType::OpenaiCompatible,
            ),
            base_url: "https://upstream.example/v1".to_string(),
            use_proxy: false,
        }),
        ChannelType::Cliproxyapi => ChannelConfig::Cliproxyapi(DeploymentRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                ChannelType::Cliproxyapi,
            ),
            base_url: "https://gateway.example/prefix".to_string(),
            use_proxy: false,
        }),
        ChannelType::Siliconflow => ChannelConfig::Siliconflow(KnownApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                ChannelType::Siliconflow,
            ),
            base_url_override: Some("https://gateway.example/silicon/v1".to_string()),
            use_proxy: false,
        }),
        ChannelType::Xai => ChannelConfig::Xai(KnownApiRootConfig::for_channel(ChannelType::Xai)),
        ChannelType::NewApi => ChannelConfig::NewApi(DeploymentRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                ChannelType::NewApi,
            ),
            base_url: "https://gateway.example/new-api".to_string(),
            use_proxy: true,
        }),
        _ => panic!("planner fixture only needs multi-generation channels"),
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

#[test]
fn r105_r109_static_candidates_exclude_disabled_apis_before_dispatch() {
    for (channel, disabled, expected_total) in [
        (ChannelType::Xai, ChannelApiId::Responses, 4),
        (ChannelType::NewApi, ChannelApiId::Responses, 8),
    ] {
        let mut provider = provider(channel);
        let default = ChannelApiId::ChatCompletions;
        provider
            .channel_config
            .set_generation_api_policy(
                cyder_domain::channel::GenerationApiPolicy::try_new(channel, default, [disabled])
                    .unwrap(),
            )
            .unwrap();
        let model = model();
        for is_stream in [false, true] {
            let set = evaluate_static_channel_apis(StaticChannelApiInput {
                provider: &provider,
                model: &model,
                request_patch_variants: &[],
                requested_patch_suffix: None,
                operation: RequestOperation::Conversation,
                is_stream,
            })
            .unwrap();
            assert_eq!(set.trace.len(), expected_total);
            assert_eq!(
                set.trace
                    .iter()
                    .find(|candidate| candidate.api.api_id == disabled)
                    .unwrap()
                    .disposition,
                ChannelCandidateDisposition::Disabled
            );
            assert!(
                set.candidates
                    .iter()
                    .all(|candidate| candidate.identity.api_id != disabled)
            );
            assert!(
                set.candidates
                    .iter()
                    .any(|candidate| candidate.identity.api_id == default)
            );
            assert!(
                set.trace
                    .iter()
                    .filter(
                        |candidate| candidate.disposition == ChannelCandidateDisposition::Eligible
                    )
                    .count()
                    >= 1
            );
        }
    }
}

#[test]
fn r105_r109_static_candidates_feed_frozen_protocol_default_and_remaining_selection() {
    use cyder_domain::request_evidence::{
        FrozenGenerationApiPolicy, FrozenGenerationSelection, GenerationCandidateDisposition,
        GenerationCandidateEvidence, GenerationCandidateExclusion, GenerationCandidateLoss,
        GenerationSelectionReason,
    };
    for (channel, protocol, expected, reason) in [
        (
            ChannelType::Xai,
            DownstreamProtocol::Responses,
            ChannelApiId::Responses,
            GenerationSelectionReason::ProtocolMatch,
        ),
        (
            ChannelType::Xai,
            DownstreamProtocol::Anthropic,
            ChannelApiId::Responses,
            GenerationSelectionReason::InstanceDefault,
        ),
        (
            ChannelType::NewApi,
            DownstreamProtocol::Openai,
            ChannelApiId::ChatCompletions,
            GenerationSelectionReason::ProtocolMatch,
        ),
        (
            ChannelType::NewApi,
            DownstreamProtocol::Responses,
            ChannelApiId::Responses,
            GenerationSelectionReason::ProtocolMatch,
        ),
        (
            ChannelType::NewApi,
            DownstreamProtocol::Anthropic,
            ChannelApiId::Messages,
            GenerationSelectionReason::ProtocolMatch,
        ),
        (
            ChannelType::NewApi,
            DownstreamProtocol::Gemini,
            ChannelApiId::GenerateContent,
            GenerationSelectionReason::ProtocolMatch,
        ),
    ] {
        let provider = provider(channel);
        let model = model();
        let set = evaluate_static_channel_apis(StaticChannelApiInput {
            provider: &provider,
            model: &model,
            request_patch_variants: &[],
            requested_patch_suffix: None,
            operation: RequestOperation::Conversation,
            is_stream: false,
        })
        .unwrap();
        let candidates = set
            .trace
            .iter()
            .filter(|candidate| {
                candidate
                    .request_contract
                    .implemented_operations()
                    .contains(&RequestOperation::Conversation)
            })
            .map(|candidate| GenerationCandidateEvidence {
                api_id: candidate.api.api_id,
                disposition: GenerationCandidateDisposition::Eligible {
                    loss: GenerationCandidateLoss::Lossless,
                },
            })
            .collect();
        let policy = FrozenGenerationApiPolicy::capture(
            provider.id,
            provider.version_id,
            channel,
            provider.channel_config.generation_api_policy().clone(),
        )
        .unwrap();
        let selected = FrozenGenerationSelection::try_new(
            policy,
            model.id,
            model.version_id,
            protocol,
            candidates,
        )
        .unwrap();
        assert_eq!(selected.selected_api(), expected);
        assert_eq!(selected.selection_reason(), reason);
    }

    let provider = provider(ChannelType::NewApi);
    let model = model();
    let set = evaluate_static_channel_apis(StaticChannelApiInput {
        provider: &provider,
        model: &model,
        request_patch_variants: &[],
        requested_patch_suffix: None,
        operation: RequestOperation::Conversation,
        is_stream: false,
    })
    .unwrap();
    let candidates = set
        .trace
        .iter()
        .filter(|candidate| {
            candidate
                .request_contract
                .implemented_operations()
                .contains(&RequestOperation::Conversation)
        })
        .map(|candidate| GenerationCandidateEvidence {
            api_id: candidate.api.api_id,
            disposition: if candidate.api.api_id == ChannelApiId::ChatCompletions {
                GenerationCandidateDisposition::Excluded {
                    reason: GenerationCandidateExclusion::SemanticRejected,
                }
            } else {
                GenerationCandidateDisposition::Eligible {
                    loss: GenerationCandidateLoss::Lossless,
                }
            },
        })
        .collect();
    let policy = FrozenGenerationApiPolicy::capture(
        provider.id,
        provider.version_id,
        provider.channel_type,
        provider.channel_config.generation_api_policy().clone(),
    )
    .unwrap();
    let selected = FrozenGenerationSelection::try_new(
        policy,
        model.id,
        model.version_id,
        DownstreamProtocol::Openai,
        candidates,
    )
    .unwrap();
    assert_eq!(selected.selected_api(), ChannelApiId::Responses);
    assert_eq!(
        selected.selection_reason(),
        GenerationSelectionReason::RemainingPriority
    );
}

fn conversation_body(protocol: DownstreamProtocol, stream: bool) -> Value {
    match protocol {
        DownstreamProtocol::Openai => serde_json::json!({
            "model":"public-model",
            "messages":[{"role":"user","content":"hi"}],
            "stream":stream
        }),
        DownstreamProtocol::Responses => serde_json::json!({
            "model":"public-model",
            "input":"hi",
            "stream":stream,
            "store":false
        }),
        DownstreamProtocol::Anthropic => serde_json::json!({
            "model":"public-model",
            "messages":[{"role":"user","content":"hi"}],
            "max_tokens":128,
            "stream":stream
        }),
        DownstreamProtocol::Gemini => serde_json::json!({
            "contents":[{"parts":[{"text":"hi"}]}],
            "generationConfig":{"candidateCount":1}
        }),
    }
}

fn model() -> CacheModel {
    CacheModel {
        id: 20,
        version_id: 21,
        provider_id: 10,
        model_name: "public-model".to_string(),
        real_model_name: Some("upstream-model".to_string()),
        capabilities: vec!["CONVERSATION".into(), "COUNT_TOKENS".into()],
        default_image_tool_model_id: None,
        billing_profiles: Vec::new(),
        is_enabled: true,
        is_direct_access_enabled: true,
    }
}

fn credential(form: ChannelCredentialForm) -> CacheProviderKey {
    CacheProviderKey {
        id: 30,
        provider_id: 10,
        credential_form: form,
        key_mask: "sk-test****test".to_string(),
        revision: 1,
        description: None,
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
        secret_ciphertext: vec![1],
        secret_nonce: vec![2],
        secret_format_version: 1,
        secret_key_fingerprint: "f".repeat(64),
    }
}

fn context() -> TransformContext {
    TransformContext::new(Arc::new(cyder_domain::id::IdGenerator::new(0)))
}

fn patch_variant(
    id: i64,
    placement: RequestPatchPlacement,
    target: &str,
    value_json: &str,
) -> CatalogRequestPatchVariant {
    CatalogRequestPatchVariant {
        id,
        version_id: id + 100,
        provider_id: 10,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id: None,
        suffix: None,
        enabled: true,
        expose_in_models: false,
        rules: vec![cyder_domain::request_patch::CatalogRequestPatchRule {
            variant_id: id,
            version_id: id + 100,
            ordinal: 1,
            placement,
            target: target.to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some(value_json.to_string()),
            description: None,
            created_at: 1,
            updated_at: 1,
        }],
    }
}

fn plan(
    channel_type: ChannelType,
    downstream_protocol: DownstreamProtocol,
    body: &Value,
    variants: &[CatalogRequestPatchVariant],
    suffix: Option<&str>,
) -> Result<ChannelApiPlan, ChannelPlanningError> {
    let provider = provider(channel_type);
    let model = model();
    let credentials = [credential(ChannelCredentialForm::ApiKey)];
    let context = context();
    plan_channel_api(ChannelPlanningInput {
        provider: &provider,
        model: &model,
        credentials: &credentials,
        request_patch_variants: variants,
        requested_patch_suffix: suffix,
        downstream_protocol,
        operation: RequestOperation::Conversation,
        request_body: Some(body),
        upstream_model: "upstream-model",
        is_stream: false,
        transform_context: &context,
    })
}

#[test]
fn openai_and_gemini_multi_entry_selection_uses_protocol_match_before_instance_default() {
    let openai_body =
        serde_json::json!({"model":"public-model","messages":[{"role":"user","content":"hi"}]});
    let openai = plan(
        ChannelType::Openai,
        DownstreamProtocol::Openai,
        &openai_body,
        &[],
        None,
    )
    .unwrap();
    assert_eq!(openai.identity().api_id, ChannelApiId::ChatCompletions);
    assert_eq!(
        openai.selection_reason(),
        ChannelApiSelectionReason::ProtocolMatch
    );
    assert_eq!(openai.counts().eligible_count, 2);

    let responses_body = serde_json::json!({"model":"public-model","input":"hi"});
    let responses = plan(
        ChannelType::Openai,
        DownstreamProtocol::Responses,
        &responses_body,
        &[],
        None,
    )
    .unwrap();
    assert_eq!(responses.identity().api_id, ChannelApiId::Responses);
    assert_eq!(
        responses.selection_reason(),
        ChannelApiSelectionReason::ProtocolMatch
    );

    let gemini_body = serde_json::json!({"contents":[{"role":"user","parts":[{"text":"hi"}]}]});
    let gemini = plan(
        ChannelType::Gemini,
        DownstreamProtocol::Gemini,
        &gemini_body,
        &[],
        None,
    )
    .unwrap();
    assert_eq!(gemini.identity().api_id, ChannelApiId::GenerateContent);
    assert_eq!(
        gemini.selection_reason(),
        ChannelApiSelectionReason::ProtocolMatch
    );
}

#[test]
fn deepseek_anthropic_web_search_uses_native_messages_api_without_conversion() {
    let body = serde_json::json!({
        "model":"deepseek/deepseek-flash",
        "max_tokens":4096,
        "messages":[{
            "role":"user",
            "content":[{"type":"text","text":"Perform a web search for the query: DeepSeek Harness DSH agent"}]
        }],
        "tools":[{
            "type":"web_search_20250305",
            "name":"web_search",
            "max_uses":5
        }]
    });

    let plan = plan(
        ChannelType::Deepseek,
        DownstreamProtocol::Anthropic,
        &body,
        &[],
        None,
    )
    .expect("DeepSeek supports Anthropic-native web search");

    assert_eq!(plan.identity().api_id, ChannelApiId::Messages);
    assert_eq!(
        plan.selection_reason(),
        ChannelApiSelectionReason::ProtocolMatch
    );
    let upstream = plan.generation_assessment().unwrap().payload();
    assert_eq!(upstream["model"], "upstream-model");
    assert_eq!(upstream["stream"], false);
    assert_eq!(upstream["messages"], body["messages"]);
    assert_eq!(upstream["tools"], body["tools"]);
}

#[test]
fn cliproxyapi_selection_is_frozen_for_all_protocols_and_stream_modes() {
    let provider = provider(ChannelType::Cliproxyapi);
    let model = model();
    let credentials = [credential(ChannelCredentialForm::ApiKey)];
    let context = context();
    let mut cells = 0;
    for (protocol, expected_api) in [
        (DownstreamProtocol::Openai, ChannelApiId::ChatCompletions),
        (DownstreamProtocol::Responses, ChannelApiId::Responses),
        (DownstreamProtocol::Anthropic, ChannelApiId::Messages),
        (DownstreamProtocol::Gemini, ChannelApiId::GenerateContent),
    ] {
        for is_stream in [false, true] {
            let body = conversation_body(protocol, is_stream);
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
            .unwrap_or_else(|error| panic!("{protocol:?}/{is_stream}: {error:?}"));
            assert_eq!(plan.identity().api_id, expected_api);
            assert_eq!(
                plan.selection_reason(),
                ChannelApiSelectionReason::ProtocolMatch
            );
            assert_eq!(plan.counts().total_count, 4);
            assert_eq!(plan.counts().eligible_count, 4);
            assert_eq!(plan.counts().protocol_match_count, 1);
            assert_eq!(
                plan.generation_selection().unwrap().selected_api(),
                expected_api
            );
            cells += 1;
        }
    }
    assert_eq!(cells, 8);
}

#[test]
fn cliproxyapi_disabled_protocol_match_uses_the_frozen_instance_default() {
    let mut provider = provider(ChannelType::Cliproxyapi);
    provider
        .channel_config
        .set_generation_api_policy(
            cyder_domain::channel::GenerationApiPolicy::try_new(
                ChannelType::Cliproxyapi,
                ChannelApiId::Messages,
                [ChannelApiId::Responses],
            )
            .unwrap(),
        )
        .unwrap();
    let model = model();
    let credentials = [credential(ChannelCredentialForm::ApiKey)];
    let context = context();
    let body = conversation_body(DownstreamProtocol::Responses, false);
    let plan = plan_channel_api(ChannelPlanningInput {
        provider: &provider,
        model: &model,
        credentials: &credentials,
        request_patch_variants: &[],
        requested_patch_suffix: None,
        downstream_protocol: DownstreamProtocol::Responses,
        operation: RequestOperation::Conversation,
        request_body: Some(&body),
        upstream_model: "upstream-model",
        is_stream: false,
        transform_context: &context,
    })
    .unwrap();
    assert_eq!(plan.identity().api_id, ChannelApiId::Messages);
    assert_eq!(
        plan.selection_reason(),
        ChannelApiSelectionReason::InstanceDefault
    );
    assert_eq!(
        plan.trace()
            .iter()
            .find(|candidate| candidate.api.api_id == ChannelApiId::Responses)
            .unwrap()
            .disposition,
        ChannelCandidateDisposition::Disabled
    );
}

#[test]
fn siliconflow_selection_honors_protocol_match_default_disable_and_unknown_models() {
    let mut provider = provider(ChannelType::Siliconflow);
    let mut model = model();
    model.real_model_name = Some("future-org/model-not-in-a-local-list".into());
    let credentials = [credential(ChannelCredentialForm::ApiKey)];
    let context = context();
    let cases = [
        (
            DownstreamProtocol::Openai,
            ChannelApiId::ChatCompletions,
            ChannelApiSelectionReason::ProtocolMatch,
        ),
        (
            DownstreamProtocol::Anthropic,
            ChannelApiId::Messages,
            ChannelApiSelectionReason::ProtocolMatch,
        ),
        (
            DownstreamProtocol::Responses,
            ChannelApiId::ChatCompletions,
            ChannelApiSelectionReason::InstanceDefault,
        ),
        (
            DownstreamProtocol::Gemini,
            ChannelApiId::ChatCompletions,
            ChannelApiSelectionReason::InstanceDefault,
        ),
    ];
    let mut cells = 0;
    for (protocol, expected_api, expected_reason) in cases {
        for is_stream in [false, true] {
            let body = conversation_body(protocol, is_stream);
            let plan = plan_channel_api(ChannelPlanningInput {
                provider: &provider,
                model: &model,
                credentials: &credentials,
                request_patch_variants: &[],
                requested_patch_suffix: None,
                downstream_protocol: protocol,
                operation: RequestOperation::Conversation,
                request_body: Some(&body),
                upstream_model: model.real_model_name.as_deref().unwrap(),
                is_stream,
                transform_context: &context,
            })
            .unwrap_or_else(|error| panic!("{protocol:?}/{is_stream}: {error:?}"));
            assert_eq!(plan.identity().api_id, expected_api);
            assert_eq!(plan.selection_reason(), expected_reason);
            assert_eq!(plan.counts().total_count, 2);
            assert_eq!(plan.counts().eligible_count, 2);
            cells += 1;
        }
    }
    assert_eq!(cells, 8);

    provider
        .channel_config
        .set_generation_api_policy(
            cyder_domain::channel::GenerationApiPolicy::try_new(
                ChannelType::Siliconflow,
                ChannelApiId::Messages,
                [ChannelApiId::ChatCompletions],
            )
            .unwrap(),
        )
        .unwrap();
    let body = conversation_body(DownstreamProtocol::Openai, false);
    let plan = plan_channel_api(ChannelPlanningInput {
        provider: &provider,
        model: &model,
        credentials: &credentials,
        request_patch_variants: &[],
        requested_patch_suffix: None,
        downstream_protocol: DownstreamProtocol::Openai,
        operation: RequestOperation::Conversation,
        request_body: Some(&body),
        upstream_model: model.real_model_name.as_deref().unwrap(),
        is_stream: false,
        transform_context: &context,
    })
    .unwrap();
    assert_eq!(plan.identity().api_id, ChannelApiId::Messages);
    assert_eq!(
        plan.selection_reason(),
        ChannelApiSelectionReason::InstanceDefault
    );
    assert_eq!(
        plan.trace()
            .iter()
            .find(|candidate| candidate.api.api_id == ChannelApiId::ChatCompletions)
            .unwrap()
            .disposition,
        ChannelCandidateDisposition::Disabled
    );
}

#[test]
fn sole_legal_protocol_match_carries_the_current_reason() {
    let body = serde_json::json!({
        "model":"public-model",
        "messages":[{"role":"assistant","content":"hi","name":"kept-only-by-native-openai"}]
    });
    let plan = plan(
        ChannelType::Openai,
        DownstreamProtocol::Openai,
        &body,
        &[],
        None,
    )
    .unwrap();
    assert_eq!(plan.identity().api_id, ChannelApiId::ChatCompletions);
    assert_eq!(
        plan.selection_reason(),
        ChannelApiSelectionReason::ProtocolMatch
    );
    assert_eq!(plan.counts().eligible_count, 1);
}

#[test]
fn explicit_suffix_requires_an_executable_variant_for_the_candidate_contract() {
    let body =
        serde_json::json!({"model":"public-model","messages":[{"role":"user","content":"hi"}]});
    let error = plan(
        ChannelType::Openai,
        DownstreamProtocol::Openai,
        &body,
        &[],
        Some("fast"),
    )
    .unwrap_err();
    assert_eq!(error.failure, ChannelPlanningFailure::InvalidPatch);
    assert_eq!(error.counts.eligible_count, 0);
}

#[test]
fn protected_model_stream_and_auth_patch_targets_fail_before_materialization() {
    let body =
        serde_json::json!({"model":"public-model","messages":[{"role":"user","content":"hi"}]});
    for channel_type in [ChannelType::OpenaiCompatible, ChannelType::Cliproxyapi] {
        for (index, placement, target, value_json) in [
            (1, RequestPatchPlacement::Body, "/model", "\"forged-model\""),
            (2, RequestPatchPlacement::Body, "/stream", "true"),
            (
                3,
                RequestPatchPlacement::Header,
                "authorization",
                "\"Bearer forged\"",
            ),
            (4, RequestPatchPlacement::Header, "x-api-key", "\"forged\""),
        ] {
            let variant = patch_variant(index, placement, target, value_json);
            let mut variants = vec![variant];
            if channel_type == ChannelType::Cliproxyapi {
                for (offset, contract) in [
                    ApiRequestContractId::Responses,
                    ApiRequestContractId::AnthropicMessages,
                    ApiRequestContractId::GeminiGenerateContent,
                ]
                .into_iter()
                .enumerate()
                {
                    let mut variant = patch_variant(
                        index + i64::try_from(offset).unwrap() + 10,
                        placement,
                        target,
                        value_json,
                    );
                    variant.request_contract = contract;
                    variants.push(variant);
                }
            }
            let error = plan(
                channel_type,
                DownstreamProtocol::Openai,
                &body,
                &variants,
                None,
            )
            .expect_err("protected Patch target must never reach materialization");
            assert_eq!(
                error.failure,
                ChannelPlanningFailure::InvalidPatch,
                "{channel_type:?}/{target}"
            );
            assert_eq!(error.counts.eligible_count, 0, "{channel_type:?}/{target}");
            assert!(error.trace.iter().any(|candidate| {
                candidate.request_contract == ApiRequestContractId::ChatCompletions
                    && candidate.disposition == ChannelCandidateDisposition::InvalidPatch
            }));
        }
    }
}

#[test]
fn incompatible_or_missing_credentials_fail_before_any_api_is_executable() {
    let provider = provider(ChannelType::Openai);
    let model = model();
    let credentials = [credential(ChannelCredentialForm::VertexServiceAccount)];
    let context = context();
    let body =
        serde_json::json!({"model":"public-model","messages":[{"role":"user","content":"hi"}]});
    let error = plan_channel_api(ChannelPlanningInput {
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
    .unwrap_err();
    assert_eq!(error.failure, ChannelPlanningFailure::CredentialUnavailable);
    assert_eq!(error.counts.compatible_credential_count, 0);
    assert!(error.generation_planning_failure.is_none());
    assert!(error.trace.iter().any(|candidate| {
        candidate.disposition == ChannelCandidateDisposition::CredentialUnavailable
    }));
}

#[test]
fn malformed_generation_body_has_no_legal_api_before_dispatch() {
    let body = serde_json::json!({"model":"public-model","messages":42,"input":42});
    let error = plan(
        ChannelType::Openai,
        DownstreamProtocol::Openai,
        &body,
        &[],
        None,
    )
    .unwrap_err();
    assert!(matches!(
        error.failure,
        ChannelPlanningFailure::UnsupportedRequestContract
            | ChannelPlanningFailure::CriticalSemanticMismatch
    ));
    assert_eq!(error.counts.eligible_count, 0);
    let proof = error
        .generation_planning_failure
        .as_ref()
        .expect("all rejected generation candidates freeze a failure proof");
    assert_eq!(proof.candidates().len(), 2);
    assert_eq!(proof.policy().provider_version_id(), 11);
    assert!(proof.candidates().iter().all(|candidate| matches!(
        candidate.disposition,
        GenerationCandidateDisposition::Excluded { .. }
    )));

    assert!(
        error
            .trace
            .iter()
            .all(|candidate| { candidate.disposition != ChannelCandidateDisposition::Eligible })
    );
}

#[test]
fn channel_without_the_requested_operation_rejects_before_candidate_ranking() {
    let provider = provider(ChannelType::Openai);
    let mut model = model();
    model.capabilities = vec!["CONVERSATION".into()];
    let credentials = [credential(ChannelCredentialForm::ApiKey)];
    let context = context();
    let error = plan_channel_api(ChannelPlanningInput {
        provider: &provider,
        model: &model,
        credentials: &credentials,
        request_patch_variants: &[],
        requested_patch_suffix: None,
        downstream_protocol: DownstreamProtocol::Gemini,
        operation: RequestOperation::CountTokens,
        request_body: None,
        upstream_model: "upstream-model",
        is_stream: false,
        transform_context: &context,
    })
    .unwrap_err();
    assert_eq!(error.failure, ChannelPlanningFailure::UnsupportedOperation);
    assert_eq!(error.counts.eligible_count, 0);
}

#[test]
fn utility_selection_is_unique_and_never_uses_generation_default() {
    let mut provider = provider(ChannelType::Gemini);
    let mut model = model();
    model.capabilities = vec!["COUNT_TOKENS".into()];
    let credentials = [credential(ChannelCredentialForm::ApiKey)];
    let context = context();
    let plan = plan_channel_api(ChannelPlanningInput {
        provider: &provider,
        model: &model,
        credentials: &credentials,
        request_patch_variants: &[],
        requested_patch_suffix: None,
        downstream_protocol: DownstreamProtocol::Gemini,
        operation: RequestOperation::CountTokens,
        request_body: None,
        upstream_model: "upstream-model",
        is_stream: false,
        transform_context: &context,
    })
    .unwrap();
    assert_eq!(plan.identity().api_id, ChannelApiId::CountTokens);
    assert_eq!(
        plan.request_contract(),
        ApiRequestContractId::GeminiCountTokens
    );
    assert_eq!(
        plan.selection_reason(),
        ChannelApiSelectionReason::OnlyLegalApi
    );

    provider.is_enabled = false;
    let error = plan_channel_api(ChannelPlanningInput {
        provider: &provider,
        model: &model,
        credentials: &credentials,
        request_patch_variants: &[],
        requested_patch_suffix: None,
        downstream_protocol: DownstreamProtocol::Gemini,
        operation: RequestOperation::CountTokens,
        request_body: None,
        upstream_model: "upstream-model",
        is_stream: false,
        transform_context: &context,
    })
    .unwrap_err();
    assert_eq!(error.failure, ChannelPlanningFailure::InstanceUnavailable);
}

#[test]
fn every_utility_selects_only_its_declared_channel_api_and_rejects_suffixes() {
    let context = context();
    let credentials = [credential(ChannelCredentialForm::ApiKey)];
    for (channel_type, capability, protocol, operation, expected_api) in [
        (
            ChannelType::Openai,
            "EMBEDDING",
            DownstreamProtocol::Openai,
            RequestOperation::Embedding,
            ChannelApiId::Embeddings,
        ),
        (
            ChannelType::Gemini,
            "EMBEDDING",
            DownstreamProtocol::Openai,
            RequestOperation::Embedding,
            ChannelApiId::OpenaiEmbeddings,
        ),
        (
            ChannelType::OpenaiCompatible,
            "RERANK",
            DownstreamProtocol::Openai,
            RequestOperation::Rerank,
            ChannelApiId::Rerank,
        ),
        (
            ChannelType::Gemini,
            "COUNT_TOKENS",
            DownstreamProtocol::Gemini,
            RequestOperation::CountTokens,
            ChannelApiId::CountTokens,
        ),
    ] {
        let provider = provider(channel_type);
        let mut model = model();
        model.capabilities = vec![capability.into()];
        let plan = plan_channel_api(ChannelPlanningInput {
            provider: &provider,
            model: &model,
            credentials: &credentials,
            request_patch_variants: &[],
            requested_patch_suffix: None,
            downstream_protocol: protocol,
            operation,
            request_body: None,
            upstream_model: "upstream-model",
            is_stream: false,
            transform_context: &context,
        })
        .unwrap();
        assert_eq!(plan.identity().api_id, expected_api);
        assert_eq!(
            plan.selection_reason(),
            ChannelApiSelectionReason::OnlyLegalApi
        );

        let error = plan_channel_api(ChannelPlanningInput {
            provider: &provider,
            model: &model,
            credentials: &credentials,
            request_patch_variants: &[],
            requested_patch_suffix: Some("fast"),
            downstream_protocol: protocol,
            operation,
            request_body: None,
            upstream_model: "upstream-model",
            is_stream: false,
            transform_context: &context,
        })
        .unwrap_err();
        assert_eq!(error.failure, ChannelPlanningFailure::InvalidPatch);
        assert_eq!(error.counts.eligible_count, 0);
    }
}

#[test]
fn explicit_diagnostic_api_validation_bypasses_only_enabled_selection_policy() {
    let mut provider = provider(ChannelType::Openai);
    if let ChannelConfig::Openai(config) = &mut provider.channel_config {
        config.generation_api_policy = cyder_domain::channel::GenerationApiPolicy::try_new(
            ChannelType::Openai,
            ChannelApiId::Responses,
            [ChannelApiId::ChatCompletions],
        )
        .unwrap();
    }
    provider.is_enabled = false;
    let mut model = model();
    model.is_enabled = false;
    let chat = ChannelApiIdentity {
        channel_type: ChannelType::Openai,
        api_id: ChannelApiId::ChatCompletions,
    };
    let explicit = evaluate_explicit_diagnostic_channel_api(
        &provider,
        &model,
        chat,
        RequestOperation::Conversation,
        false,
    )
    .unwrap();
    assert_eq!(explicit.identity, chat);
    assert_eq!(
        explicit.request_contract,
        ApiRequestContractId::ChatCompletions
    );

    assert_eq!(
        evaluate_static_channel_apis(StaticChannelApiInput {
            provider: &provider,
            model: &model,
            request_patch_variants: &[],
            requested_patch_suffix: None,
            operation: RequestOperation::Conversation,
            is_stream: false,
        })
        .unwrap_err()
        .failure,
        ChannelPlanningFailure::InstanceUnavailable
    );
    assert_eq!(
        evaluate_explicit_diagnostic_channel_api(
            &provider,
            &model,
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Embeddings,
            },
            RequestOperation::Conversation,
            false,
        ),
        Err(ChannelPlanningFailure::UnsupportedOperation)
    );
    assert_eq!(
        evaluate_explicit_diagnostic_channel_api(
            &provider,
            &model,
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Embeddings,
            },
            RequestOperation::Embedding,
            true,
        ),
        Err(ChannelPlanningFailure::UnsupportedRequestContract)
    );
    assert_eq!(
        evaluate_explicit_diagnostic_channel_api(
            &provider,
            &model,
            ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Rerank,
            },
            RequestOperation::Rerank,
            false,
        ),
        Err(ChannelPlanningFailure::NoLegalApi)
    );
}

#[test]
fn ranker_is_independent_of_candidate_iteration_order() {
    let policy = FrozenGenerationApiPolicy::capture(
        10,
        11,
        ChannelType::Openai,
        cyder_domain::channel::GenerationApiPolicy::initial(ChannelType::Openai),
    )
    .unwrap();
    let first = vec![
        GenerationCandidateEvidence {
            api_id: ChannelApiId::Responses,
            disposition: GenerationCandidateDisposition::Eligible {
                loss: GenerationCandidateLoss::Lossless,
            },
        },
        GenerationCandidateEvidence {
            api_id: ChannelApiId::ChatCompletions,
            disposition: GenerationCandidateDisposition::Eligible {
                loss: GenerationCandidateLoss::ControlledMinor,
            },
        },
    ];
    let mut second = first.clone();
    second.reverse();
    for candidates in [first, second] {
        let proof = FrozenGenerationSelection::try_new(
            policy.clone(),
            20,
            21,
            DownstreamProtocol::Openai,
            candidates,
        )
        .unwrap();
        assert_eq!(proof.selected_api(), ChannelApiId::ChatCompletions);
        assert_eq!(
            ChannelApiSelectionReason::from(proof.selection_reason()),
            ChannelApiSelectionReason::ProtocolMatch
        );
    }
}

#[test]
fn plan_debug_redacts_request_and_credential_material() {
    let body = serde_json::json!({"model":"secret-model-marker","messages":[{"role":"user","content":"secret-body-marker"}]});
    let plan = plan(
        ChannelType::Openai,
        DownstreamProtocol::Openai,
        &body,
        &[],
        None,
    )
    .unwrap();
    let debug = format!("{plan:?}");
    assert!(!debug.contains("secret-model-marker"));
    assert!(!debug.contains("secret-body-marker"));
    assert!(!debug.contains("ciphertext"));
    assert!(debug.contains("<redacted>"));
}

#[test]
fn planner_excludes_disabled_apis_before_assessment_and_freezes_instance_policy() {
    let mut provider = provider(ChannelType::Openai);
    provider
        .channel_config
        .set_generation_api_policy(
            cyder_domain::channel::GenerationApiPolicy::try_new(
                ChannelType::Openai,
                ChannelApiId::Responses,
                [ChannelApiId::ChatCompletions],
            )
            .unwrap(),
        )
        .unwrap();
    let model = model();
    let credentials = [credential(ChannelCredentialForm::ApiKey)];
    let context = context();
    let body = serde_json::json!({"model":"public","messages":[{"role":"user","content":"hi"}]});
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
    assert_eq!(plan.identity().api_id, ChannelApiId::Responses);
    assert_eq!(
        plan.selection_reason(),
        ChannelApiSelectionReason::InstanceDefault
    );
    let disabled = plan
        .trace()
        .iter()
        .find(|candidate| candidate.api.api_id == ChannelApiId::ChatCompletions)
        .unwrap();
    assert_eq!(disabled.disposition, ChannelCandidateDisposition::Disabled);
    assert_eq!(disabled.loss_level, None);
    let frozen = plan.generation_selection().unwrap().clone();
    assert_eq!(frozen.policy().provider_version_id(), 11);
    assert_eq!(frozen.candidates().len(), 2);
    provider.version_id = 12;
    provider
        .channel_config
        .set_generation_api_policy(cyder_domain::channel::GenerationApiPolicy::initial(
            ChannelType::Openai,
        ))
        .unwrap();
    assert_eq!(plan.generation_selection().unwrap(), &frozen);
    assert!(
        frozen
            .policy()
            .policy()
            .disabled_apis()
            .contains(&ChannelApiId::ChatCompletions)
    );
}

#[test]
fn planner_uses_configured_default_for_a_protocol_without_a_matching_api() {
    let mut provider = provider(ChannelType::Openai);
    provider
        .channel_config
        .set_generation_api_policy(
            cyder_domain::channel::GenerationApiPolicy::try_new(
                ChannelType::Openai,
                ChannelApiId::ChatCompletions,
                [],
            )
            .unwrap(),
        )
        .unwrap();
    let model = model();
    let credentials = [credential(ChannelCredentialForm::ApiKey)];
    let context = context();
    let body = serde_json::json!({"model":"public","max_tokens":128,"messages":[{"role":"user","content":"hi"}]});
    let plan = plan_channel_api(ChannelPlanningInput {
        provider: &provider,
        model: &model,
        credentials: &credentials,
        request_patch_variants: &[],
        requested_patch_suffix: None,
        downstream_protocol: DownstreamProtocol::Anthropic,
        operation: RequestOperation::Conversation,
        request_body: Some(&body),
        upstream_model: "upstream-model",
        is_stream: false,
        transform_context: &context,
    })
    .unwrap();
    assert_eq!(plan.identity().api_id, ChannelApiId::ChatCompletions);
    assert_eq!(
        plan.selection_reason(),
        ChannelApiSelectionReason::InstanceDefault
    );
    assert_eq!(
        plan.generation_selection()
            .unwrap()
            .policy()
            .policy()
            .default_api(),
        ChannelApiId::ChatCompletions
    );
}

#[test]
fn planner_uses_remaining_loss_and_explicit_priority_after_default_patch_exclusion() {
    let source = DownstreamProtocol::Gemini;
    let body = serde_json::json!({"contents":[{"parts":[{"text":"hi"}]}]});
    let mut messages = patch_variant(1, RequestPatchPlacement::Header, "x-fixture", "\"kept\"");
    messages.request_contract = ApiRequestContractId::AnthropicMessages;
    messages.suffix = Some("remaining".into());
    let mut responses = messages.clone();
    responses.id = 2;
    responses.version_id = 102;
    responses.request_contract = ApiRequestContractId::Responses;
    for rule in &mut responses.rules {
        rule.variant_id = responses.id;
        rule.version_id = responses.version_id;
    }
    for variants in [
        vec![messages.clone()],
        vec![responses.clone(), messages.clone()],
        vec![messages, responses],
    ] {
        let candidate_count = variants.len();
        let result = plan(
            ChannelType::Deepseek,
            source,
            &body,
            &variants,
            Some("remaining"),
        )
        .unwrap();
        assert_eq!(
            result.identity().api_id,
            if candidate_count == 1 {
                ChannelApiId::Messages
            } else {
                ChannelApiId::Responses
            }
        );
        assert_eq!(
            result.selection_reason(),
            if candidate_count == 1 {
                ChannelApiSelectionReason::RemainingLowestLoss
            } else {
                ChannelApiSelectionReason::RemainingPriority
            }
        );
        assert_eq!(result.generation_selection().unwrap().candidates().len(), 3);
        assert_eq!(result.counts().total_count, 3);
        assert!(result.trace().iter().any(|candidate| candidate.api.api_id
            == ChannelApiId::ChatCompletions
            && candidate.disposition == ChannelCandidateDisposition::InvalidPatch));
    }
}
