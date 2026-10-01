use super::*;
use cyder_domain::{
    channel::{
        ApiRequestContractId, CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelApiId, ChannelConfig,
        ChannelType, KnownApiRootConfig,
    },
    enums::{ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement},
    request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
    user_group::{
        GroupAction, GroupModelRule, GroupRuleTarget, UserGroup, UserGroupMember, UserGroupState,
        UserModelAccessPolicy,
    },
};

#[test]
fn group_explanation_matches_every_final_authorization_result() {
    for physical in [
        LayerDecision::ExplicitDeny,
        LayerDecision::ExplicitAllow,
        LayerDecision::DefaultAllow,
        LayerDecision::Deny,
    ] {
        for logical in [
            None,
            Some(LayerDecision::ExplicitDeny),
            Some(LayerDecision::ExplicitAllow),
            Some(LayerDecision::DefaultAllow),
            Some(LayerDecision::Deny),
        ] {
            let decision = ModelAccessDecision { physical, logical };
            let reason = group_reason(decision);
            assert_eq!(
                decision.is_allowed(),
                matches!(
                    reason,
                    AvailabilityReasonCode::GroupAccessAllowedByRule
                        | AvailabilityReasonCode::GroupAccessAllowedByDefault
                ),
                "{decision:?}: {reason:?}"
            );
        }
    }
}

fn public_name(
    logical_model_id: i64,
    base_name: &str,
    suffix: Option<&str>,
) -> LogicalPublicNameEntry {
    LogicalPublicNameEntry {
        public_name: suffix.map_or_else(
            || base_name.to_string(),
            |suffix| format!("{base_name}-{suffix}"),
        ),
        logical_model_id,
        base_name: base_name.to_string(),
        suffix: suffix.map(str::to_string),
        provenance: Vec::new(),
    }
}

