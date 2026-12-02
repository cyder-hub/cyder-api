use std::collections::BTreeSet;

use crate::{
    channel::{ChannelApiId, ChannelType},
    cost::rate_card::CurrencyCode,
    enums::RequestRecordStatus,
    model::{ModelCapability, ModelCapabilitySet},
};

use super::*;

fn capabilities(values: &[ModelCapability]) -> ModelCapabilitySet {
    ModelCapabilitySet::try_from_vec(values.to_vec()).unwrap()
}

fn api(channel: ChannelType, api: ChannelApiId) -> &'static crate::channel::ChannelApiDefinition {
    channel.definition().api(api).unwrap()
}

#[test]
fn native_image_diagnostics_follow_the_selected_api_and_binding() {
    let image = capabilities(&[
        ModelCapability::Conversation,
        ModelCapability::ConversationImageOutput,
        ModelCapability::HostedImageTool,
    ]);
    let case = |channel, api_id, case_id, binding| {
        evaluate_advanced_cases_for_channel(
            channel,
            api(channel, api_id),
            &image,
            DiagnosticDependencyContext {
                conversation_image_requires_hosted_tool: binding,
                default_hosted_image_tool_available: !binding,
                ..Default::default()
            },
        )
        .into_iter()
        .find(|entry| entry.case_id == case_id)
        .unwrap()
        .applicability
    };
    assert!(
        case(
            ChannelType::Xai,
            ChannelApiId::Responses,
            DiagnosticCaseId::HostedImageTool,
            false
        )
        .is_executable()
    );
    assert_eq!(
        case(
            ChannelType::Xai,
            ChannelApiId::ChatCompletions,
            DiagnosticCaseId::ConversationImageOutput,
            false
        ),
        CaseApplicability::Excluded(PlanExclusionReason::ApiOperationUnsupported)
    );
    assert_eq!(
        case(
            ChannelType::Xai,
            ChannelApiId::Responses,
            DiagnosticCaseId::ConversationImageOutput,
            true
        ),
        CaseApplicability::Excluded(PlanExclusionReason::DefaultHostedImageToolRequired)
    );
    for api_id in [ChannelApiId::ChatCompletions, ChannelApiId::GenerateContent] {
        assert!(
            case(
                ChannelType::NewApi,
                api_id,
                DiagnosticCaseId::ConversationImageOutput,
                false
            )
            .is_executable()
        );
    }
    assert_eq!(
        case(
            ChannelType::NewApi,
            ChannelApiId::Messages,
            DiagnosticCaseId::ConversationImageOutput,
            false
        ),
        CaseApplicability::Excluded(PlanExclusionReason::ApiOperationUnsupported)
    );
}

#[test]
fn registry_is_closed_and_quick_priority_matches_the_product_contract() {
    assert_eq!(DiagnosticCaseId::ALL.len(), DIAGNOSTIC_CASES.len());
    assert_eq!(DiagnosticCaseId::ALL.len(), 14);
    let ids = DIAGNOSTIC_CASES
        .iter()
        .map(|definition| definition.id)
        .collect::<BTreeSet<_>>();
    assert_eq!(ids.len(), DIAGNOSTIC_CASES.len());
    assert!(!format!("{ids:?}").contains("Structured"));

    let all = capabilities(&ModelCapability::ALL);
    assert_eq!(
        quick_case(&all),
        Some(DiagnosticCaseId::ConversationTextNonStreaming)
    );
    let without_conversation = capabilities(&[
        ModelCapability::Embedding,
        ModelCapability::Rerank,
        ModelCapability::CountTokens,
        ModelCapability::ImageGeneration,
        ModelCapability::ImageEdit,
        ModelCapability::HostedImageTool,
    ]);
    assert_eq!(
        quick_case(&without_conversation),
        Some(DiagnosticCaseId::EmbeddingBasic)
    );
    for (capability, expected) in [
        (ModelCapability::Rerank, DiagnosticCaseId::RerankBasic),
        (
            ModelCapability::CountTokens,
            DiagnosticCaseId::CountTokensBasic,
        ),
        (
            ModelCapability::ImageGeneration,
            DiagnosticCaseId::ImageGeneration,
        ),
        (ModelCapability::ImageEdit, DiagnosticCaseId::ImageEdit),
        (
            ModelCapability::HostedImageTool,
            DiagnosticCaseId::HostedImageTool,
        ),
    ] {
        assert_eq!(quick_case(&capabilities(&[capability])), Some(expected));
    }
    assert_eq!(quick_case(&ModelCapabilitySet::default()), None);
}

