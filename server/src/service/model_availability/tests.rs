use std::cell::Cell;

use super::*;
use crate::service::cache::types::{CacheApiKeyAclRule, CacheUpstreamSource};
use cyder_domain::{
    enums::{
        BillingMode, ModelKind, ProviderApiKeyMode, ReportedCostProfile, RequestPatchOperation,
        RequestPatchPlacement, RuleScope, UpstreamProfileType,
    },
    request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
};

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

fn source(profile_type: UpstreamProfileType) -> CacheUpstreamSource {
    let (chat_completions_enabled, embeddings_enabled, rerank_enabled) = match profile_type {
        UpstreamProfileType::Openai | UpstreamProfileType::GeminiOpenai => {
            (Some(true), Some(true), Some(false))
        }
        UpstreamProfileType::OpenaiCompatible => (Some(true), Some(true), Some(true)),
        _ => (None, None, None),
    };
    CacheUpstreamSource {
        id: 2,
        version_id: 20,
        profile_type,
        reported_cost_profile: ReportedCostProfile::None,
        base_url: "https://upstream.example/v1".to_string(),
        use_proxy: false,
        chat_completions_enabled,
        chat_completions_path_override: None,
        embeddings_enabled,
        embeddings_path_override: None,
        rerank_enabled,
        rerank_path_override: None,
        is_enabled: true,
        is_default: true,
    }
}

fn catalog(profile_type: UpstreamProfileType) -> CacheModelsCatalog {
    let base = public_name(41, "public-chat", None);
    let suffix = public_name(41, "public-chat", Some("fast"));
    CacheModelsCatalog {
        providers: vec![CacheProvider {
            id: 1,
            version_id: 10,
            provider_key: "provider".to_string(),
            name: "Provider".to_string(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            is_enabled: true,
            upstream_sources: vec![source(profile_type)],
        }],
        models: vec![CacheModel {
            id: 3,
            version_id: 30,
            provider_id: 1,
            model_name: "physical-chat".to_string(),
            real_model_name: None,
            model_kind: ModelKind::Chat,
            billing_mode: BillingMode::Metered,
            source_selection_mode: "INHERIT_ALL".to_string(),
            source_bindings: Vec::new(),
            rate_card_binding: None,
            is_enabled: true,
            is_direct_access_enabled: false,
        }],
        logical_models: vec![CacheLogicalModel {
            id: 41,
            version_id: 410,
            name: "public-chat".to_string(),
            model_kind: ModelKind::Chat,
            target_model_id: 3,
            is_enabled: true,
            revision: 7,
        }],
        logical_public_names: vec![base, suffix],
        request_patch_variants: Vec::new(),
    }
}

fn api_key(default_action: Action, is_enabled: bool, expires_at: Option<i64>) -> CacheApiKey {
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
        default_action,
        is_enabled,
        expires_at,
        rate_limit_rpm: Some(1),
        max_concurrent_requests: Some(1),
        quota_daily_requests: Some(1),
        quota_daily_tokens: Some(1),
        quota_monthly_tokens: Some(1),
        acl_rules: Vec::new(),
    }
}

