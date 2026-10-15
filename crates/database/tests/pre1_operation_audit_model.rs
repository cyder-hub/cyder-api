use super::*;
use cyder_database::{
    catalog_v2::CatalogV2Repository as Catalog, operation_audit::DatabaseMutationAudit,
    provider::ProviderRepository, request_patch::RequestPatchVariantRepository as Patch,
};
use cyder_domain::{
    channel::ApiRequestContractId,
    cost::accounting::AccountingMode,
    enums::{RequestPatchOperation, RequestPatchPlacement},
    logical_model::capability::{
        CapabilityLogicalModelDraft, CapabilityLogicalModelRoot, CapabilityLogicalModelVersion,
        VersionedCapabilityLogicalModel,
    },
    model::{
        BillingScene, CapabilityModelDraft, CapabilityModelRoot, CapabilityModelVersion,
        LogicalCapabilityPolicy, ModelAccountingProfileDraft, ModelAccountingProfileVersion,
        ModelBillingProfileRoot, ModelCapability, ModelCapabilitySet, VersionedCapabilityModel,
        VersionedModelAccountingProfile,
    },
    request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
};
use provider::{count, fail_audit};

pub(super) fn model() -> VersionedCapabilityModel {
    VersionedCapabilityModel {
        root: CapabilityModelRoot {
            id: 30001,
            provider_id: 10001,
            current_version_id: 30002,
            current_public_name: "private-model-name".into(),
            revision: 0,
            deleted_at: None,
            created_at: 100,
            updated_at: 100,
        },
        current: CapabilityModelVersion {
            id: 30002,
            model_id: 30001,
            provider_id: 10001,
            public_name: "private-model-name".into(),
            upstream_model_name: "private-upstream".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            created_at: 100,
        },
    }
}

fn profile() -> VersionedModelAccountingProfile {
    VersionedModelAccountingProfile {
        root: ModelBillingProfileRoot {
            id: 32001,
            model_id: 30001,
            scene: BillingScene::Conversation,
            current_version_id: 32002,
            revision: 0,
            created_at: 100,
            updated_at: 100,
        },
        current: ModelAccountingProfileVersion {
            id: 32002,
            profile_id: 32001,
            model_id: 30001,
            accounting_mode: AccountingMode::CostOnly,
            rate_card_id: None,
            created_at: 100,
        },
    }
}

fn summary() -> AuditSummary {
    AuditSummary::Model {
        is_enabled: None,
        billing_changed: false,
        public_names_changed: true,
        billing_scene: None,
        billing_profile_id: None,
    }
}

fn audit(
    id: i64,
    kind: OperationKind,
    target: OperationTarget,
    revision: i64,
    summary: AuditSummary,
    parent: Option<i64>,
) -> DatabaseMutationAudit {
    DatabaseMutationAudit::new(
        AuditedOperation::new(
            OperationId::new(id).unwrap(),
            actor(7, UserRole::Manager),
            kind,
            target,
            summary,
            100,
            Some(revision),
            OperationLinks {
                parent_operation_id: parent.map(|id| OperationId::new(id).unwrap()),
                request_id: None,
            },
        )
        .unwrap(),
    )
    .unwrap()
}

fn target() -> OperationTarget {
    OperationTarget::PhysicalModel {
        provider_id: 10001,
        id: 30001,
    }
}

fn patch_input() -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        provider_id: 10001,
        request_contract: ApiRequestContractId::ChatCompletions,
        model_id: None,
        suffix: Some("private-patch-name".into()),
        enabled: true,
        expose_in_models: false,
        rules: vec![RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: "/temperature".into(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(serde_json::json!(0.314))),
            description: Some("private-patch-description".into()),
        }],
    }
}