#[test]
fn disabled_object_rules_distinguish_individual_bulk_and_automatic_selection() {
    let disabled = DiagnosticObjectState::saved(false);
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::ModelQuick,
            DiagnosticTargetRole::Provider,
            disabled,
        ),
        CaseApplicability::Executable
    );
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::ModelQuick,
            DiagnosticTargetRole::Model,
            disabled,
        ),
        CaseApplicability::Executable
    );
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::AllModels,
            DiagnosticTargetRole::Model,
            disabled,
        ),
        CaseApplicability::Excluded(PlanExclusionReason::ModelDisabledForBulk)
    );
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::CredentialQuick,
            DiagnosticTargetRole::Credential,
            disabled,
        ),
        CaseApplicability::Executable
    );
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::AllCredentials,
            DiagnosticTargetRole::Credential,
            disabled,
        ),
        CaseApplicability::Excluded(PlanExclusionReason::CredentialDisabledForBulk)
    );
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::ModelAdvanced,
            DiagnosticTargetRole::AutomaticallySelectedCredential,
            disabled,
        ),
        CaseApplicability::Excluded(PlanExclusionReason::CredentialDisabledForModel)
    );
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::CredentialQuick,
            DiagnosticTargetRole::ReferenceModel,
            disabled,
        ),
        CaseApplicability::Excluded(PlanExclusionReason::ReferenceModelDisabled)
    );
}

#[test]
fn missing_deleted_and_wrong_credential_form_are_typed_before_execution() {
    let missing = DiagnosticObjectState {
        saved: false,
        deleted: false,
        enabled: true,
        credential_form_matches: true,
    };
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::ModelQuick,
            DiagnosticTargetRole::Model,
            missing,
        ),
        CaseApplicability::Excluded(PlanExclusionReason::TargetNotSaved)
    );
    let deleted = DiagnosticObjectState {
        saved: true,
        deleted: true,
        ..missing
    };
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::ModelAdvanced,
            DiagnosticTargetRole::Model,
            deleted,
        ),
        CaseApplicability::Excluded(PlanExclusionReason::TargetDeleted)
    );
    let wrong_form = DiagnosticObjectState {
        saved: true,
        deleted: false,
        enabled: true,
        credential_form_matches: false,
    };
    assert_eq!(
        evaluate_target(
            DiagnosticEntryKind::CredentialQuick,
            DiagnosticTargetRole::Credential,
            wrong_form,
        ),
        CaseApplicability::Excluded(PlanExclusionReason::CredentialFormMismatch)
    );
}

#[test]
fn mode_prerequisites_require_reference_model_matching_and_one_advanced_credential() {
    let base = PlanPrerequisites {
        matching_credential_count: 1,
        selected_credential_count: 1,
        reference_model_selected: true,
        reference_model_has_quick_case: true,
    };
    assert_eq!(
        evaluate_plan_prerequisites(DiagnosticEntryKind::ModelQuick, base),
        CaseApplicability::Executable
    );
    assert_eq!(
        evaluate_plan_prerequisites(
            DiagnosticEntryKind::AllModels,
            PlanPrerequisites {
                matching_credential_count: 0,
                ..base
            },
        ),
        CaseApplicability::Excluded(PlanExclusionReason::MatchingCredentialRequired)
    );
    for selected_credential_count in [0, 2] {
        assert_eq!(
            evaluate_plan_prerequisites(
                DiagnosticEntryKind::ModelAdvanced,
                PlanPrerequisites {
                    selected_credential_count,
                    ..base
                },
            ),
            CaseApplicability::Excluded(PlanExclusionReason::ExactlyOneCredentialRequired)
        );
    }
    assert_eq!(
        evaluate_plan_prerequisites(
            DiagnosticEntryKind::CredentialQuick,
            PlanPrerequisites {
                reference_model_selected: false,
                ..base
            },
        ),
        CaseApplicability::Excluded(PlanExclusionReason::ReferenceModelRequired)
    );
    assert_eq!(
        evaluate_plan_prerequisites(
            DiagnosticEntryKind::AllCredentials,
            PlanPrerequisites {
                reference_model_has_quick_case: false,
                ..base
            },
        ),
        CaseApplicability::Excluded(PlanExclusionReason::NoApplicableQuickCase)
    );
}

#[test]
fn conversation_defaults_are_four_cases_and_six_requests_while_all_is_ten() {
    let evaluations = evaluate_advanced_cases(
        api(ChannelType::Openrouter, ChannelApiId::ChatCompletions),
        &capabilities(&[ModelCapability::Conversation]),
        DiagnosticDependencyContext::default(),
    );
    let defaults = default_selected_cases(&evaluations);
    assert_eq!(defaults.len(), 4);
    let estimate = estimate_advanced_plan(&evaluations, &defaults).unwrap();
    assert_eq!(estimate.executable_case_count, 4);
    assert_eq!(estimate.max_requests, 6);

    let all = DiagnosticCaseId::ALL.into_iter().collect::<BTreeSet<_>>();
    let estimate = estimate_advanced_plan(&evaluations, &all).unwrap();
    assert_eq!(estimate.executable_case_count, 7);
    assert_eq!(estimate.max_requests, 10);
    assert_eq!(estimate.involved_images(), 1);
}

