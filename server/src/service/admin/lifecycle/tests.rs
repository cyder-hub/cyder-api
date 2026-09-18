use std::sync::Arc;

use cyder_database::{TestDatabase, logical_model_lifecycle::QuickPublishRepositoryOutcome};
use cyder_domain::logical_model::lifecycle::LIFECYCLE_CONTRACT_VERSION;

use crate::service::{
    cache::{
        repository::{InjectedCacheOperation, SwitchableCacheRepository},
        types::{CacheApiKey, CacheModelsCatalog},
    },
    catalog::CatalogService,
};

use super::*;

const FIRST_KEY_ID: i64 = 501;
const SECOND_KEY_ID: i64 = 502;
const FIRST_KEY_HASH: &str = "z-hash";
const SECOND_KEY_HASH: &str = "a-hash";

struct Fixture {
    database: TestDatabase,
    catalog: Arc<CatalogService>,
    service: Arc<LifecycleAdminService>,
    models_cache: Arc<SwitchableCacheRepository<CacheModelsCatalog>>,
    api_key_cache: Arc<SwitchableCacheRepository<CacheApiKey>>,
}

async fn fixture(name: &str) -> Fixture {
    let database = TestDatabase::new_sqlite_default(name).await;
    database
        .execute_unbounded_fixture_batch(format!(
            "BEGIN;
             INSERT INTO provider (
                id, current_version_id, provider_key, current_name, revision,
                deleted_at, created_at, updated_at
             ) VALUES (10, 10010, 'lifecycle-provider', 'Lifecycle Provider', 0, NULL, 1, 1);
             INSERT INTO provider_version (
                id, provider_id, version_no, name, is_enabled,
                credential_selection_mode, created_at, channel_type,
                config_structure_version, config_json
             ) VALUES (10010, 10, 1, 'Lifecycle Provider', TRUE, 'QUEUE', 1,
                'OPENAI_COMPATIBLE', 1, json_object('base_url', 'https://lifecycle.example/v1', 'use_proxy', json('false')));
             INSERT INTO model (
                id, provider_id, current_version_id, current_public_name, model_kind,
                billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
             ) VALUES
                (20, 10, 10020, 'physical-a', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1),
                (21, 10, 10021, 'physical-b', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1);
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name, upstream_model_name,
                is_enabled, direct_access_enabled, created_at
             ) VALUES
                (10020, 20, 10, 1, 'physical-a', 'physical-a', TRUE, TRUE, 1),
                (10021, 21, 10, 1, 'physical-b', 'physical-b', TRUE, TRUE, 1);
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES (40, 10040, 'PublicChat', 'CHAT', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id, is_enabled, created_at
             ) VALUES (10040, 40, 1, 'PublicChat', 20, TRUE, 1);
             INSERT INTO api_key (
                id, current_version_id, current_name, description, revision,
                deleted_at, created_at, updated_at
             ) VALUES
                ({FIRST_KEY_ID}, 10501, 'First Key', NULL, 0, NULL, 1, 1),
                ({SECOND_KEY_ID}, 10502, 'Second Key', NULL, 0, NULL, 1, 1);
             INSERT INTO api_key_version (
                id, api_key_id, version_no, name, is_enabled, expires_at,
                default_action, rate_limit_rpm, max_concurrent_requests,
                quota_daily_requests, quota_daily_tokens, quota_monthly_tokens, created_at
             ) VALUES
                (10501, {FIRST_KEY_ID}, 1, 'First Key', TRUE, NULL, 'DENY', NULL, NULL, NULL, NULL, NULL, 1),
                (10502, {SECOND_KEY_ID}, 1, 'Second Key', TRUE, NULL, 'DENY', NULL, NULL, NULL, NULL, NULL, 1);
             INSERT INTO api_key_credential (
                id, api_key_id, api_key_hash, key_prefix, key_last4, secret_ciphertext,
                secret_nonce, secret_format_version, secret_key_fingerprint, created_at, revoked_at
             ) VALUES
                (11501, {FIRST_KEY_ID}, '{FIRST_KEY_HASH}', 'first', '0501', NULL, NULL, NULL, NULL, 1, NULL),
                (11502, {SECOND_KEY_ID}, '{SECOND_KEY_HASH}', 'second', '0502', NULL, NULL, NULL, NULL, 1, NULL);
             INSERT INTO api_key_version_acl_rule (
                api_key_version_id, rule_order, is_enabled, effect, target_kind,
                provider_id, model_id, logical_model_id, note
             ) VALUES
                (10501, 1, TRUE, 'ALLOW', 'LOGICAL_MODEL', NULL, NULL, 40, NULL),
                (10502, 1, FALSE, 'ALLOW', 'LOGICAL_MODEL', NULL, NULL, 40, NULL);
             COMMIT;"
        ))
        .await;
    let models_cache = Arc::new(SwitchableCacheRepository::<CacheModelsCatalog>::new());
    let api_key_cache = Arc::new(SwitchableCacheRepository::<CacheApiKey>::new());
    let mut catalog = CatalogService::new(database.runtime(), true).await;
    catalog.set_models_catalog_cache_for_test(models_cache.clone());
    catalog.set_api_key_cache_for_test(api_key_cache.clone());
    let catalog = Arc::new(catalog);
    catalog.get_models_catalog().await.unwrap();
    catalog
        .get_api_key_by_hash(FIRST_KEY_HASH)
        .await
        .unwrap()
        .unwrap();
    catalog
        .get_api_key_by_hash(SECOND_KEY_HASH)
        .await
        .unwrap()
        .unwrap();
    let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let service = Arc::new(LifecycleAdminService::new(runner));
    Fixture {
        database,
        catalog,
        service,
        models_cache,
        api_key_cache,
    }
}

