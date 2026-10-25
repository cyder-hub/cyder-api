use super::*;
use cyder_database::{
    catalog_v2::CatalogV2Repository as Catalog,
    request_patch::RequestPatchVariantRepository as Patch,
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
        LogicalCapabilityPolicy, ModelAccountingProfileVersion, ModelBillingProfileRoot,
        ModelCapability, ModelCapabilitySet, VersionedCapabilityModel,
        VersionedModelAccountingProfile,
    },
    request_patch::{RequestPatchRuleInput, RequestPatchVariantInput},
};
use provider::count;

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

pub(super) fn profile() -> VersionedModelAccountingProfile {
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
    let runtime = db.runtime();
    super::model_business::run(db).await;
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
    Catalog::insert_logical_model(&runtime, logical.clone(), &target_model)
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
    Catalog::commit_logical_model(&runtime, 40001, note.clone(), 101)
        .await
        .unwrap();
    assert!(matches!(
        Catalog::commit_logical_model(&runtime, 40001, note, 101).await,
        Err(cyder_database::catalog_v2::CatalogV2PersistenceError::RevisionConflict)
    ));
    let noted = Catalog::get_logical_model(&runtime, 40001).await.unwrap();
    assert_eq!(noted.root.revision, 1);
    assert_eq!(noted.current, logical.current);
    assert_eq!(noted.root.description.as_deref(), Some("private-note"));
    Catalog::delete_logical_model(&runtime, 40001, 1, 102)
        .await
        .unwrap();
    let deleted = Catalog::get_logical_model(&runtime, 40001).await.unwrap();
    assert_eq!(deleted.root.deleted_at, Some(102));
    assert_eq!(deleted.root.revision, 2);
    assert_eq!(
        count(db, "operation_audit", "id BETWEEN 64001 AND 64003"),
        0
    );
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
    super::model_business::fail_business(db, "request_patch_variant_version", "INSERT", true).await;
    assert!(
        Patch::create_with_id(&runtime, 45001, &input,)
            .await
            .is_err()
    );
    assert_eq!(count(db, "request_patch_variant", "id=45001"), 0);
    super::model_business::fail_business(db, "request_patch_variant_version", "INSERT", false)
        .await;
    let created = Patch::create_with_id(&runtime, 45001, &input)
        .await
        .unwrap();
    Patch::replace(&runtime, 45001, &input).await.unwrap();
    assert_eq!(count(db, "operation_audit", "id=65002"), 0);
    let mut changed = input.clone();
    changed.rules[0].value_json = Some(Some(serde_json::json!(0.271)));
    super::model_business::fail_business(db, "request_patch_variant_version", "INSERT", true).await;
    assert!(Patch::replace(&runtime, 45001, &changed,).await.is_err());
    assert_eq!(Patch::get(&runtime, 45001).await.unwrap(), created);
    super::model_business::fail_business(db, "request_patch_variant_version", "INSERT", false)
        .await;
    Patch::replace(&runtime, 45001, &changed).await.unwrap();
    super::model_business::fail_business(db, "request_patch_variant", "UPDATE", true).await;
    assert!(Patch::soft_delete(&runtime, 45001,).await.is_err());
    assert_eq!(
        Patch::get(&runtime, 45001)
            .await
            .unwrap()
            .variant
            .deleted_at,
        None
    );
    super::model_business::fail_business(db, "request_patch_variant", "UPDATE", false).await;
    Patch::soft_delete(&runtime, 45001).await.unwrap();
    assert_eq!(count(db, "operation_audit", "1=1"), 0);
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
    assert!(
        Catalog::insert_model_with_accounting_profiles(&runtime, gap.clone(), vec![])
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
    Catalog::insert_model_with_accounting_profiles(&runtime, complete, vec![initial])
        .await
        .unwrap();
    // Explicit incomplete internal fixture for the independent scene-ensure contract;
    // the public create path above still requires complete default profiles.
    Catalog::insert_model(&runtime, gap.clone()).await.unwrap();
    let mut missing = profile();
    missing.root.id = 34100;
    missing.root.model_id = 33100;
    missing.root.current_version_id = 34101;
    missing.current.id = 34101;
    missing.current.profile_id = 34100;
    missing.current.model_id = 33100;
    super::model_business::fail_business(db, "model_billing_profile_version", "INSERT", true).await;
    assert!(
        Catalog::insert_accounting_profile(&runtime, missing.clone())
            .await
            .is_err()
    );
    assert_eq!(count(db, "model_billing_profile", "id=34100"), 0);
    assert_eq!(count(db, "model_billing_profile_version", "id=34101"), 0);
    super::model_business::fail_business(db, "model_billing_profile_version", "INSERT", false)
        .await;
    Catalog::insert_accounting_profile(&runtime, missing)
        .await
        .unwrap();
    assert_eq!(count(db, "operation_audit", "id IN (81000,81001)"), 0);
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
    Catalog::insert_logical_model(&runtime, logical.clone(), &gap)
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
    super::logical::fail_business(db, true, true).await;
    assert!(
        Catalog::commit_logical_model(&runtime, 56000, rename.clone(), 101)
            .await
            .is_err()
    );
    assert_eq!(
        Catalog::get_logical_model(&runtime, 56000).await.unwrap(),
        logical
    );
    assert_eq!(count(db, "logical_model_version", "id=56002"), 0);
    super::logical::fail_business(db, true, false).await;
    Catalog::commit_logical_model(&runtime, 56000, rename, 101)
        .await
        .unwrap();
    assert_eq!(count(db, "operation_audit", "id IN (81002,81003)"), 0);
    let mut input = patch_input();
    input.model_id = Some(33100);
    input.suffix = Some("private-model-suffix".into());
    let preview = Patch::preview_create_public_names(&runtime, &input)
        .await
        .unwrap();
    let patch_id = preview.impact.root().id;
    super::model_business::fail_business(db, "request_patch_variant_version", "INSERT", true).await;
    assert!(
        Patch::apply_create(
            &runtime,
            patch_id,
            &input,
            preview.impact.contract_version(),
            preview.state_fingerprint,
        )
        .await
        .is_err()
    );
    assert_eq!(
        count(db, "request_patch_variant", &format!("id={patch_id}")),
        0
    );
    super::model_business::fail_business(db, "request_patch_variant_version", "INSERT", false)
        .await;
    assert!(
        Patch::apply_create(
            &runtime,
            patch_id,
            &input,
            preview.impact.contract_version() + 1,
            preview.state_fingerprint,
        )
        .await
        .is_err()
    );
    Patch::apply_create(
        &runtime,
        patch_id,
        &input,
        preview.impact.contract_version(),
        preview.state_fingerprint,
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
    Catalog::commit_model_with_accounting_profiles(&runtime, 33100, disable, vec![], 102)
        .await
        .unwrap();
    assert!(
        Patch::apply_replace(
            &runtime,
            patch_id,
            &input,
            stale.impact.contract_version(),
            stale.state_fingerprint,
        )
        .await
        .is_err()
    );
    assert_eq!(Patch::get(&runtime, patch_id).await.unwrap(), created);
    assert_eq!(count(db, "operation_audit", "id=81005"), 0);
    let preview = Patch::preview_replace_public_names(&runtime, patch_id, &input)
        .await
        .unwrap();
    super::model_business::fail_business(db, "request_patch_variant_version", "INSERT", true).await;
    assert!(
        Patch::apply_replace(
            &runtime,
            patch_id,
            &input,
            preview.impact.contract_version(),
            preview.state_fingerprint,
        )
        .await
        .is_err()
    );
    assert_eq!(Patch::get(&runtime, patch_id).await.unwrap(), created);
    super::model_business::fail_business(db, "request_patch_variant_version", "INSERT", false)
        .await;
    Patch::apply_replace(
        &runtime,
        patch_id,
        &input,
        preview.impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
    .unwrap();
    let preview = Patch::preview_delete_public_names(&runtime, patch_id)
        .await
        .unwrap();
    super::model_business::fail_business(db, "request_patch_variant", "UPDATE", true).await;
    assert!(
        Patch::apply_soft_delete(
            &runtime,
            patch_id,
            preview.impact.contract_version(),
            preview.state_fingerprint,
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
    super::model_business::fail_business(db, "request_patch_variant", "UPDATE", false).await;
    Patch::apply_soft_delete(
        &runtime,
        patch_id,
        preview.impact.contract_version(),
        preview.state_fingerprint,
    )
    .await
    .unwrap();
    Catalog::delete_logical_model(&runtime, 56000, 1, 103)
        .await
        .unwrap();
    assert_eq!(count(db, "operation_audit", "id=81007"), 0);
    super::model_business::fail_business(db, "model", "UPDATE", true).await;
    assert!(
        Catalog::delete_model(&runtime, 33100, 1, 103)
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
    super::model_business::fail_business(db, "model", "UPDATE", false).await;
    Catalog::delete_model(&runtime, 33100, 1, 103)
        .await
        .unwrap();
    assert_eq!(count(db, "operation_audit", "id=81009"), 0);
    assert_eq!(count(db, "operation_audit", "1=1"), 0);
}

#[tokio::test]
async fn sqlite_model_logical_and_patch_ignore_log_failure_and_preserve_atomicity() {
    contract(&TestDatabase::new_sqlite_source16_default("model-audit.sqlite").await).await;
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_model_logical_and_patch_ignore_log_failure_and_preserve_atomicity() {
    contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