fn catalog(channel_type: ChannelType) -> CacheModelsCatalog {
    let channel_config = match channel_type {
        ChannelType::Openai => ChannelConfig::Openai(KnownApiRootConfig::default()),
        ChannelType::Gemini => ChannelConfig::Gemini(KnownApiRootConfig::for_channel(
            cyder_domain::channel::ChannelType::Gemini,
        )),
        _ => panic!("fixture only needs OpenAI and Gemini"),
    };
    CacheModelsCatalog {
        providers: vec![CacheProvider {
            id: 1,
            version_id: 10,
            provider_key: "provider".to_string(),
            name: "Provider".to_string(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            channel_type,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config,
            is_enabled: true,
        }],
        models: vec![CacheModel {
            id: 3,
            version_id: 30,
            provider_id: 1,
            model_name: "physical-chat".to_string(),
            real_model_name: None,
            capabilities: vec!["CONVERSATION".into()],
            default_image_tool_model_id: None,
            billing_profiles: Vec::new(),
            is_enabled: true,
            is_direct_access_enabled: false,
        }],
        logical_models: vec![CacheLogicalModel {
            id: 41,
            version_id: 410,
            name: "public-chat".to_string(),
            target_model_id: 3,
            capability_policy: "FOLLOW_TARGET".into(),
            declared_capabilities: Vec::new(),
            is_enabled: true,
            revision: 7,
        }],
        logical_public_names: vec![
            public_name(41, "public-chat", None),
            public_name(41, "public-chat", Some("fast")),
        ],
        request_patch_variants: Vec::new(),
    }
}

fn patch_variant(
    id: i64,
    contract: ApiRequestContractId,
    suffix: Option<&str>,
    exposed: bool,
) -> CatalogRequestPatchVariant {
    CatalogRequestPatchVariant {
        id,
        version_id: id * 10,
        provider_id: 1,
        request_contract: contract,
        model_id: Some(3),
        suffix: suffix.map(str::to_string),
        enabled: true,
        expose_in_models: exposed,
        rules: vec![CatalogRequestPatchRule {
            variant_id: id,
            version_id: id * 10,
            ordinal: 1,
            placement: RequestPatchPlacement::Header,
            target: "x-static-test".to_string(),
            operation: RequestPatchOperation::Set,
            value_json: Some("\"value\"".to_string()),
            description: None,
            created_at: 1,
            updated_at: 1,
        }],
    }
}

fn api_key(is_enabled: bool, expires_at: Option<i64>) -> CacheApiKey {
    CacheApiKey {
        id: 90,
        version_id: 900,
        credential_id: 901,
        revision: 0,
        api_key_hash: "not-read".to_string(),
        key_prefix: "prefix".to_string(),
        key_last4: "last4".to_string(),
        name: "operator-key".to_string(),
        description: None,
        is_enabled,
        expires_at,
        rate_limit_rpm: Some(1),
        max_concurrent_requests: Some(1),
        quota_daily_requests: Some(1),
        quota_daily_tokens: Some(1),
        quota_monthly_tokens: Some(1),
    }
}

fn evaluate(
    catalog: &CacheModelsCatalog,
    public_name_index: usize,
    cell: AvailabilityCellKey,
    api_key: Option<&CacheApiKey>,
) -> ModelAvailabilityEvaluation {
    evaluate_with_group(
        catalog,
        public_name_index,
        cell,
        api_key,
        GroupAction::Allow,
    )
}

fn group_snapshot(default_action: GroupAction) -> GroupAccessSnapshot {
    GroupAccessSnapshot {
        policy: UserModelAccessPolicy {
            default_group_id: None,
            access_revision: 1,
            updated_at: 0,
        },
        groups: vec![UserGroup {
            state: UserGroupState {
                id: 5,
                name: "explicit-test-group".into(),
                description: None,
                default_action,
                is_enabled: true,
                revision: 0,
                created_at: 0,
                updated_at: 0,
                deleted_at: None,
            },
            rules: Vec::new(),
        }],
        members: vec![UserGroupMember {
            user_id: 7,
            group_id: 5,
        }],
    }
}

fn evaluate_with_group(
    catalog: &CacheModelsCatalog,
    public_name_index: usize,
    cell: AvailabilityCellKey,
    api_key: Option<&CacheApiKey>,
    default_action: GroupAction,
) -> ModelAvailabilityEvaluation {
    let snapshot = group_snapshot(default_action);
    evaluate_model_availability(ModelAvailabilityInput {
        catalog,
        public_name: &catalog.logical_public_names[public_name_index],
        cell,
        api_key,
        group_access: api_key.map(|_| ModelAvailabilityGroupAccess {
            user_id: 7,
            snapshot: &snapshot,
        }),
        now_ms: 1_000,
    })
    .unwrap()
}

fn stage(
    evaluation: &ModelAvailabilityEvaluation,
    stage: AvailabilityStage,
) -> AvailabilityStageDecision {
    evaluation
        .cell
        .trace
        .iter()
        .find(|decision| decision.stage == stage)
        .copied()
        .unwrap()
}

#[test]
fn static_directory_returns_candidates_without_pretending_to_select_a_winner() {
    let catalog = catalog(ChannelType::Openai);
    let first = evaluate(&catalog, 0, AvailabilityCellKey::OPENAI_CONVERSATION, None);
    let second = evaluate(&catalog, 0, AvailabilityCellKey::OPENAI_CONVERSATION, None);
    assert_eq!(first.cell, second.cell);
    let candidates = &first.target.as_ref().unwrap().candidate_apis;
    assert_eq!(candidates.len(), 2);
    assert!(
        candidates
            .iter()
            .any(|candidate| { candidate.identity.api_id == ChannelApiId::Responses })
    );
    assert!(
        candidates
            .iter()
            .any(|candidate| { candidate.identity.api_id == ChannelApiId::ChatCompletions })
    );
    assert!(first.cell.plan_executable);
    assert!(first.cell.directory_visible);
    assert_eq!(first.cell.request_usable, None);
    assert_eq!(first.cell.primary_blocker, None);
    assert_eq!(
        first
            .cell
            .trace
            .iter()
            .map(|decision| decision.stage)
            .collect::<Vec<_>>(),
        AvailabilityStage::ALL
    );
}

#[test]
fn key_state_and_group_access_remain_orthogonal_to_static_candidates() {
    let catalog = catalog(ChannelType::Openai);
    let disabled = api_key(false, None);
    let result = evaluate(
        &catalog,
        0,
        AvailabilityCellKey::OPENAI_CONVERSATION,
        Some(&disabled),
    );
    assert!(result.cell.plan_executable);
    assert_eq!(result.cell.request_usable, Some(false));
    assert_eq!(
        stage(&result, AvailabilityStage::ApiKeyState).reason_code,
        AvailabilityReasonCode::ApiKeyDisabled
    );
    assert_eq!(
        stage(&result, AvailabilityStage::GroupAccess).reason_code,
        AvailabilityReasonCode::GroupAccessAllowedByDefault
    );
}

#[test]
fn suffix_utility_cell_is_not_applicable_before_channel_planning() {
    let catalog = catalog(ChannelType::Gemini);
    let result = evaluate(&catalog, 1, AvailabilityCellKey::GEMINI_COUNT_TOKENS, None);
    assert_eq!(
        result.cell.conclusion,
        AvailabilityCellConclusion::NotApplicable
    );
    assert_eq!(result.cell.primary_blocker, None);
    for stage_name in [
        AvailabilityStage::OperationCapability,
        AvailabilityStage::ChannelApiAvailability,
        AvailabilityStage::RequestPatch,
    ] {
        assert_eq!(
            stage(&result, stage_name).status,
            AvailabilityStageStatus::NotApplicable
        );
    }
}

#[test]
fn static_patch_contract_reports_request_input_pending_but_not_a_final_api() {
    let mut catalog = catalog(ChannelType::Openai);
    catalog.request_patch_variants.extend([
        patch_variant(100, ApiRequestContractId::Responses, None, false),
        patch_variant(101, ApiRequestContractId::ChatCompletions, None, false),
    ]);
    let result = evaluate(&catalog, 0, AvailabilityCellKey::OPENAI_CONVERSATION, None);
    assert_eq!(result.target.as_ref().unwrap().candidate_apis.len(), 2);
    assert_eq!(
        stage(&result, AvailabilityStage::RequestPatch),
        AvailabilityStageDecision {
            stage: AvailabilityStage::RequestPatch,
            status: AvailabilityStageStatus::NotEvaluated,
            reason_code: AvailabilityReasonCode::RequestInputRequired,
        }
    );
    assert!(result.cell.plan_executable);

    catalog.request_patch_variants.extend([
        patch_variant(102, ApiRequestContractId::Responses, Some("fast"), true),
        patch_variant(
            103,
            ApiRequestContractId::ChatCompletions,
            Some("fast"),
            true,
        ),
    ]);
    let suffix = evaluate(&catalog, 1, AvailabilityCellKey::OPENAI_CONVERSATION, None);
    assert_eq!(suffix.target.as_ref().unwrap().candidate_apis.len(), 2);
    assert!(suffix.cell.directory_visible);
}

#[test]
fn missing_suffix_patch_and_unsupported_channel_operation_fail_closed() {
    let openai = catalog(ChannelType::Openai);
    let suffix = evaluate(&openai, 1, AvailabilityCellKey::OPENAI_CONVERSATION, None);
    assert_eq!(
        suffix.static_channel_error,
        Some(ChannelPlanningFailure::InvalidPatch)
    );
    assert_eq!(
        stage(&suffix, AvailabilityStage::RequestPatch).reason_code,
        AvailabilityReasonCode::PatchSuffixUnavailable
    );
    assert!(!suffix.cell.plan_executable);

    let count_tokens = evaluate(&openai, 0, AvailabilityCellKey::GEMINI_COUNT_TOKENS, None);
    assert_eq!(count_tokens.static_channel_error, None);
    assert_eq!(
        stage(&count_tokens, AvailabilityStage::OperationCapability).reason_code,
        AvailabilityReasonCode::OperationCapabilityMissing
    );
    assert_eq!(
        stage(&count_tokens, AvailabilityStage::ChannelApiAvailability).reason_code,
        AvailabilityReasonCode::PrerequisiteBlocked
    );
}

#[test]
fn target_and_public_name_invariants_still_fail_closed() {
    let mut disabled_catalog = catalog(ChannelType::Openai);
    disabled_catalog.providers[0].is_enabled = false;
    let blocked = evaluate(
        &disabled_catalog,
        0,
        AvailabilityCellKey::OPENAI_CONVERSATION,
        None,
    );
    assert_eq!(
        stage(&blocked, AvailabilityStage::TargetResolution).reason_code,
        AvailabilityReasonCode::TargetProviderDisabled
    );
    assert_eq!(
        stage(&blocked, AvailabilityStage::ChannelApiAvailability).status,
        AvailabilityStageStatus::NotEvaluated
    );

    let foreign = public_name(41, "public-chat", None);
    let mut clean = catalog(ChannelType::Openai);
    clean.logical_public_names.clear();
    assert_eq!(
        evaluate_model_availability(ModelAvailabilityInput {
            catalog: &clean,
            public_name: &foreign,
            cell: AvailabilityCellKey::OPENAI_CONVERSATION,
            api_key: None,
            group_access: None,
            now_ms: 1_000,
        })
        .unwrap_err(),
        ModelAvailabilityInvariantError::PublicNameNotInCatalog
    );
}

#[test]
fn direct_directory_reuses_static_channel_candidates_for_base_and_suffix() {
    let mut catalog = catalog(ChannelType::Openai);
    catalog.models[0].is_direct_access_enabled = true;
    let visible = |catalog: &CacheModelsCatalog, protocol, suffix| {
        is_direct_model_directory_visible(DirectModelDirectoryInput {
            catalog,
            provider: &catalog.providers[0],
            model: &catalog.models[0],
            downstream_protocol: protocol,
            requested_patch_suffix: suffix,
        })
    };

    for protocol in DownstreamProtocol::ALL {
        assert!(visible(&catalog, protocol, None), "{protocol:?}");
    }
    assert!(!visible(&catalog, DownstreamProtocol::Openai, Some("fast")));

    catalog.request_patch_variants.extend([
        patch_variant(200, ApiRequestContractId::Responses, Some("fast"), true),
        patch_variant(
            201,
            ApiRequestContractId::ChatCompletions,
            Some("fast"),
            true,
        ),
    ]);
    for protocol in DownstreamProtocol::ALL {
        assert!(visible(&catalog, protocol, Some("fast")), "{protocol:?}");
    }

    let mut tombstone = patch_variant(
        202,
        ApiRequestContractId::ChatCompletions,
        Some("fast"),
        false,
    );
    tombstone.enabled = false;
    tombstone.rules.clear();
    catalog.request_patch_variants.push(tombstone);
    assert!(
        visible(&catalog, DownstreamProtocol::Openai, Some("fast")),
        "the Responses contract remains independently executable"
    );

    let mut responses_tombstone =
        patch_variant(203, ApiRequestContractId::Responses, Some("fast"), false);
    responses_tombstone.enabled = false;
    responses_tombstone.rules.clear();
    catalog.request_patch_variants.push(responses_tombstone);
    assert!(!visible(&catalog, DownstreamProtocol::Openai, Some("fast")));
}

#[test]
fn direct_directory_honors_direct_flag_and_protocol_operation_cells() {
    let mut catalog = catalog(ChannelType::Openai);
    assert!(!is_direct_model_directory_visible(
        DirectModelDirectoryInput {
            catalog: &catalog,
            provider: &catalog.providers[0],
            model: &catalog.models[0],
            downstream_protocol: DownstreamProtocol::Openai,
            requested_patch_suffix: None,
        }
    ));

    catalog.models[0].is_direct_access_enabled = true;
    catalog.models[0].capabilities = vec!["EMBEDDING".into()];
    assert!(is_direct_model_directory_visible(
        DirectModelDirectoryInput {
            catalog: &catalog,
            provider: &catalog.providers[0],
            model: &catalog.models[0],
            downstream_protocol: DownstreamProtocol::Openai,
            requested_patch_suffix: None,
        }
    ));
    for protocol in [
        DownstreamProtocol::Responses,
        DownstreamProtocol::Anthropic,
        DownstreamProtocol::Gemini,
    ] {
        assert!(!is_direct_model_directory_visible(
            DirectModelDirectoryInput {
                catalog: &catalog,
                provider: &catalog.providers[0],
                model: &catalog.models[0],
                downstream_protocol: protocol,
                requested_patch_suffix: None,
            }
        ));
    }
}

#[test]
fn disabling_one_generation_api_preserves_base_directory_and_group_access() {
    let mut data = catalog(ChannelType::Openai);
    data.providers[0]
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
    for cell in [
        AvailabilityCellKey::OPENAI_CONVERSATION,
        AvailabilityCellKey::RESPONSES_CONVERSATION,
        AvailabilityCellKey::ANTHROPIC_CONVERSATION,
        AvailabilityCellKey::GEMINI_CONVERSATION,
    ] {
        let allowed = api_key(true, None);
        let result = evaluate(&data, 0, cell, Some(&allowed));
        assert_eq!(result.cell.request_usable, Some(true));
        assert_eq!(result.target.unwrap().candidate_apis.len(), 1);
        let denied = api_key(true, None);
        let result = evaluate_with_group(&data, 0, cell, Some(&denied), GroupAction::Deny);
        assert_eq!(result.cell.request_usable, Some(false));
    }
}

#[test]
fn logical_target_switch_passes_silent_denial_but_preserves_provider_blacklist() {
    let mut catalog = catalog(ChannelType::Openai);
    let key = api_key(true, None);
    let mut access = group_snapshot(GroupAction::Deny);
    access.groups[0].rules = vec![
        GroupModelRule {
            effect: GroupAction::Allow,
            target: GroupRuleTarget::LogicalModel(41),
        },
        GroupModelRule {
            effect: GroupAction::Allow,
            target: GroupRuleTarget::Model(3),
        },
    ];
    let evaluate = |catalog: &CacheModelsCatalog, access: &GroupAccessSnapshot| {
        evaluate_model_availability(ModelAvailabilityInput {
            catalog,
            public_name: &catalog.logical_public_names[0],
            cell: AvailabilityCellKey::OPENAI_CONVERSATION,
            api_key: Some(&key),
            group_access: Some(ModelAvailabilityGroupAccess {
                user_id: 7,
                snapshot: access,
            }),
            now_ms: 1_000,
        })
        .unwrap()
    };
    assert_eq!(
        evaluate(&catalog, &access).cell.request_directory_visible,
        Some(true)
    );

    access.groups[0].rules.push(GroupModelRule {
        effect: GroupAction::Deny,
        target: GroupRuleTarget::Provider(1),
    });
    let blacklisted = evaluate(&catalog, &access);
    assert_eq!(blacklisted.cell.request_usable, Some(false));
    assert_eq!(
        blacklisted.cell.primary_blocker.unwrap().reason_code,
        AvailabilityReasonCode::GroupAccessDeniedByRule
    );
    access.groups[0].rules.pop();

    let mut switched = catalog.models[0].clone();
    switched.id = 4;
    switched.version_id = 40;
    switched.model_name = "new-physical".into();
    catalog.models.push(switched);
    catalog.logical_models[0].target_model_id = 4;
    let switched = evaluate(&catalog, &access);
    assert!(switched.cell.plan_executable);
    assert_eq!(switched.cell.request_directory_visible, Some(true));
    assert_eq!(switched.cell.request_usable, Some(true));
    assert!(switched.cell.primary_blocker.is_none());
    let group_stage = switched
        .cell
        .trace
        .iter()
        .find(|stage| stage.stage == AvailabilityStage::GroupAccess)
        .unwrap();
    assert_eq!(
        group_stage.reason_code,
        AvailabilityReasonCode::GroupAccessAllowedByRule
    );
}