#[tokio::test]
async fn quick_publish_create_noop_and_switch_required_have_exact_effects() {
    let fixture = fixture("r52-lifecycle-admin-quick.sqlite").await;
    fixture.service.mutation_runner().drain_mutation_events();
    let writes_before = fixture.models_cache.positive_write_count();
    let created = fixture
        .service
        .quick_publish(20, Some("QuickPublic".to_string()))
        .await
        .unwrap();
    let QuickPublishRepositoryOutcome::Created { logical_model } = created else {
        panic!("first quick publish must create")
    };
    assert_eq!(
        fixture.models_cache.positive_write_count(),
        writes_before + 1
    );
    let event = fixture.service.mutation_runner().drain_mutation_events();
    assert_eq!(event.len(), 1);
    assert_eq!(
        event[0].event_name(),
        "manager.logical_model_quick_published"
    );

    let writes_before_noop = fixture.models_cache.positive_write_count();
    let unchanged = fixture
        .service
        .quick_publish(20, Some("QuickPublic".to_string()))
        .await
        .unwrap();
    assert!(matches!(
        unchanged,
        QuickPublishRepositoryOutcome::Unchanged { logical_model: value }
            if value.id == logical_model.id && value.revision == logical_model.revision
    ));
    assert_eq!(
        fixture.models_cache.positive_write_count(),
        writes_before_noop
    );
    assert!(
        fixture
            .service
            .mutation_runner()
            .drain_mutation_events()
            .is_empty()
    );

    let switch_required = fixture
        .service
        .quick_publish(21, Some("QuickPublic".to_string()))
        .await
        .unwrap();
    assert!(matches!(
        switch_required,
        QuickPublishRepositoryOutcome::SwitchRequiresConfirmation { logical_model: value, .. }
            if value.id == logical_model.id
    ));
    assert_eq!(
        fixture.models_cache.positive_write_count(),
        writes_before_noop
    );
    assert!(
        fixture
            .service
            .mutation_runner()
            .drain_mutation_events()
            .is_empty()
    );
}

