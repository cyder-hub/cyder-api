use std::sync::Arc;

use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelApiId, ChannelConfig,
        ChannelCredentialForm, ChannelType, CompatibleApiRootConfig, KnownApiRootConfig,
    },
    enums::{
        BillingMode, ModelKind, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement,
    },
    request_evidence::ChannelApiSelectionReason,
    request_patch::CatalogRequestPatchVariant,
};

use super::*;

fn provider(channel_type: ChannelType) -> CacheProvider {
    let channel_config = match channel_type {
        ChannelType::Openai => ChannelConfig::Openai(KnownApiRootConfig::default()),
        ChannelType::Gemini => ChannelConfig::Gemini(KnownApiRootConfig::default()),
        ChannelType::OpenaiCompatible => ChannelConfig::OpenaiCompatible(CompatibleApiRootConfig {
            base_url: "https://upstream.example/v1".to_string(),
            use_proxy: false,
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

fn credential(form: ChannelCredentialForm) -> CacheProviderKey {
    CacheProviderKey {
        id: 30,
        provider_id: 10,
        credential_form: form,
        key_prefix: "sk-test".to_string(),
        key_last4: "test".to_string(),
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
        operation: RequestOperation::Generation,
        request_body: Some(body),
        upstream_model: "upstream-model",
        is_stream: false,
        transform_context: &context,
    })
}

#[test]
fn openai_and_gemini_multi_entry_selection_is_semantic_then_protocol_then_default() {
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
fn lowest_loss_precedes_same_protocol_and_channel_default() {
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
        ChannelApiSelectionReason::OnlyLegalApi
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
        let error = plan(
            ChannelType::OpenaiCompatible,
            DownstreamProtocol::Openai,
            &body,
            &[variant],
            None,
        )
        .expect_err("protected Patch target must never reach materialization");
        assert_eq!(
            error.failure,
            ChannelPlanningFailure::InvalidPatch,
            "{target}"
        );
        assert_eq!(error.counts.eligible_count, 0, "{target}");
        assert!(error.trace.iter().any(|candidate| {
            candidate.request_contract == ApiRequestContractId::ChatCompletions
                && candidate.disposition == ChannelCandidateDisposition::InvalidPatch
        }));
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
        operation: RequestOperation::Generation,
        request_body: Some(&body),
        upstream_model: "upstream-model",
        is_stream: false,
        transform_context: &context,
    })
    .unwrap_err();
    assert_eq!(error.failure, ChannelPlanningFailure::CredentialUnavailable);
    assert_eq!(error.counts.compatible_credential_count, 0);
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
    model.model_kind = ModelKind::Chat;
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
    model.model_kind = ModelKind::Chat;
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
    for (channel_type, model_kind, protocol, operation, expected_api) in [
        (
            ChannelType::Openai,
            ModelKind::Embedding,
            DownstreamProtocol::Openai,
            RequestOperation::Embedding,
            ChannelApiId::Embeddings,
        ),
        (
            ChannelType::Gemini,
            ModelKind::Embedding,
            DownstreamProtocol::Openai,
            RequestOperation::Embedding,
            ChannelApiId::OpenaiEmbeddings,
        ),
        (
            ChannelType::OpenaiCompatible,
            ModelKind::Rerank,
            DownstreamProtocol::Openai,
            RequestOperation::Rerank,
            ChannelApiId::Rerank,
        ),
        (
            ChannelType::Gemini,
            ModelKind::Chat,
            DownstreamProtocol::Gemini,
            RequestOperation::CountTokens,
            ChannelApiId::CountTokens,
        ),
    ] {
        let provider = provider(channel_type);
        let mut model = model();
        model.model_kind = model_kind;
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
fn ranker_is_independent_of_candidate_iteration_order() {
    fn candidate(
        id: ChannelApiId,
        contract: ApiRequestContractId,
        default: bool,
    ) -> EligibleCandidate {
        EligibleCandidate {
            identity: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: id,
            },
            request_contract: contract,
            loss_level: GenerationLossLevel::Lossless,
            is_default_generation: default,
            request_patch: None,
            generation_assessment: None,
            generation_summary: None,
        }
    }
    let first = vec![
        candidate(
            ChannelApiId::Responses,
            ApiRequestContractId::Responses,
            true,
        ),
        candidate(
            ChannelApiId::ChatCompletions,
            ApiRequestContractId::ChatCompletions,
            false,
        ),
    ];
    let second = vec![
        candidate(
            ChannelApiId::ChatCompletions,
            ApiRequestContractId::ChatCompletions,
            false,
        ),
        candidate(
            ChannelApiId::Responses,
            ApiRequestContractId::Responses,
            true,
        ),
    ];
    let (first_index, first_reason) = select_candidate(&first, UpstreamProtocol::Gemini).unwrap();
    let (second_index, second_reason) =
        select_candidate(&second, UpstreamProtocol::Gemini).unwrap();
    assert_eq!(first[first_index].identity.api_id, ChannelApiId::Responses);
    assert_eq!(
        second[second_index].identity.api_id,
        ChannelApiId::Responses
    );
    assert_eq!(first_reason, ChannelApiSelectionReason::ChannelDefault);
    assert_eq!(second_reason, ChannelApiSelectionReason::ChannelDefault);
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