async fn contract(db: &TestDatabase) {
    current(db).await;
    // Only fixture setup uses the explicitly gated historical entry point.
    ProviderRepository::create(db, &provider::provider(10001))
        .await
        .unwrap();
    let runtime = db.runtime();
    let attempt = AuditedOperation::new(
        OperationId::new(59000).unwrap(),
        actor(7, UserRole::Manager),
        OperationKind::ModelUpdate,
        OperationTarget::Unresolved {
            target_kind: cyder_domain::operation_audit::TargetKind::PhysicalModel,
            requested_id: Some(OperationId::new(30001).unwrap()),
        },
        AuditSummary::Attempt {},
        100,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    assert!(DatabaseMutationAudit::new(attempt.clone()).is_err());
    let failed = OperationStage::first(
        &attempt,
        OperationPhase::Failed,
        OperationResult::NotFound,
        100,
        None,
    )
    .unwrap();
    OperationAuditRepository::record_stage(&runtime, attempt.clone(), failed)
        .await
        .unwrap();
    let record = OperationAuditRepository::get(
        &runtime,
        attempt.id(),
        OperationReadScope::from_verified_actor(actor(7, UserRole::Manager)),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(record.operation, attempt);
    assert_eq!(record.stages[0].phase(), OperationPhase::Failed);

    fail_audit(db, true).await;
    assert!(
        Catalog::insert_model_with_accounting_profiles_audited(
            &runtime,
            model(),
            vec![profile()],
            audit(
                60001,
                OperationKind::ModelCreate,
                target(),
                0,
                summary(),
                None
            )
        )
        .await
        .is_err()
    );
    for (table, filter) in [
        ("model", "id=30001"),
        ("model_version", "model_id=30001"),
        ("model_billing_profile", "model_id=30001"),
        ("model_billing_profile_version", "model_id=30001"),
        ("operation_audit", "id=60001"),
    ] {
        assert_eq!(
            count(db, table, filter),
            0,
            "{table} rolls back with the first audit stage"
        );
    }
    fail_audit(db, false).await;
    Catalog::insert_model_with_accounting_profiles_audited(
        &runtime,
        model(),
        vec![profile()],
        audit(
            60001,
            OperationKind::ModelCreate,
            target(),
            0,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    let draft = CapabilityModelDraft {
        public_name: "private-model-name".into(),
        upstream_model_name: "private-upstream".into(),
        is_enabled: false,
        direct_access_enabled: true,
        capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
        default_image_tool_model_id: None,
    };
    let plan = model().plan_update(0, 30003, 101, draft).unwrap();
    fail_audit(db, true).await;
    assert!(
        Catalog::commit_model_with_accounting_profiles_audited(
            &runtime,
            30001,
            plan.clone(),
            vec![],
            101,
            audit(
                60002,
                OperationKind::ModelUpdate,
                target(),
                1,
                summary(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(Catalog::get_model(&runtime, 30001).await.unwrap(), model());
    assert_eq!(count(db, "model_version", "id=30003"), 0);
    fail_audit(db, false).await;
    let parent = AuditedOperation::new(
        OperationId::new(62000).unwrap(),
        actor(7, UserRole::Manager),
        OperationKind::ModelBatchCommand,
        OperationTarget::ModelBatch {},
        AuditSummary::Batch { item_count: 2 },
        100,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    let started = OperationStage::first(
        &parent,
        OperationPhase::Started,
        OperationResult::Accepted,
        100,
        None,
    )
    .unwrap();
    OperationAuditRepository::record_stage(&runtime, parent.clone(), started)
        .await
        .unwrap();
    Catalog::commit_model_with_accounting_profiles_audited(
        &runtime,
        30001,
        plan.clone(),
        vec![],
        101,
        audit(
            62001,
            OperationKind::ModelBatchUpdate,
            target(),
            1,
            summary(),
            Some(62000),
        ),
    )
    .await
    .unwrap();
    assert!(
        Catalog::commit_model_with_accounting_profiles_audited(
            &runtime,
            30001,
            plan,
            vec![],
            101,
            audit(
                60003,
                OperationKind::ModelUpdate,
                target(),
                1,
                summary(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        count(db, "operation_audit", "id=60003"),
        0,
        "CAS conflict has no false COMMITTED"
    );
    Catalog::commit_model_with_accounting_profiles_audited(
        &runtime,
        30001,
        cyder_domain::model::CapabilityModelMutationPlan::Noop,
        vec![],
        101,
        audit(
            60004,
            OperationKind::ModelUpdate,
            target(),
            1,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        count(db, "operation_audit", "id=60004"),
        0,
        "NOOP has no false COMMITTED"
    );
    let profile_plan = profile()
        .plan_update(
            0,
            32003,
            101,
            ModelAccountingProfileDraft {
                accounting_mode: AccountingMode::ValuationOnly,
                rate_card_id: None,
            },
        )
        .unwrap();
    let billing_summary = AuditSummary::Model {
        is_enabled: None,
        billing_changed: true,
        public_names_changed: false,
        billing_scene: Some(BillingScene::Conversation),
        billing_profile_id: Some(OperationId::new(32001).unwrap()),
    };
    fail_audit(db, true).await;
    assert!(
        Catalog::commit_accounting_profile_audited(
            &runtime,
            profile_plan.clone(),
            101,
            audit(
                62002,
                OperationKind::ModelBatchUpdate,
                target(),
                1,
                billing_summary.clone(),
                Some(62000)
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        Catalog::get_accounting_profile(&runtime, 32001)
            .await
            .unwrap(),
        profile()
    );
    fail_audit(db, false).await;
    let wrong_scene = AuditSummary::Model {
        is_enabled: None,
        billing_changed: true,
        public_names_changed: false,
        billing_scene: Some(BillingScene::Embedding),
        billing_profile_id: Some(OperationId::new(32001).unwrap()),
    };
    assert!(
        Catalog::commit_accounting_profile_audited(
            &runtime,
            profile_plan.clone(),
            101,
            audit(
                60005,
                OperationKind::ModelBillingUpdate,
                target(),
                1,
                wrong_scene,
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        count(db, "model_billing_profile_version", "id=32003"),
        0,
        "profile binding mismatch rolls back its version"
    );
    Catalog::commit_accounting_profile_audited(
        &runtime,
        profile_plan,
        101,
        audit(
            62002,
            OperationKind::ModelBatchUpdate,
            target(),
            1,
            billing_summary,
            Some(62000),
        ),
    )
    .await
    .unwrap();
    for id in [62001, 62002] {
        let record = OperationAuditRepository::get(
            &runtime,
            OperationId::new(id).unwrap(),
            OperationReadScope::from_verified_actor(actor(7, UserRole::Manager)),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            record.operation.links().parent_operation_id,
            Some(parent.id())
        );
        assert_eq!(record.stages[0].phase(), OperationPhase::Committed);
    }
    let target_model = Catalog::get_model(&runtime, 30001).await.unwrap();
    let logical = VersionedCapabilityLogicalModel {
        root: CapabilityLogicalModelRoot {
            id: 40001,
            current_version_id: 40002,
            current_public_name: "private-logical-name".into(),
            description: None,
            revision: 0,
            deleted_at: None,
            created_at: 100,
            updated_at: 100,
        },
        current: CapabilityLogicalModelVersion {
            id: 40002,
            logical_model_id: 40001,
            public_name: "private-logical-name".into(),
            target_model_id: 30001,
            is_enabled: false,
            capability_policy: LogicalCapabilityPolicy::FollowTarget,
            created_at: 100,
        },
    };
    let logical_target = OperationTarget::LogicalModel { id: 40001 };
    fail_audit(db, true).await;
    assert!(
        Catalog::insert_logical_model_audited(
            &runtime,
            logical.clone(),
            &target_model,
            audit(
                64001,
                OperationKind::LogicalModelCreate,
                logical_target.clone(),
                0,
                summary(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(count(db, "logical_model", "id=40001"), 0);
    fail_audit(db, false).await;
    Catalog::insert_logical_model_audited(
        &runtime,
        logical.clone(),
        &target_model,
        audit(
            64001,
            OperationKind::LogicalModelCreate,
            logical_target.clone(),
            0,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    let note = logical
        .plan_update(
            0,
            40003,
            101,
            CapabilityLogicalModelDraft {
                public_name: "private-logical-name".into(),
                target_model_id: 30001,
                is_enabled: false,
                capability_policy: LogicalCapabilityPolicy::FollowTarget,
                description: Some("private-note".into()),
            },
            &target_model,
            &target_model,
        )
        .unwrap();
    fail_audit(db, true).await;
    assert!(
        Catalog::commit_logical_model_audited(
            &runtime,
            40001,
            note.clone(),
            101,
            audit(
                64002,
                OperationKind::LogicalModelUpdate,
                logical_target.clone(),
                1,
                summary(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        Catalog::get_logical_model(&runtime, 40001).await.unwrap(),
        logical
    );
    fail_audit(db, false).await;
    Catalog::commit_logical_model_audited(
        &runtime,
        40001,
        note,
        101,
        audit(
            64002,
            OperationKind::LogicalModelUpdate,
            logical_target.clone(),
            1,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    fail_audit(db, true).await;
    assert!(
        Catalog::delete_logical_model_audited(
            &runtime,
            40001,
            1,
            102,
            audit(
                64003,
                OperationKind::LogicalModelDelete,
                logical_target.clone(),
                2,
                summary(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        Catalog::get_logical_model(&runtime, 40001)
            .await
            .unwrap()
            .root
            .deleted_at,
        None
    );
    fail_audit(db, false).await;
    Catalog::delete_logical_model_audited(
        &runtime,
        40001,
        1,
        102,
        audit(
            64003,
            OperationKind::LogicalModelDelete,
            logical_target,
            2,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    let input = patch_input();
    let before = count(db, "operation_audit", "1=1");
    Patch::preview_create_public_names(&runtime, &input)
        .await
        .unwrap();
    assert_eq!(
        count(db, "operation_audit", "1=1"),
        before,
        "preview does not write a mutation fact"
    );
    let patch_target = OperationTarget::RequestPatch {
        provider_id: 10001,
        model_id: None,
        id: 45001,
    };
    let patch_summary = AuditSummary::Patch {
        rule_count: 1,
        public_name_count: 1,
    };
    fail_audit(db, true).await;
    assert!(
        Patch::create_audited(
            &runtime,
            45001,
            &input,
            audit(
                65001,
                OperationKind::RequestPatchCreate,
                patch_target.clone(),
                0,
                patch_summary.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(count(db, "request_patch_variant", "id=45001"), 0);
    fail_audit(db, false).await;
    let created = Patch::create_audited(
        &runtime,
        45001,
        &input,
        audit(
            65001,
            OperationKind::RequestPatchCreate,
            patch_target.clone(),
            0,
            patch_summary.clone(),
            None,
        ),
    )
    .await
    .unwrap();
    Patch::replace_audited(
        &runtime,
        45001,
        &input,
        audit(
            65002,
            OperationKind::RequestPatchReplace,
            patch_target.clone(),
            1,
            patch_summary.clone(),
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(count(db, "operation_audit", "id=65002"), 0);
    let mut changed = input.clone();
    changed.rules[0].value_json = Some(Some(serde_json::json!(0.271)));
    fail_audit(db, true).await;
    assert!(
        Patch::replace_audited(
            &runtime,
            45001,
            &changed,
            audit(
                65003,
                OperationKind::RequestPatchReplace,
                patch_target.clone(),
                1,
                patch_summary.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(Patch::get(&runtime, 45001).await.unwrap(), created);
    fail_audit(db, false).await;
    Patch::replace_audited(
        &runtime,
        45001,
        &changed,
        audit(
            65003,
            OperationKind::RequestPatchReplace,
            patch_target.clone(),
            1,
            patch_summary.clone(),
            None,
        ),
    )
    .await
    .unwrap();
    fail_audit(db, true).await;
    assert!(
        Patch::soft_delete_audited(
            &runtime,
            45001,
            audit(
                65004,
                OperationKind::RequestPatchDelete,
                patch_target.clone(),
                2,
                patch_summary.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        Patch::get(&runtime, 45001)
            .await
            .unwrap()
            .variant
            .deleted_at,
        None
    );
    fail_audit(db, false).await;
    Patch::soft_delete_audited(
        &runtime,
        45001,
        audit(
            65004,
            OperationKind::RequestPatchDelete,
            patch_target,
            2,
            patch_summary,
            None,
        ),
    )
    .await
    .unwrap();
    for id in [
        60001, 62001, 62002, 64001, 64002, 64003, 65001, 65003, 65004,
    ] {
        let record = OperationAuditRepository::get(
            &runtime,
            OperationId::new(id).unwrap(),
            OperationReadScope::from_verified_actor(actor(7, UserRole::Manager)),
        )
        .await
        .unwrap()
        .unwrap();
        let encoded = serde_json::to_string(&record.operation).unwrap();
        for forbidden in [
            "private-",
            "temperature",
            "0.314",
            "0.271",
            "description",
            "upstream",
        ] {
            assert!(
                !encoded.contains(forbidden),
                "unsafe audit field {forbidden}"
            );
        }
    }
    additional_contract(db).await;
    runtime.close_and_drain().await;
}

async fn additional_contract(db: &TestDatabase) {
    let runtime = db.runtime();
    let mut gap = model();
    gap.root.id = 33100;
    gap.root.current_version_id = 33101;
    gap.root.current_public_name = "private-profile-gap".into();
    gap.current.id = 33101;
    gap.current.model_id = 33100;
    gap.current.public_name = "private-profile-gap".into();
    let gap_target = OperationTarget::PhysicalModel {
        provider_id: 10001,
        id: 33100,
    };
    assert!(
        Catalog::insert_model_with_accounting_profiles_audited(
            &runtime,
            gap.clone(),
            vec![],
            audit(
                81000,
                OperationKind::ModelCreate,
                gap_target.clone(),
                0,
                summary(),
                None
            )
        )
        .await
        .is_err(),
        "formal Current model creation requires scene coverage"
    );
    let mut complete = gap.clone();
    complete.root.id = 33110;
    complete.root.current_version_id = 33111;
    complete.root.current_public_name = "private-complete".into();
    complete.current.id = 33111;
    complete.current.model_id = 33110;
    complete.current.public_name = "private-complete".into();
    let mut initial = profile();
    initial.root.id = 34110;
    initial.root.model_id = 33110;
    initial.root.current_version_id = 34111;
    initial.current.id = 34111;
    initial.current.profile_id = 34110;
    initial.current.model_id = 33110;
    Catalog::insert_model_with_accounting_profiles_audited(
        &runtime,
        complete,
        vec![initial],
        audit(
            81000,
            OperationKind::ModelCreate,
            OperationTarget::PhysicalModel {
                provider_id: 10001,
                id: 33110,
            },
            0,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    // Explicit incomplete internal fixture for the independent scene-ensure audit;
    // the public create path above still requires complete default profiles.
    Catalog::insert_model(&runtime, gap.clone()).await.unwrap();
    let mut missing = profile();
    missing.root.id = 34100;
    missing.root.model_id = 33100;
    missing.root.current_version_id = 34101;
    missing.current.id = 34101;
    missing.current.profile_id = 34100;
    missing.current.model_id = 33100;
    let billing = AuditSummary::Model {
        is_enabled: None,
        billing_changed: true,
        public_names_changed: false,
        billing_scene: Some(BillingScene::Conversation),
        billing_profile_id: Some(OperationId::new(34100).unwrap()),
    };
    fail_audit(db, true).await;
    assert!(
        Catalog::insert_accounting_profile_audited(
            &runtime,
            missing.clone(),
            audit(
                81001,
                OperationKind::ModelBillingUpdate,
                gap_target.clone(),
                0,
                billing.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(count(db, "model_billing_profile", "id=34100"), 0);
    assert_eq!(count(db, "model_billing_profile_version", "id=34101"), 0);
    fail_audit(db, false).await;
    Catalog::insert_accounting_profile_audited(
        &runtime,
        missing,
        audit(
            81001,
            OperationKind::ModelBillingUpdate,
            gap_target.clone(),
            0,
            billing,
            None,
        ),
    )
    .await
    .unwrap();
    let logical = VersionedCapabilityLogicalModel {
        root: CapabilityLogicalModelRoot {
            id: 56000,
            current_version_id: 56001,
            current_public_name: "private-apply-logical".into(),
            description: None,
            revision: 0,
            deleted_at: None,
            created_at: 100,
            updated_at: 100,
        },
        current: CapabilityLogicalModelVersion {
            id: 56001,
            logical_model_id: 56000,
            public_name: "private-apply-logical".into(),
            target_model_id: 33100,
            is_enabled: true,
            capability_policy: LogicalCapabilityPolicy::FollowTarget,
            created_at: 100,
        },
    };
    let logical_target = OperationTarget::LogicalModel { id: 56000 };
    Catalog::insert_logical_model_audited(
        &runtime,
        logical.clone(),
        &gap,
        audit(
            81002,
            OperationKind::LogicalModelCreate,
            logical_target.clone(),
            0,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    let rename = logical
        .plan_update(
            0,
            56002,
            101,
            CapabilityLogicalModelDraft {
                public_name: "private-apply-logical-renamed".into(),
                target_model_id: 33100,
                is_enabled: true,
                capability_policy: LogicalCapabilityPolicy::FollowTarget,
                description: None,
            },
            &gap,
            &gap,
        )
        .unwrap();
    fail_audit(db, true).await;
    assert!(
        Catalog::commit_logical_model_audited(
            &runtime,
            56000,
            rename.clone(),
            101,
            audit(
                81003,
                OperationKind::LogicalModelUpdate,
                logical_target.clone(),
                1,
                summary(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        Catalog::get_logical_model(&runtime, 56000).await.unwrap(),
        logical
    );
    assert_eq!(count(db, "logical_model_version", "id=56002"), 0);
    fail_audit(db, false).await;
    Catalog::commit_logical_model_audited(
        &runtime,
        56000,
        rename,
        101,
        audit(
            81003,
            OperationKind::LogicalModelUpdate,
            logical_target.clone(),
            1,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    let mut input = patch_input();
    input.model_id = Some(33100);
    input.suffix = Some("private-model-suffix".into());
    let preview = Patch::preview_create_public_names(&runtime, &input)
        .await
        .unwrap();
    let patch_id = preview.impact.root().id;
    let patch_target = OperationTarget::RequestPatch {
        provider_id: 10001,
        model_id: Some(33100),
        id: patch_id,
    };
    let patch_summary = AuditSummary::Patch {
        rule_count: 1,
        public_name_count: 1,
    };
    fail_audit(db, true).await;
    assert!(
        Patch::apply_create_audited(
            &runtime,
            patch_id,
            &input,
            preview.impact.contract_version(),
            preview.state_fingerprint,
            audit(
                81004,
                OperationKind::RequestPatchCreate,
                patch_target.clone(),
                0,
                patch_summary.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        count(db, "request_patch_variant", &format!("id={patch_id}")),
        0
    );
    fail_audit(db, false).await;
    assert!(
        Patch::apply_create_audited(
            &runtime,
            patch_id,
            &input,
            preview.impact.contract_version() + 1,
            preview.state_fingerprint,
            audit(
                81004,
                OperationKind::RequestPatchCreate,
                patch_target.clone(),
                0,
                patch_summary.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    Patch::apply_create_audited(
        &runtime,
        patch_id,
        &input,
        preview.impact.contract_version(),
        preview.state_fingerprint,
        audit(
            81004,
            OperationKind::RequestPatchCreate,
            patch_target.clone(),
            0,
            patch_summary.clone(),
            None,
        ),
    )
    .await
    .unwrap();
    let created = Patch::get(&runtime, patch_id).await.unwrap();
    input.rules[0].value_json = Some(Some(serde_json::json!(0.987)));
    let stale = Patch::preview_replace_public_names(&runtime, patch_id, &input)
        .await
        .unwrap();
    let disable = gap
        .plan_update(
            0,
            33102,
            102,
            CapabilityModelDraft {
                public_name: gap.current.public_name.clone(),
                upstream_model_name: gap.current.upstream_model_name.clone(),
                is_enabled: false,
                direct_access_enabled: true,
                capabilities: gap.current.capabilities.clone(),
                default_image_tool_model_id: None,
            },
        )
        .unwrap();
    Catalog::commit_model_with_accounting_profiles_audited(
        &runtime,
        33100,
        disable,
        vec![],
        102,
        audit(
            81008,
            OperationKind::ModelUpdate,
            gap_target.clone(),
            1,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    assert!(
        Patch::apply_replace_audited(
            &runtime,
            patch_id,
            &input,
            stale.impact.contract_version(),
            stale.state_fingerprint,
            audit(
                81005,
                OperationKind::RequestPatchReplace,
                patch_target.clone(),
                1,
                patch_summary.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(Patch::get(&runtime, patch_id).await.unwrap(), created);
    assert_eq!(count(db, "operation_audit", "id=81005"), 0);
    let preview = Patch::preview_replace_public_names(&runtime, patch_id, &input)
        .await
        .unwrap();
    fail_audit(db, true).await;
    assert!(
        Patch::apply_replace_audited(
            &runtime,
            patch_id,
            &input,
            preview.impact.contract_version(),
            preview.state_fingerprint,
            audit(
                81005,
                OperationKind::RequestPatchReplace,
                patch_target.clone(),
                1,
                patch_summary.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(Patch::get(&runtime, patch_id).await.unwrap(), created);
    fail_audit(db, false).await;
    Patch::apply_replace_audited(
        &runtime,
        patch_id,
        &input,
        preview.impact.contract_version(),
        preview.state_fingerprint,
        audit(
            81005,
            OperationKind::RequestPatchReplace,
            patch_target.clone(),
            1,
            patch_summary.clone(),
            None,
        ),
    )
    .await
    .unwrap();
    let preview = Patch::preview_delete_public_names(&runtime, patch_id)
        .await
        .unwrap();
    fail_audit(db, true).await;
    assert!(
        Patch::apply_soft_delete_audited(
            &runtime,
            patch_id,
            preview.impact.contract_version(),
            preview.state_fingerprint,
            audit(
                81006,
                OperationKind::RequestPatchDelete,
                patch_target.clone(),
                2,
                patch_summary.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        Patch::get(&runtime, patch_id)
            .await
            .unwrap()
            .variant
            .deleted_at,
        None
    );
    fail_audit(db, false).await;
    Patch::apply_soft_delete_audited(
        &runtime,
        patch_id,
        preview.impact.contract_version(),
        preview.state_fingerprint,
        audit(
            81006,
            OperationKind::RequestPatchDelete,
            patch_target,
            2,
            patch_summary,
            None,
        ),
    )
    .await
    .unwrap();
    Catalog::delete_logical_model_audited(
        &runtime,
        56000,
        1,
        103,
        audit(
            81007,
            OperationKind::LogicalModelDelete,
            logical_target,
            2,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    fail_audit(db, true).await;
    assert!(
        Catalog::delete_model_audited(
            &runtime,
            33100,
            1,
            103,
            audit(
                81009,
                OperationKind::ModelDelete,
                gap_target.clone(),
                2,
                summary(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(
        Catalog::get_model(&runtime, 33100)
            .await
            .unwrap()
            .root
            .deleted_at,
        None
    );
    fail_audit(db, false).await;
    Catalog::delete_model_audited(
        &runtime,
        33100,
        1,
        103,
        audit(
            81009,
            OperationKind::ModelDelete,
            gap_target,
            2,
            summary(),
            None,
        ),
    )
    .await
    .unwrap();
    for id in 81000..=81009 {
        let record = OperationAuditRepository::get(
            &runtime,
            OperationId::new(id).unwrap(),
            OperationReadScope::from_verified_actor(actor(7, UserRole::Manager)),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(record.stages[0].phase(), OperationPhase::Committed);
        let encoded = serde_json::to_string(&record.operation).unwrap();
        for forbidden in [
            "private-",
            "temperature",
            "0.987",
            "description",
            "upstream",
        ] {
            assert!(
                !encoded.contains(forbidden),
                "unsafe audit field {forbidden}"
            );
        }
    }
}

#[tokio::test]
async fn sqlite_model_logical_and_patch_commit_with_audit_or_roll_back() {
    contract(&TestDatabase::new_sqlite_default("model-audit.sqlite").await).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_operation_audit_test"]
async fn postgres17_model_logical_and_patch_commit_with_audit_or_roll_back() {
    contract(&TestDatabase::new_postgres(&pg_url()).await).await;
}