#[tokio::test]
async fn switch_noop_and_change_preserve_publish_mutation_event_and_sorted_acl_contract() {
    let fixture = fixture("r52-lifecycle-admin-switch.sqlite").await;
    fixture.catalog.drain_api_key_acl_fence_order_for_test();
    fixture.service.mutation_runner().drain_mutation_events();
    let noop_preview = fixture
        .service
        .preview_target_switch(40, 20, 0)
        .await
        .unwrap();
    let model_writes_before = fixture.models_cache.positive_write_count();
    let acl_writes_before = fixture.api_key_cache.positive_write_count();
    let noop = fixture
        .service
        .apply_target_switch(
            40,
            20,
            0,
            LIFECYCLE_CONTRACT_VERSION,
            noop_preview.state_fingerprint,
        )
        .await
        .unwrap();
    assert!(!noop.changed);
    assert_eq!(
        fixture.models_cache.positive_write_count(),
        model_writes_before
    );
    assert_eq!(
        fixture.api_key_cache.positive_write_count(),
        acl_writes_before
    );
    assert_eq!(
        fixture.catalog.drain_api_key_acl_fence_order_for_test(),
        vec![SECOND_KEY_ID, FIRST_KEY_ID],
        "multi-key ACL fences must follow hash byte order"
    );
    assert!(
        fixture
            .service
            .mutation_runner()
            .drain_mutation_events()
            .is_empty()
    );

    let preview = fixture
        .service
        .preview_target_switch(40, 21, 0)
        .await
        .unwrap();
    let changed = fixture
        .service
        .apply_target_switch(
            40,
            21,
            0,
            LIFECYCLE_CONTRACT_VERSION,
            preview.state_fingerprint,
        )
        .await
        .unwrap();
    assert!(changed.changed);
    assert_eq!(changed.receipt.resulting_logical_revision, Some(1));
    assert_eq!(
        fixture.catalog.drain_api_key_acl_fence_order_for_test(),
        vec![SECOND_KEY_ID, FIRST_KEY_ID]
    );
    assert_eq!(
        fixture.models_cache.positive_write_count(),
        model_writes_before + 1
    );
    assert_eq!(
        fixture.api_key_cache.positive_write_count(),
        acl_writes_before + 2
    );
    let event = fixture.service.mutation_runner().drain_mutation_events();
    assert_eq!(event.len(), 1);
    assert_eq!(
        event[0].event_name(),
        "manager.logical_model_target_switched"
    );
    assert!(
        event[0]
            .fields()
            .iter()
            .any(|field| field.key() == "old_revision" && field.value() == "0")
    );
    assert!(
        event[0]
            .fields()
            .iter()
            .any(|field| field.key() == "resulting_revision" && field.value() == "1")
    );
}

#[tokio::test]
async fn committed_models_and_acl_failures_return_receipt_and_stay_fail_closed() {
    let fixture = fixture("r52-lifecycle-admin-committed-failure.sqlite").await;
    let preview = fixture
        .service
        .preview_delete_logical_model(40)
        .await
        .unwrap();
    fixture.models_cache.fail(InjectedCacheOperation::Set);
    fixture.api_key_cache.fail(InjectedCacheOperation::Set);
    let error = fixture
        .service
        .apply_delete_logical_model(40, LIFECYCLE_CONTRACT_VERSION, preview.state_fingerprint)
        .await
        .unwrap_err();
    let LifecycleAdminError::RuntimeSync { receipt, failures } = error else {
        panic!("committed sync failure must preserve its receipt")
    };
    assert!(matches!(
        receipt,
        LifecycleAdminCommitReceipt::Lifecycle { receipt }
            if receipt.operation == LifecycleOperation::DeleteLogicalModel
                && receipt.root.id == 40
                && receipt.affected_api_key_ids == vec![FIRST_KEY_ID, SECOND_KEY_ID]
    ));
    assert_eq!(
        failures,
        vec![
            LifecycleRuntimeSyncFailure::ModelsCatalog {
                stage: CatalogSyncStage::Publish,
            },
            LifecycleRuntimeSyncFailure::ApiKeyAcl {
                api_key_id: SECOND_KEY_ID,
                stage: CatalogSyncStage::Publish,
            },
            LifecycleRuntimeSyncFailure::ApiKeyAcl {
                api_key_id: FIRST_KEY_ID,
                stage: CatalogSyncStage::Publish,
            },
        ]
    );
    assert_eq!(
        fixture.catalog.models_catalog_trust_state_for_test().await,
        "stale"
    );
    assert_eq!(
        fixture
            .catalog
            .api_key_acl_trust_state_for_test(FIRST_KEY_HASH)
            .await,
        "stale"
    );
    assert!(fixture.catalog.get_models_catalog().await.is_err());
    assert!(
        fixture
            .catalog
            .get_api_key_by_hash(FIRST_KEY_HASH)
            .await
            .is_err()
    );
    let event = fixture.service.mutation_runner().drain_mutation_events();
    assert_eq!(
        event.len(),
        1,
        "committed failures must still be emitted_event"
    );

    fixture.models_cache.fail(InjectedCacheOperation::None);
    fixture.api_key_cache.fail(InjectedCacheOperation::None);
    assert!(fixture.catalog.get_models_catalog().await.is_ok());
    let healed_key = fixture
        .catalog
        .get_api_key_by_hash(FIRST_KEY_HASH)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(healed_key.acl_rules.len(), 1);
    assert!(!healed_key.acl_rules[0].is_enabled);
    assert_eq!(
        fixture.catalog.models_catalog_trust_state_for_test().await,
        "trusted"
    );
    assert_eq!(
        fixture
            .catalog
            .api_key_acl_trust_state_for_test(FIRST_KEY_HASH)
            .await,
        "trusted"
    );
}