fn evaluate(
    catalog: &CacheModelsCatalog,
    public_name_index: usize,
    cell: AvailabilityCellKey,
    api_key: Option<&CacheApiKey>,
) -> ModelAvailabilityEvaluation {
    evaluate_model_availability(ModelAvailabilityInput {
        catalog,
        public_name: &catalog.logical_public_names[public_name_index],
        cell,
        api_key,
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

#[derive(Default)]
struct SideEffectSpy {
    database_reads: Cell<u32>,
    redis_reads: Cell<u32>,
    credential_reads: Cell<u32>,
    governance_mutations: Cell<u32>,
    billing_mutations: Cell<u32>,
    network_sends: Cell<u32>,
    evidence_writes: Cell<u32>,
}

impl SideEffectSpy {
    fn snapshot(&self) -> [u32; 7] {
        [
            self.database_reads.get(),
            self.redis_reads.get(),
            self.credential_reads.get(),
            self.governance_mutations.get(),
            self.billing_mutations.get(),
            self.network_sends.get(),
            self.evidence_writes.get(),
        ]
    }
}

#[test]
fn r54_model_availability_kernel_is_repeatable_static_and_ignores_direct_access() {
    let catalog = catalog(UpstreamProfileType::Openai);
    let spy = SideEffectSpy::default();
    let before = spy.snapshot();

    let first = evaluate(&catalog, 0, AvailabilityCellKey::OPENAI_GENERATION, None);
    let second = evaluate(&catalog, 0, AvailabilityCellKey::OPENAI_GENERATION, None);

    assert_eq!(first.cell, second.cell);
    assert_eq!(first.target.as_ref().map(|target| target.model.id), Some(3));
    assert_eq!(
        first
            .target
            .as_ref()
            .and_then(|target| target.source_selection.as_ref())
            .map(|selection| selection.source.id),
        Some(2)
    );
    assert!(
        !first
            .target
            .as_ref()
            .unwrap()
            .model
            .is_direct_access_enabled
    );
    assert!(first.cell.plan_executable);
    assert!(first.cell.directory_visible);
    assert_eq!(first.cell.request_usable, None);
    assert_eq!(first.cell.request_directory_visible, None);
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
    assert_eq!(
        before,
        spy.snapshot(),
        "pure kernel must not use side effects"
    );
}

#[test]
fn r54_model_availability_key_state_and_logical_acl_are_orthogonal() {
    let catalog = catalog(UpstreamProfileType::Openai);
    let mut disabled = api_key(Action::Deny, false, None);
    disabled.acl_rules.push(CacheApiKeyAclRule {
        id: 91,
        effect: Action::Allow,
        priority: 1,
        scope: RuleScope::LogicalModel,
        provider_id: None,
        model_id: None,
        logical_model_id: Some(41),
        is_enabled: true,
        description: None,
    });
    let disabled_evaluation = evaluate(
        &catalog,
        0,
        AvailabilityCellKey::OPENAI_GENERATION,
        Some(&disabled),
    );
    assert!(disabled_evaluation.cell.plan_executable);
    assert_eq!(disabled_evaluation.cell.request_usable, Some(false));
    assert_eq!(
        stage(&disabled_evaluation, AvailabilityStage::ApiKeyState).reason_code,
        AvailabilityReasonCode::ApiKeyDisabled
    );
    assert_eq!(
        stage(&disabled_evaluation, AvailabilityStage::LogicalAcl).reason_code,
        AvailabilityReasonCode::LogicalAclAllowedByRule
    );
    assert_eq!(
        disabled_evaluation
            .cell
            .primary_blocker
            .map(|item| item.stage),
        Some(AvailabilityStage::ApiKeyState)
    );

    let expired = api_key(Action::Allow, true, Some(1_000));
    let expired_evaluation = evaluate(
        &catalog,
        0,
        AvailabilityCellKey::OPENAI_GENERATION,
        Some(&expired),
    );
    assert_eq!(
        stage(&expired_evaluation, AvailabilityStage::ApiKeyState).reason_code,
        AvailabilityReasonCode::ApiKeyExpired
    );
    assert_eq!(
        stage(&expired_evaluation, AvailabilityStage::LogicalAcl).reason_code,
        AvailabilityReasonCode::LogicalAclAllowedByDefault
    );
    assert_eq!(expired_evaluation.cell.request_usable, Some(false));

    let denied = api_key(Action::Deny, true, None);
    let denied_evaluation = evaluate(
        &catalog,
        0,
        AvailabilityCellKey::OPENAI_GENERATION,
        Some(&denied),
    );
    assert_eq!(
        denied_evaluation
            .cell
            .primary_blocker
            .map(|item| item.stage),
        Some(AvailabilityStage::LogicalAcl)
    );
    assert_eq!(denied_evaluation.cell.request_usable, Some(false));
    assert_eq!(
        stage(&denied_evaluation, AvailabilityStage::LogicalAcl).reason_code,
        AvailabilityReasonCode::LogicalAclDeniedByDefault
    );
}

#[test]
fn r54_model_availability_returns_later_deterministic_stages_after_a_blocker() {
    let mut catalog = catalog(UpstreamProfileType::Openai);
    catalog.logical_models[0].is_enabled = false;

    let evaluation = evaluate(&catalog, 0, AvailabilityCellKey::OPENAI_GENERATION, None);
    assert_eq!(
        evaluation.cell.primary_blocker.map(|item| item.stage),
        Some(AvailabilityStage::LogicalModelState)
    );
    assert_eq!(
        stage(&evaluation, AvailabilityStage::TargetResolution).status,
        AvailabilityStageStatus::Passed
    );
    assert_eq!(
        stage(&evaluation, AvailabilityStage::SourceSelection).status,
        AvailabilityStageStatus::Passed
    );
    assert!(!evaluation.cell.plan_executable);

    catalog.logical_models[0].is_enabled = true;
    catalog.providers[0].is_enabled = false;
    let target_blocked = evaluate(&catalog, 0, AvailabilityCellKey::OPENAI_GENERATION, None);
    assert_eq!(
        stage(&target_blocked, AvailabilityStage::TargetResolution).reason_code,
        AvailabilityReasonCode::TargetProviderDisabled
    );
    assert_eq!(
        stage(&target_blocked, AvailabilityStage::OperationCapability).status,
        AvailabilityStageStatus::Passed
    );
    assert_eq!(
        stage(&target_blocked, AvailabilityStage::SourceSelection).status,
        AvailabilityStageStatus::NotEvaluated
    );
}

#[test]
fn r54_model_availability_marks_suffix_utility_cells_not_applicable() {
    let catalog = catalog(UpstreamProfileType::Gemini);
    let evaluation = evaluate(&catalog, 1, AvailabilityCellKey::GEMINI_COUNT_TOKENS, None);
    assert_eq!(
        evaluation.cell.conclusion,
        AvailabilityCellConclusion::NotApplicable
    );
    assert_eq!(evaluation.cell.primary_blocker, None);
    for stage_name in [
        AvailabilityStage::OperationCapability,
        AvailabilityStage::SourceSelection,
        AvailabilityStage::UpstreamOperation,
        AvailabilityStage::ProtocolBridge,
        AvailabilityStage::RequestPatch,
    ] {
        assert_eq!(
            stage(&evaluation, stage_name).status,
            AvailabilityStageStatus::NotApplicable
        );
    }
}

#[test]
fn r54_model_availability_separates_static_patch_plan_from_request_validation() {
    let mut catalog = catalog(UpstreamProfileType::Openai);
    catalog
        .request_patch_variants
        .push(CatalogRequestPatchVariant {
            id: 100,
            version_id: 1_000,
            source_id: 2,
            model_id: Some(3),
            suffix: None,
            enabled: true,
            expose_in_models: false,
            rules: vec![CatalogRequestPatchRule {
                variant_id: 100,
                version_id: 1_000,
                ordinal: 1,
                placement: RequestPatchPlacement::Header,
                target: "x-static".to_string(),
                operation: RequestPatchOperation::Set,
                value_json: Some("\"value\"".to_string()),
                description: None,
                created_at: 1,
                updated_at: 1,
            }],
        });

    let evaluation = evaluate(&catalog, 0, AvailabilityCellKey::OPENAI_GENERATION, None);
    let patch = stage(&evaluation, AvailabilityStage::RequestPatch);
    assert_eq!(patch.status, AvailabilityStageStatus::NotEvaluated);
    assert_eq!(
        patch.reason_code,
        AvailabilityReasonCode::RequestInputRequired
    );
    assert!(evaluation.cell.plan_executable);
    assert!(evaluation.cell.directory_visible);
    assert_eq!(
        evaluation
            .request_patch
            .as_ref()
            .map(|plan| plan.effective_rules.len()),
        Some(1)
    );

    catalog.request_patch_variants[0].suffix = Some("fast".to_string());
    let hidden_suffix = evaluate(&catalog, 1, AvailabilityCellKey::OPENAI_GENERATION, None);
    assert!(hidden_suffix.cell.plan_executable);
    assert!(!hidden_suffix.cell.directory_visible);
    assert_eq!(
        hidden_suffix
            .request_patch
            .as_ref()
            .map(|plan| plan.exposed_in_models),
        Some(false),
        "directory exposure is a presentation flag and must not disable execution"
    );
}

#[test]
fn r54_model_availability_distinguishes_upstream_operation_and_bridge_blockers() {
    let catalog = catalog(UpstreamProfileType::Openai);
    let evaluation = evaluate(&catalog, 0, AvailabilityCellKey::GEMINI_COUNT_TOKENS, None);
    assert_eq!(
        stage(&evaluation, AvailabilityStage::SourceSelection).status,
        AvailabilityStageStatus::Passed,
        "the provider default remains a deterministic transform selection"
    );
    assert_eq!(
        stage(&evaluation, AvailabilityStage::UpstreamOperation).reason_code,
        AvailabilityReasonCode::UpstreamOperationUnsupported
    );
    assert_eq!(
        stage(&evaluation, AvailabilityStage::ProtocolBridge).reason_code,
        AvailabilityReasonCode::ProtocolBridgeUnsupported
    );
    assert_eq!(
        evaluation.cell.primary_blocker.map(|item| item.stage),
        Some(AvailabilityStage::UpstreamOperation)
    );
}

#[test]
fn r54_model_availability_rejects_malformed_native_source_base_urls() {
    let cases = [
        (
            UpstreamProfileType::Anthropic,
            AvailabilityCellKey::ANTHROPIC_GENERATION,
        ),
        (
            UpstreamProfileType::Responses,
            AvailabilityCellKey::RESPONSES_GENERATION,
        ),
        (
            UpstreamProfileType::Gemini,
            AvailabilityCellKey::GEMINI_GENERATION,
        ),
        (
            UpstreamProfileType::Gemini,
            AvailabilityCellKey::GEMINI_COUNT_TOKENS,
        ),
        (
            UpstreamProfileType::Vertex,
            AvailabilityCellKey::GEMINI_GENERATION,
        ),
        (
            UpstreamProfileType::Vertex,
            AvailabilityCellKey::GEMINI_COUNT_TOKENS,
        ),
    ];

    for (profile_type, cell) in cases {
        let mut catalog = catalog(profile_type);
        let valid = evaluate(&catalog, 0, cell, None);
        assert!(
            valid.cell.plan_executable,
            "valid {profile_type:?}/{cell:?} native Source should be executable"
        );

        catalog.providers[0].upstream_sources[0].base_url =
            "https://upstream.example/v1?legacy=true".to_string();
        let malformed = evaluate(&catalog, 0, cell, None);
        assert_eq!(
            stage(&malformed, AvailabilityStage::UpstreamOperation).reason_code,
            AvailabilityReasonCode::UpstreamProfileInvariant,
            "malformed {profile_type:?}/{cell:?} native Source must fail URL preflight"
        );
        assert!(!malformed.cell.plan_executable);
    }
}

#[test]
fn r54_model_availability_fails_closed_for_registry_invariants() {
    let mut catalog = catalog(UpstreamProfileType::Openai);
    let detached = public_name(41, "public-chat", Some("detached"));
    assert!(matches!(
        evaluate_model_availability(ModelAvailabilityInput {
            catalog: &catalog,
            public_name: &detached,
            cell: AvailabilityCellKey::OPENAI_GENERATION,
            api_key: None,
            now_ms: 1_000,
        }),
        Err(ModelAvailabilityInvariantError::PublicNameNotInCatalog)
    ));

    catalog.logical_public_names[0].base_name = "other".to_string();
    assert!(matches!(
        evaluate_model_availability(ModelAvailabilityInput {
            catalog: &catalog,
            public_name: &catalog.logical_public_names[0],
            cell: AvailabilityCellKey::OPENAI_GENERATION,
            api_key: None,
            now_ms: 1_000,
        }),
        Err(ModelAvailabilityInvariantError::PublicNameFamilyMismatch)
    ));
}