#[test]
fn non_conversation_defaults_and_image_counts_follow_declared_capabilities() {
    let model = capabilities(&[
        ModelCapability::Embedding,
        ModelCapability::Rerank,
        ModelCapability::ImageGeneration,
        ModelCapability::ImageEdit,
    ]);
    let embedding = evaluate_advanced_cases(
        api(ChannelType::Siliconflow, ChannelApiId::Embeddings),
        &model,
        DiagnosticDependencyContext::default(),
    );
    let defaults = default_selected_cases(&embedding);
    assert_eq!(defaults, BTreeSet::from([DiagnosticCaseId::EmbeddingBasic]));
    assert_eq!(
        estimate_advanced_plan(&embedding, &defaults)
            .unwrap()
            .max_requests,
        1
    );

    let images = evaluate_advanced_cases(
        api(ChannelType::Siliconflow, ChannelApiId::ImagesGenerations),
        &model,
        DiagnosticDependencyContext::default(),
    );
    assert_eq!(
        estimate_advanced_plan(&images, &default_selected_cases(&images)),
        Err(DiagnosticPlanError::NoExecutableCases),
        "pure image advanced diagnostics initially select no costly image cases"
    );
    let selected = BTreeSet::from([
        DiagnosticCaseId::ImageGeneration,
        DiagnosticCaseId::ImageEdit,
    ]);
    let estimate = estimate_advanced_plan(&images, &selected).unwrap();
    assert_eq!(estimate.max_requests, 2);
    assert_eq!(estimate.input_images, 1);
    assert_eq!(estimate.output_images, 2);
    assert_eq!(estimate.involved_images(), 3);
}

#[test]
fn applicability_keeps_capability_api_streaming_and_dependency_reasons_distinct() {
    let conversation = capabilities(&[ModelCapability::Conversation]);
    let count_tokens = evaluate_advanced_cases(
        api(ChannelType::Gemini, ChannelApiId::CountTokens),
        &conversation,
        DiagnosticDependencyContext::default(),
    );
    let text = count_tokens
        .iter()
        .find(|case| case.case_id == DiagnosticCaseId::ConversationTextNonStreaming)
        .unwrap();
    assert_eq!(
        text.applicability,
        CaseApplicability::Excluded(PlanExclusionReason::ApiOperationUnsupported)
    );
    let embedding = count_tokens
        .iter()
        .find(|case| case.case_id == DiagnosticCaseId::EmbeddingBasic)
        .unwrap();
    assert_eq!(
        embedding.applicability,
        CaseApplicability::Excluded(PlanExclusionReason::CapabilityNotDeclared)
    );

    let mut non_streaming_api = *api(ChannelType::Openrouter, ChannelApiId::ChatCompletions);
    non_streaming_api.supports_streaming = false;
    let non_streaming = evaluate_advanced_cases(
        &non_streaming_api,
        &conversation,
        DiagnosticDependencyContext {
            api_disabled_by_policy: true,
            ..DiagnosticDependencyContext::default()
        },
    );
    assert_eq!(
        non_streaming
            .iter()
            .find(|case| case.case_id == DiagnosticCaseId::ConversationTextNonStreaming)
            .unwrap()
            .applicability,
        CaseApplicability::Executable,
        "a policy-disabled API remains explicitly selectable for advanced diagnostics"
    );
    assert_eq!(
        non_streaming
            .iter()
            .find(|case| case.case_id == DiagnosticCaseId::ConversationTextStreaming)
            .unwrap()
            .applicability,
        CaseApplicability::Excluded(PlanExclusionReason::StreamingUnsupported)
    );

    let hosted = capabilities(&[ModelCapability::HostedImageTool]);
    let missing_host = evaluate_advanced_cases(
        api(ChannelType::Openrouter, ChannelApiId::ChatCompletions),
        &hosted,
        DiagnosticDependencyContext {
            hosted_image_host: HostedImageHostAvailability::Missing,
            ..DiagnosticDependencyContext::default()
        },
    );
    assert_eq!(
        missing_host
            .iter()
            .find(|case| case.case_id == DiagnosticCaseId::HostedImageTool)
            .unwrap()
            .applicability,
        CaseApplicability::Excluded(PlanExclusionReason::HostedImageHostRequired)
    );

    let image_output = capabilities(&[
        ModelCapability::Conversation,
        ModelCapability::ConversationImageOutput,
    ]);
    let missing_tool = evaluate_advanced_cases(
        api(ChannelType::Cliproxyapi, ChannelApiId::Responses),
        &image_output,
        DiagnosticDependencyContext {
            conversation_image_requires_hosted_tool: true,
            default_hosted_image_tool_available: false,
            ..DiagnosticDependencyContext::default()
        },
    );
    assert_eq!(
        missing_tool
            .iter()
            .find(|case| case.case_id == DiagnosticCaseId::ConversationImageOutput)
            .unwrap()
            .applicability,
        CaseApplicability::Excluded(PlanExclusionReason::DefaultHostedImageToolRequired)
    );

    let missing_billing = evaluate_advanced_cases(
        api(ChannelType::Openrouter, ChannelApiId::ChatCompletions),
        &conversation,
        DiagnosticDependencyContext {
            billing_profile_available: false,
            ..DiagnosticDependencyContext::default()
        },
    );
    assert_eq!(
        missing_billing
            .iter()
            .find(|case| case.case_id == DiagnosticCaseId::ConversationTextNonStreaming)
            .unwrap()
            .applicability,
        CaseApplicability::Excluded(PlanExclusionReason::BillingProfileMissing)
    );
}