#[tokio::test]
async fn stale_apply_recovers_runtime_and_caller_abort_cannot_cancel_owned_mutation() {
    let fixture = fixture("r52-lifecycle-admin-recovery-cancel.sqlite").await;
    let stale = fixture
        .service
        .preview_target_switch(40, 21, 0)
        .await
        .unwrap();
    fixture
        .database
        .execute_sqlite_batch("UPDATE logical_model SET updated_at = 2 WHERE id = 40;")
        .await
        .unwrap();
    let stale_error = fixture
        .service
        .apply_target_switch(
            40,
            21,
            0,
            LIFECYCLE_CONTRACT_VERSION,
            stale.state_fingerprint,
        )
        .await
        .unwrap_err();
    assert!(matches!(
        stale_error,
        LifecycleAdminError::Repository(LifecycleRepositoryError::LifecycleStateConflict { .. })
    ));
    assert_eq!(
        fixture.catalog.models_catalog_trust_state_for_test().await,
        "trusted"
    );
    assert_eq!(
        fixture
            .service
            .preview_target_switch(40, 21, 0)
            .await
            .unwrap()
            .projection
            .logical_models()[0]
            .target_model_id,
        20
    );
    assert!(
        fixture
            .service
            .mutation_runner()
            .drain_mutation_events()
            .is_empty()
    );

    let delete_preview = fixture
        .service
        .preview_delete_logical_model(40)
        .await
        .unwrap();
    let fence_gate = fixture
        .service
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let effects_gate = fixture
        .service
        .mutation_runner()
        .pause_before_effects_for_test();
    let caller = {
        let service = Arc::clone(&fixture.service);
        tokio::spawn(async move {
            service
                .apply_delete_logical_model(
                    40,
                    LIFECYCLE_CONTRACT_VERSION,
                    delete_preview.state_fingerprint,
                )
                .await
        })
    };
    fence_gate.wait_until_reached().await;
    assert_eq!(
        fixture.catalog.models_catalog_trust_state_for_test().await,
        "mutating"
    );
    caller.abort();
    fence_gate.resume();
    effects_gate.wait_until_reached().await;
    assert_eq!(
        fixture.catalog.models_catalog_trust_state_for_test().await,
        "trusted"
    );
    effects_gate.resume();
    effects_gate.wait_until_completed().await;
    assert!(
        matches!(
            fixture.service.preview_delete_logical_model(40).await,
            Err(LifecycleAdminError::Repository(
                LifecycleRepositoryError::NotFound { .. }
            ))
        ),
        "the detached lifecycle owner must finish after caller cancellation"
    );
    assert_eq!(
        fixture
            .service
            .mutation_runner()
            .drain_mutation_events()
            .len(),
        1
    );
}

#[tokio::test]
async fn stale_switch_revision_uses_apply_conflict_semantics() {
    let fixture = fixture("r52-lifecycle-admin-stale-switch-revision.sqlite").await;
    let preview = fixture
        .service
        .preview_target_switch(40, 21, 0)
        .await
        .unwrap();
    fixture
        .database
        .execute_sqlite_batch(
            "UPDATE logical_model SET revision = 1, updated_at = 2 WHERE id = 40;",
        )
        .await
        .unwrap();

    let error = fixture
        .service
        .apply_target_switch(
            40,
            21,
            0,
            LIFECYCLE_CONTRACT_VERSION,
            preview.state_fingerprint,
        )
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        LifecycleAdminError::Repository(LifecycleRepositoryError::LifecycleStateConflict {
            operation: LifecycleOperation::TargetSwitch,
            root: LifecycleRoot {
                kind: LifecycleRootKind::LogicalModel,
                id: 40,
            },
        })
    ));
}