#[test]
fn execution_assertion_and_request_status_are_independent() {
    let result = DiagnosticCaseResult {
        status: DiagnosticExecutionStatus::Failed,
        request_statuses: vec![RequestRecordStatus::Success],
        assertion_status: DiagnosticAssertionStatus::Failed,
        cost: DiagnosticCostSummary::from_components(&[]).unwrap(),
    };
    assert!(!result.passed());
    assert_eq!(result.request_statuses, [RequestRecordStatus::Success]);
    assert_eq!(result.assertion_status, DiagnosticAssertionStatus::Failed);
}

#[test]
fn exact_cost_summary_separates_currencies_unknowns_and_request_sources() {
    let usd = CurrencyCode::parse("USD").unwrap();
    let cny = CurrencyCode::parse("CNY").unwrap();
    let summary = DiagnosticCostSummary::from_components(&[
        DiagnosticCostComponent {
            request_id: "req-2".to_owned(),
            source: DiagnosticCostSource::Primary,
            currency: Some(usd.clone()),
            amount_picos: Some(i64::MAX),
            pricing_complete: true,
        },
        DiagnosticCostComponent {
            request_id: "req-1".to_owned(),
            source: DiagnosticCostSource::HostedImageTool,
            currency: Some(usd.clone()),
            amount_picos: Some(i64::MAX),
            pricing_complete: false,
        },
        DiagnosticCostComponent {
            request_id: "req-1".to_owned(),
            source: DiagnosticCostSource::Primary,
            currency: Some(cny.clone()),
            amount_picos: Some(0),
            pricing_complete: true,
        },
        DiagnosticCostComponent {
            request_id: "req-3".to_owned(),
            source: DiagnosticCostSource::Primary,
            currency: None,
            amount_picos: None,
            pricing_complete: false,
        },
    ])
    .unwrap();
    assert_eq!(summary.completeness, CostCompleteness::Partial);
    assert_eq!(summary.unknown_component_count, 1);
    assert_eq!(summary.incomplete_component_count, 1);
    assert_eq!(summary.request_ids, ["req-1", "req-2", "req-3"]);
    assert_eq!(summary.known_totals.len(), 2);
    assert_eq!(
        summary
            .known_totals
            .iter()
            .find(|total| total.currency == usd)
            .unwrap()
            .amount_picos
            .get(),
        i128::from(i64::MAX) * 2
    );
    assert_eq!(
        serde_json::to_value(&summary).unwrap()["known_totals"][1]["amount_picos"],
        (i128::from(i64::MAX) * 2).to_string()
    );

    let unknown = DiagnosticCostSummary::from_components(&[DiagnosticCostComponent {
        request_id: "req-u".to_owned(),
        source: DiagnosticCostSource::Primary,
        currency: None,
        amount_picos: None,
        pricing_complete: false,
    }])
    .unwrap();
    assert_eq!(unknown.completeness, CostCompleteness::Unknown);
    assert!(unknown.known_totals.is_empty());
}

#[test]
fn exact_picos_json_is_string_only_canonical_and_non_negative() {
    assert_eq!(
        serde_json::to_string(&ExactPicos::try_new(9_007_199_254_740_992).unwrap()).unwrap(),
        r#""9007199254740992""#
    );
    assert_eq!(
        serde_json::from_str::<ExactPicos>(r#""0""#).unwrap(),
        ExactPicos::ZERO
    );
    for invalid in [r#"0"#, r#""01""#, r#""-1""#, r#""1.0""#] {
        assert!(
            serde_json::from_str::<ExactPicos>(invalid).is_err(),
            "{invalid}"
        );
    }
}
