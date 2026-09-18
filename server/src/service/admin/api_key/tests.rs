use std::{env, sync::Arc, time::Duration};

use crate::config::SecretEncryptionConfig;
use crate::service::catalog::CatalogService;
use crate::service::runtime::credit::{CreditRuntimeService, MemoryCreditRuntimeStore};
use crate::service::secret_encryption::SecretEncryptionService;
use cyder_database::TestDatabase;
use cyder_database::api_key::{CreateApiKeyPayload, RequiredNullable};
use cyder_database::credit_account::CreditAccountRepository;
use cyder_database::error::PersistenceError;
use cyder_domain::api_key::{ApiKeyAclRuleInput, hash_api_key};
use cyder_domain::credit::CreditReplenishmentPlanPayload;
use cyder_domain::enums::{
    Action, CreditAccountStatus, CreditReplenishmentInterval, CreditReplenishmentMode, RuleScope,
};

use super::{
    AdminMutationRunner, ApiKeyAdminError, ApiKeyAdminService, UpdateApiKeyMetadataPayload,
};
use crate::service::admin::lifecycle::LifecycleAdminService;
use cyder_domain::logical_model::lifecycle::LIFECYCLE_CONTRACT_VERSION;

const CURRENT_KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_SMOKE_DATABASE: &str = "cyder_schema_test";

type SecretTuple = (
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
);

fn config(mode: &str) -> SecretEncryptionConfig {
    serde_yaml::from_str(&format!(
        "downstream_mode: {mode}\nencryption_key: '{CURRENT_KEY}'\n"
    ))
    .expect("secret encryption test config should parse")
}

async fn service(
    mode: &str,
    database: &TestDatabase,
) -> (
    ApiKeyAdminService,
    Arc<CatalogService>,
    Arc<SecretEncryptionService>,
) {
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let encryption = Arc::new(SecretEncryptionService::from_config(&config(mode)));
    let mutation_runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
    let credit_runtime = Arc::new(CreditRuntimeService::new(
        database.runtime(),
        Arc::new(MemoryCreditRuntimeStore::default()),
    ));
    (
        ApiKeyAdminService::new(
            mutation_runner,
            Arc::clone(&encryption),
            chrono_tz::UTC,
            credit_runtime,
        ),
        catalog,
        encryption,
    )
}

fn payload(name: &str) -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: name.to_string(),
        description: Some("R2.6 lifecycle test".to_string()),
        default_action: Some(Action::Allow),
        is_enabled: Some(true),
        expires_at: None,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        quota_daily_requests: None,
        quota_daily_tokens: None,
        quota_monthly_tokens: None,
        acl_rules: None,
        credit_account:
            cyder_database::api_key::CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                cyder_domain::credit::AccountCurrency::Cny,
            ),
    }
}

async fn load_secret_tuple(database: &TestDatabase, id_value: i64) -> SecretTuple {
    cyder_database::api_key::ApiKeyRepository::secret_tuple_for_test(database, id_value)
        .await
        .expect("stored secret tuple should load")
}

async fn update_fingerprint(database: &TestDatabase, id_value: i64, fingerprint: &str) {
    cyder_database::api_key::ApiKeyRepository::update_secret_fingerprint_for_test(
        database,
        id_value,
        fingerprint.to_string(),
    )
    .await
    .expect("fingerprint fixture should update");
}

async fn corrupt_ciphertext(database: &TestDatabase, id_value: i64) {
    cyder_database::api_key::ApiKeyRepository::corrupt_secret_ciphertext_for_test(
        database, id_value,
    )
    .await
    .expect("ciphertext fixture should update");
}

async fn execute_sql(database: &TestDatabase, sql: &str) {
    database
        .execute_sqlite_batch(sql)
        .await
        .expect("sqlite test SQL should execute");
}

#[tokio::test]
async fn downstream_api_key_secret_lifecycle_obeys_modes_and_preserves_history() {
    let database = TestDatabase::new_sqlite_default("downstream-secret-lifecycle.sqlite").await;
    (async {
        let (recoverable, _, _) = service("recoverable", &database).await;
        let created = recoverable
            .create_api_key(payload("recoverable-key"))
            .await
            .expect("recoverable key should create");
        let id = created.detail.id;
        let raw = created.reveal.api_key.clone();
        assert!(created.detail.can_reveal);
        assert!(created.reveal.can_reveal);
        assert_eq!(
            cyder_database::api_key::ApiKeyRepository::get_by_hash(&database, &hash_api_key(&raw))
                .await
                .expect("created hash lookup should succeed")
                .expect("created hash should authenticate")
                .id,
            id
        );
        let stored_before = load_secret_tuple(&database, id).await;
        assert!(stored_before.0.is_some());
        assert!(!format!("{created:?}").contains(&raw));
        assert_eq!(
            recoverable
                .reveal_api_key(id)
                .await
                .expect("current recoverable key should reveal")
                .api_key,
            raw
        );

        let disabled = recoverable
            .update_api_key(
                id,
                UpdateApiKeyMetadataPayload {
                    is_enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
            .expect("key should disable");
        assert!(!disabled.is_enabled);
        assert!(disabled.can_reveal);
        assert_eq!(load_secret_tuple(&database, id).await, stored_before);
        assert_eq!(
            recoverable
                .reveal_api_key(id)
                .await
                .expect("disabled key remains revealable")
                .api_key,
            raw
        );

        let (one_time, _, _) = service("one_time", &database).await;
        assert!(
            !one_time
                .get_api_key_detail(id)
                .await
                .expect("one-time detail should load")
                .can_reveal
        );
        assert!(matches!(
            one_time.reveal_api_key(id).await,
            Err(ApiKeyAdminError::SecretUnavailable)
        ));
        assert_eq!(load_secret_tuple(&database, id).await, stored_before);

        let (recoverable_again, _, _) = service("recoverable", &database).await;
        assert!(
            recoverable_again
                .get_api_key_detail(id)
                .await
                .expect("recoverable detail should load")
                .can_reveal
        );
        assert_eq!(
            recoverable_again
                .reveal_api_key(id)
                .await
                .expect("same current key should restore reveal")
                .api_key,
            raw
        );
        assert!(
            recoverable_again
                .list_api_keys()
                .await
                .expect("recoverable list should load")
                .into_iter()
                .find(|item| item.id == id)
                .expect("created key should be listed")
                .can_reveal
        );

        let one_time_rotated = one_time
            .rotate_api_key(id)
            .await
            .expect("one-time rotation should replace the secret");
        assert_ne!(one_time_rotated.api_key, raw);
        assert!(!one_time_rotated.can_reveal);
        assert_eq!(
            load_secret_tuple(&database, id).await,
            (None, None, None, None)
        );
        assert!(
            !recoverable_again
                .get_api_key_detail(id)
                .await
                .expect("rotated detail should load")
                .can_reveal
        );

        let recoverable_rotated = recoverable_again
            .rotate_api_key(id)
            .await
            .expect("recoverable rotation should replace and retain the secret");
        assert!(recoverable_rotated.can_reveal);
        assert_eq!(
            recoverable_again
                .reveal_api_key(id)
                .await
                .expect("recoverable rotation should remain revealable")
                .api_key,
            recoverable_rotated.api_key
        );

        let one_time_created = one_time
            .create_api_key(payload("one-time-key"))
            .await
            .expect("one-time key should create");
        assert!(!one_time_created.detail.can_reveal);
        assert!(!one_time_created.reveal.can_reveal);
        assert_eq!(
            load_secret_tuple(&database, one_time_created.detail.id).await,
            (None, None, None, None)
        );
        assert!(matches!(
            one_time.reveal_api_key(one_time_created.detail.id).await,
            Err(ApiKeyAdminError::SecretUnavailable)
        ));
    })
    .await;
}

#[tokio::test]
async fn downstream_api_key_secret_lifecycle_degrades_unknown_and_corrupt_records() {
    let database = TestDatabase::new_sqlite_default("downstream-secret-degraded.sqlite").await;
    (async {
        let (service, _, _) = service("recoverable", &database).await;
        let unknown = service
            .create_api_key(payload("unknown-fingerprint"))
            .await
            .expect("unknown fixture should create");
        update_fingerprint(&database, unknown.detail.id, &"f".repeat(64)).await;
        assert!(
            !service
                .get_api_key_detail(unknown.detail.id)
                .await
                .expect("unknown detail should load")
                .can_reveal
        );
        assert!(matches!(
            service.reveal_api_key(unknown.detail.id).await,
            Err(ApiKeyAdminError::SecretUnavailable)
        ));

        let corrupt = service
            .create_api_key(payload("corrupt-ciphertext"))
            .await
            .expect("corrupt fixture should create");
        corrupt_ciphertext(&database, corrupt.detail.id).await;
        assert!(
            service
                .get_api_key_detail(corrupt.detail.id)
                .await
                .expect("current metadata should remain reveal eligible")
                .can_reveal
        );
        assert!(matches!(
            service.reveal_api_key(corrupt.detail.id).await,
            Err(ApiKeyAdminError::SecretUnavailable)
        ));
        assert_eq!(
            cyder_database::api_key::ApiKeyRepository::get_by_hash(
                &database,
                &hash_api_key(&corrupt.reveal.api_key)
            )
            .await
            .expect("corrupt ciphertext hash lookup should succeed")
            .expect("corrupt ciphertext must not break hash authentication")
            .id,
            corrupt.detail.id
        );
    })
    .await;
}

#[tokio::test]
async fn downstream_api_key_rotation_invalidates_old_cache_and_delete_clears_secret() {
    let database = TestDatabase::new_sqlite_default("downstream-secret-rotate-delete.sqlite").await;
    (async {
        let (service, catalog, _) = service("recoverable", &database).await;
        let created = service
            .create_api_key(payload("rotate-key"))
            .await
            .expect("key should create");
        let id = created.detail.id;
        let credit_account_id = created.detail.credit_account.id;
        let old_raw = created.reveal.api_key;
        assert!(
            catalog
                .get_api_key(&old_raw)
                .await
                .expect("old cache lookup should work")
                .is_some()
        );

        let rotated = service.rotate_api_key(id).await.expect("key should rotate");
        assert_ne!(rotated.api_key, old_raw);
        assert!(
            catalog
                .get_api_key(&old_raw)
                .await
                .expect("old cache lookup should complete")
                .is_none()
        );
        assert!(
            catalog
                .get_api_key(&rotated.api_key)
                .await
                .expect("new cache lookup should work")
                .is_some()
        );
        assert!(matches!(
            cyder_database::api_key::ApiKeyRepository::get_by_hash(
                &database,
                &hash_api_key(&old_raw)
            )
            .await,
            Ok(None)
        ));
        assert_eq!(
            service
                .reveal_api_key(id)
                .await
                .expect("rotated key should reveal")
                .api_key,
            rotated.api_key
        );

        service
            .delete_api_key(id)
            .await
            .expect("key should soft delete");
        assert!(matches!(
            cyder_database::api_key::ApiKeyRepository::get_by_id(&database, id).await,
            Err(PersistenceError::DatabaseFatal(Some(message))) if message == "Record not found"
        ));
        assert!(matches!(
            cyder_database::api_key::ApiKeyRepository::secret_tuple_for_test(
                database.runtime().as_ref(),
                id,
            )
            .await,
            Err(PersistenceError::DatabaseFatal(Some(message))) if message == "Record not found"
        ));
        assert_eq!(
            CreditAccountRepository::load(database.runtime().as_ref(), credit_account_id)
                .await
                .unwrap()
                .unwrap()
                .status,
            CreditAccountStatus::Closed
        );
    })
    .await;
}

#[tokio::test]
async fn api_key_list_enriches_credit_summaries_with_live_in_flight_counts() {
    let database = TestDatabase::new_sqlite_default("api-key-list-in-flight.sqlite").await;
    let (service, _, _) = service("recoverable", &database).await;
    let created = service
        .create_api_key(payload("list-in-flight"))
        .await
        .expect("key should create");
    let account_id = created.detail.credit_account.id;
    let mut runtime_account =
        CreditAccountRepository::load(database.runtime().as_ref(), account_id)
            .await
            .unwrap()
            .unwrap();
    runtime_account.projection.revision = 1;
    runtime_account.projection.available_amount_picos = 1;
    service
        .credit_runtime
        .publish_snapshot(&runtime_account)
        .await
        .unwrap();
    let lease = service.credit_runtime.admit(account_id).await.unwrap();

    let listed = service.list_api_keys().await.unwrap();
    assert_eq!(
        listed
            .iter()
            .find(|summary| summary.id == created.detail.id)
            .unwrap()
            .credit_account
            .in_flight_count,
        1
    );
    lease.release().await;
}

#[tokio::test]
async fn cancelled_api_key_update_still_invalidates_the_committed_cache_entry() {
    let database =
        TestDatabase::new_sqlite_default("downstream-api-key-cancelled-update.sqlite").await;
    let (service, catalog, _) = service("recoverable", &database).await;
    let service = Arc::new(service);
    let created = service
        .create_api_key(payload("cancelled-update"))
        .await
        .expect("key should create");
    let id = created.detail.id;
    let raw = created.reveal.api_key;
    assert!(
        catalog
            .get_api_key(&raw)
            .await
            .expect("cache should warm")
            .is_some()
    );
    service.mutation_runner().drain_mutation_events();

    let gate = service.mutation_runner().pause_before_effects_for_test();
    let updating_service = Arc::clone(&service);
    let caller = tokio::spawn(async move {
        updating_service
            .update_api_key(
                id,
                UpdateApiKeyMetadataPayload {
                    is_enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(2), gate.wait_until_reached())
        .await
        .expect("update should commit and reach post-commit effects");
    caller.abort();
    let _ = caller.await;

    assert!(
        !cyder_database::api_key::ApiKeyRepository::get_by_id(&database, id)
            .await
            .expect("committed key should load")
            .is_enabled
    );
    assert!(
        catalog
            .get_api_key(&raw)
            .await
            .expect("pre-invalidation cache lookup should work")
            .is_some(),
        "the gate should prove the stale cache entry existed after commit"
    );

    gate.resume();
    tokio::time::timeout(Duration::from_secs(2), gate.wait_until_completed())
        .await
        .expect("detached mutation owner should finish post-commit effects");
    assert!(
        catalog
            .get_api_key(&raw)
            .await
            .expect("invalidated cache lookup should work")
            .is_none()
    );
    let events = service.mutation_runner().drain_mutation_events();
    let event = events
        .iter()
        .find(|event| event.event_name() == "manager.api_key_updated")
        .expect("committed API key update should emit a mutation event");
    assert!(
        event
            .fields()
            .iter()
            .any(|field| { field.key() == "api_key_id" && field.value() == id.to_string() })
    );
    for forbidden in [
        "api_key_name",
        "description",
        "key_prefix",
        "key_last4",
        "api_key",
    ] {
        assert!(event.fields().iter().all(|field| field.key() != forbidden));
    }
}

#[tokio::test]
async fn api_key_admin_acl_update_owns_fence_recovery_and_publishes_logical_rule() {
    let database = TestDatabase::new_sqlite_default("r51-api-key-admin-acl-fence.sqlite").await;
    database
        .execute_unbounded_fixture_batch(
            "BEGIN;
             INSERT INTO provider (
                id, current_version_id, provider_key, current_name, revision,
                deleted_at, created_at, updated_at
             ) VALUES (85001, 185001, 'r51-admin-acl-provider', 'R5.1 Admin ACL Provider', 0, NULL, 1, 1);
             INSERT INTO provider_version (
                id, provider_id, version_no, name, is_enabled,
                credential_selection_mode, created_at, channel_type,
                config_structure_version, config_json
             ) VALUES (185001, 85001, 1, 'R5.1 Admin ACL Provider', TRUE, 'QUEUE', 1,
                'OPENAI_COMPATIBLE', 1, json_object('base_url', 'https://acl.example/v1', 'use_proxy', json('false')));
             INSERT INTO model (
                id, provider_id, current_version_id, current_public_name, model_kind,
                billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
             ) VALUES (85002, 85001, 185002, 'r51-admin-acl-target', 'CHAT', 'METERED', NULL, 0, NULL, 1, 1);
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name, upstream_model_name,
                is_enabled, direct_access_enabled, created_at
             ) VALUES (185002, 85002, 85001, 1, 'r51-admin-acl-target', 'r51-admin-acl-target', TRUE, TRUE, 1);
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES (85003, 185003, 'r51-admin-acl-logical', 'CHAT', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id, is_enabled, created_at
             ) VALUES (185003, 85003, 1, 'r51-admin-acl-logical', 85002, TRUE, 1);
             COMMIT;",
        )
        .await;
    let (service, catalog, _) = service("recoverable", &database).await;
    let created = service
        .create_api_key(payload("r51-admin-acl-key"))
        .await
        .unwrap();
    let raw = created.reveal.api_key;
    let api_key_hash = hash_api_key(&raw);
    assert!(
        catalog
            .get_api_key(&raw)
            .await
            .unwrap()
            .unwrap()
            .acl_rules
            .is_empty()
    );

    let invalid_rule = ApiKeyAclRuleInput {
        id: None,
        effect: Action::Deny,
        scope: RuleScope::LogicalModel,
        provider_id: None,
        model_id: None,
        logical_model_id: Some(999_999),
        priority: 1,
        is_enabled: Some(true),
        description: None,
    };
    assert!(
        service
            .update_api_key(
                created.detail.id,
                UpdateApiKeyMetadataPayload {
                    acl_rules: Some(vec![invalid_rule.clone()]),
                    ..Default::default()
                },
            )
            .await
            .is_err()
    );
    assert_eq!(
        catalog
            .api_key_acl_trust_state_for_test(&api_key_hash)
            .await,
        "trusted"
    );
    assert!(
        catalog
            .get_api_key(&raw)
            .await
            .unwrap()
            .unwrap()
            .acl_rules
            .is_empty(),
        "failed DB transaction must restore the previous trusted ACL snapshot"
    );

    let updated = service
        .update_api_key(
            created.detail.id,
            UpdateApiKeyMetadataPayload {
                acl_rules: Some(vec![ApiKeyAclRuleInput {
                    logical_model_id: Some(85_003),
                    ..invalid_rule
                }]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(updated.acl_rules.len(), 1);
    assert_eq!(updated.acl_rules[0].scope, RuleScope::LogicalModel);
    let cached = catalog.get_api_key(&raw).await.unwrap().unwrap();
    assert_eq!(cached.acl_rules.len(), 1);
    assert_eq!(cached.acl_rules[0].effect, Action::Deny);
    assert_eq!(cached.acl_rules[0].logical_model_id, Some(85_003));
    assert_eq!(
        catalog
            .api_key_acl_trust_state_for_test(&api_key_hash)
            .await,
        "trusted"
    );
}

#[tokio::test]
async fn api_key_acl_update_and_delete_serialize_with_existing_lifecycle_fence() {
    let database = TestDatabase::new_sqlite_default("r52-api-key-lifecycle-fence.sqlite").await;
    let (service, catalog, _) = service("recoverable", &database).await;
    let service = Arc::new(service);
    let created = service
        .create_api_key(payload("r52-lifecycle-concurrency"))
        .await
        .unwrap();
    let id = created.detail.id;
    let api_key_hash = hash_api_key(&created.reveal.api_key);

    let lifecycle_fence = catalog.begin_api_key_acl_mutation(id, &api_key_hash).await;
    let update = {
        let service = Arc::clone(&service);
        tokio::spawn(async move {
            service
                .update_api_key(
                    id,
                    UpdateApiKeyMetadataPayload {
                        acl_rules: Some(Vec::new()),
                        ..Default::default()
                    },
                )
                .await
        })
    };
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(
        !update.is_finished(),
        "ACL update must wait for an existing lifecycle fence"
    );
    catalog
        .finish_api_key_acl_mutation_uncommitted(lifecycle_fence)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), update)
        .await
        .expect("ACL update must not deadlock")
        .unwrap()
        .unwrap();
    assert_eq!(
        catalog
            .api_key_acl_trust_state_for_test(&api_key_hash)
            .await,
        "trusted"
    );

    let lifecycle_fence = catalog.begin_api_key_acl_mutation(id, &api_key_hash).await;
    let delete = {
        let service = Arc::clone(&service);
        tokio::spawn(async move { service.delete_api_key(id).await })
    };
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(
        !delete.is_finished(),
        "API key delete must wait for an existing lifecycle fence"
    );
    catalog
        .finish_api_key_acl_mutation_uncommitted(lifecycle_fence)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), delete)
        .await
        .expect("API key delete must not deadlock")
        .unwrap()
        .unwrap();
    assert_eq!(
        catalog
            .api_key_acl_trust_state_for_test(&api_key_hash)
            .await,
        "trusted"
    );
    assert!(matches!(
        cyder_database::api_key::ApiKeyRepository::get_by_id(&database, id).await,
        Err(PersistenceError::DatabaseFatal(Some(message))) if message == "Record not found"
    ));
}

#[tokio::test]
async fn late_acl_create_and_replace_cannot_commit_after_lifecycle_delete() {
    let database = TestDatabase::new_sqlite_default("r52-api-key-lifecycle-barrier.sqlite").await;
    database
        .execute_unbounded_fixture_batch(
            "BEGIN;
             INSERT INTO provider (
                id, current_version_id, provider_key, current_name, revision,
                deleted_at, created_at, updated_at
             ) VALUES (86001, 186001, 'acl-barrier-provider', 'ACL Barrier Provider', 0, NULL, 1, 1);
             INSERT INTO provider_version (
                id, provider_id, version_no, name, is_enabled,
                credential_selection_mode, created_at, channel_type,
                config_structure_version, config_json
             ) VALUES (186001, 86001, 1, 'ACL Barrier Provider', TRUE, 'QUEUE', 1,
                'OPENAI_COMPATIBLE', 1, json_object('base_url', 'https://acl-barrier.example/v1', 'use_proxy', json('false')));
             INSERT INTO model (
                id, provider_id, current_version_id, current_public_name, model_kind,
                billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
             ) VALUES (86002, 86001, 186002, 'acl-barrier-model', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1);
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name, upstream_model_name,
                is_enabled, direct_access_enabled, created_at
             ) VALUES (186002, 86002, 86001, 1, 'acl-barrier-model', 'acl-barrier-model', TRUE, TRUE, 1);
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES (86003, 186003, 'AclBarrierLogical', 'CHAT', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id, is_enabled, created_at
             ) VALUES (186003, 86003, 1, 'AclBarrierLogical', 86002, TRUE, 1);
             COMMIT;",
        )
        .await;
    let (api_key_service, _, _) = service("recoverable", &database).await;
    let runner = Arc::clone(api_key_service.mutation_runner());
    let api_key_service = Arc::new(api_key_service);
    let lifecycle_service = Arc::new(LifecycleAdminService::new(Arc::clone(&runner)));
    let existing = api_key_service
        .create_api_key(payload("acl-barrier-existing"))
        .await
        .unwrap();
    let preview = lifecycle_service
        .preview_delete_logical_model(86_003)
        .await
        .unwrap();
    let gate = runner.pause_after_models_fence_for_test();
    let deletion = {
        let lifecycle_service = Arc::clone(&lifecycle_service);
        tokio::spawn(async move {
            lifecycle_service
                .apply_delete_logical_model(
                    86_003,
                    LIFECYCLE_CONTRACT_VERSION,
                    preview.state_fingerprint,
                )
                .await
        })
    };
    gate.wait_until_reached().await;

    let rule = ApiKeyAclRuleInput {
        id: None,
        effect: Action::Allow,
        scope: RuleScope::LogicalModel,
        provider_id: None,
        model_id: None,
        logical_model_id: Some(86_003),
        priority: 0,
        is_enabled: Some(true),
        description: None,
    };
    let replacement = {
        let api_key_service = Arc::clone(&api_key_service);
        let rule = rule.clone();
        let id = existing.detail.id;
        tokio::spawn(async move {
            api_key_service
                .update_api_key(
                    id,
                    UpdateApiKeyMetadataPayload {
                        acl_rules: Some(vec![rule]),
                        ..Default::default()
                    },
                )
                .await
        })
    };
    let creation = {
        let api_key_service = Arc::clone(&api_key_service);
        let mut late_payload = payload("acl-barrier-late-create");
        late_payload.acl_rules = Some(vec![rule]);
        tokio::spawn(async move { api_key_service.create_api_key(late_payload).await })
    };
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(!replacement.is_finished());
    assert!(!creation.is_finished());

    gate.resume();
    tokio::time::timeout(Duration::from_secs(2), deletion)
        .await
        .expect("lifecycle delete must complete")
        .unwrap()
        .unwrap();
    let replacement_error = tokio::time::timeout(Duration::from_secs(2), replacement)
        .await
        .expect("late ACL replacement must settle")
        .unwrap()
        .unwrap_err();
    let creation_error = tokio::time::timeout(Duration::from_secs(2), creation)
        .await
        .expect("late API key creation must settle")
        .unwrap()
        .unwrap_err();
    assert!(matches!(
        replacement_error,
        ApiKeyAdminError::Persistence(PersistenceError::ParamInvalid(_))
    ));
    assert!(matches!(
        creation_error,
        ApiKeyAdminError::Persistence(PersistenceError::ParamInvalid(_))
    ));
    assert!(
        api_key_service
            .get_api_key_detail(existing.detail.id)
            .await
            .unwrap()
            .acl_rules
            .is_empty()
    );
    assert!(
        api_key_service
            .list_api_keys()
            .await
            .unwrap()
            .iter()
            .all(|item| item.name != "acl-barrier-late-create")
    );
}

#[tokio::test]
async fn downstream_api_key_secret_writes_roll_back_as_one_transaction() {
    let database = TestDatabase::new_sqlite_default("downstream-secret-rollback.sqlite").await;
    (async {
            let (service, _, _) = service("recoverable", &database).await;
            execute_sql(&database,
                "CREATE TRIGGER fail_api_key_secret_create BEFORE INSERT ON api_key_credential WHEN NEW.secret_ciphertext IS NOT NULL BEGIN SELECT RAISE(ABORT, 'blocked secret create'); END;",
            ).await;
            assert!(service
                .create_api_key(payload("create-must-rollback"))
                .await
                .is_err());
            execute_sql(&database, "DROP TRIGGER fail_api_key_secret_create;").await;
            assert_eq!(
                cyder_database::api_key::ApiKeyRepository::list_all_active(&database)
                    .await
                    .expect("API keys should list")
                    .into_iter()
                    .filter(|api_key| api_key.name == "create-must-rollback")
                    .count(),
                0,
            );

            execute_sql(&database,
                "CREATE TRIGGER fail_credit_projection_create BEFORE INSERT ON credit_balance_projection BEGIN SELECT RAISE(ABORT, 'blocked credit projection create'); END;",
            ).await;
            assert!(service
                .create_api_key(payload("account-must-rollback"))
                .await
                .is_err());
            execute_sql(&database, "DROP TRIGGER fail_credit_projection_create;").await;
            assert_eq!(
                cyder_database::api_key::ApiKeyRepository::list_all_active(&database)
                    .await
                    .expect("API keys should list")
                    .into_iter()
                    .filter(|api_key| api_key.name == "account-must-rollback")
                    .count(),
                0,
            );

            let mut planned = payload("plan-must-rollback");
            planned.credit_account.replenishment_plan = RequiredNullable(Some(
                CreditReplenishmentPlanPayload {
                    mode: CreditReplenishmentMode::FixedGrant,
                    interval: CreditReplenishmentInterval::Daily,
                    grant_amount_micros: Some(10),
                    cap_amount_micros: Some(20),
                    target_amount_micros: None,
                },
            ));
            execute_sql(&database,
                "CREATE TRIGGER fail_credit_plan_version_create BEFORE INSERT ON credit_replenishment_plan_version BEGIN SELECT RAISE(ABORT, 'blocked credit plan version create'); END;",
            ).await;
            assert!(service.create_api_key(planned).await.is_err());
            execute_sql(&database, "DROP TRIGGER fail_credit_plan_version_create;").await;
            assert_eq!(
                cyder_database::api_key::ApiKeyRepository::list_all_active(&database)
                    .await
                    .expect("API keys should list")
                    .into_iter()
                    .filter(|api_key| api_key.name == "plan-must-rollback")
                    .count(),
                0,
            );

            let created = service
                .create_api_key(payload("rollback-existing"))
                .await
                .expect("existing fixture should create");
            let id = created.detail.id;
            let old_hash = hash_api_key(&created.reveal.api_key);
            let old_secret = load_secret_tuple(&database, id).await;

            execute_sql(&database,
                "CREATE TRIGGER fail_api_key_rotate BEFORE UPDATE OF api_key_hash ON api_key_credential BEGIN SELECT RAISE(ABORT, 'blocked rotate'); END;",
            ).await;
            assert!(service.rotate_api_key(id).await.is_err());
            execute_sql(&database, "DROP TRIGGER fail_api_key_rotate;").await;
            assert_eq!(cyder_database::api_key::ApiKeyRepository::get_by_id(&database, id).await.expect("existing key should remain").api_key_hash, old_hash);
            assert_eq!(load_secret_tuple(&database, id).await, old_secret);

            execute_sql(&database,
                "CREATE TRIGGER fail_api_key_delete BEFORE UPDATE OF deleted_at ON api_key BEGIN SELECT RAISE(ABORT, 'blocked delete'); END;",
            ).await;
            assert!(service.delete_api_key(id).await.is_err());
            execute_sql(&database, "DROP TRIGGER fail_api_key_delete;").await;
            assert!(cyder_database::api_key::ApiKeyRepository::get_by_id(&database, id).await.is_ok());
            assert_eq!(load_secret_tuple(&database, id).await, old_secret);
        })
        .await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_downstream_api_key_lifecycle_matches_sqlite_contract() {
    let database_url = env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
    });
    TestDatabase::reset_dedicated_postgres_schema(&database_url, POSTGRES_SMOKE_DATABASE);

    let database = TestDatabase::new_postgres(&database_url).await;
    (async {
        let (recoverable, catalog, _) = service("recoverable", &database).await;
        let created = recoverable
            .create_api_key(payload("postgres-recoverable"))
            .await
            .expect("postgres recoverable key should create");
        let id = created.detail.id;
        let raw = created.reveal.api_key;
        assert!(created.detail.can_reveal);
        assert!(load_secret_tuple(&database, id).await.0.is_some());
        assert_eq!(
            recoverable
                .reveal_api_key(id)
                .await
                .expect("postgres key should reveal")
                .api_key,
            raw
        );

        let before_disable = load_secret_tuple(&database, id).await;
        recoverable
            .update_api_key(
                id,
                UpdateApiKeyMetadataPayload {
                    is_enabled: Some(false),
                    ..Default::default()
                },
            )
            .await
            .expect("postgres key should disable");
        assert_eq!(load_secret_tuple(&database, id).await, before_disable);

        let rotated = recoverable
            .rotate_api_key(id)
            .await
            .expect("postgres key should rotate");
        assert!(
            catalog
                .get_api_key(&raw)
                .await
                .expect("old postgres hash lookup should finish")
                .is_none()
        );
        assert!(
            cyder_database::api_key::ApiKeyRepository::get_by_hash(
                &database,
                &hash_api_key(&rotated.api_key)
            )
            .await
            .is_ok()
        );

        recoverable
            .delete_api_key(id)
            .await
            .expect("postgres key should delete");
        assert!(matches!(
            cyder_database::api_key::ApiKeyRepository::secret_tuple_for_test(
                database.runtime().as_ref(),
                id,
            )
            .await,
            Err(PersistenceError::DatabaseFatal(Some(message))) if message == "Record not found"
        ));

        let (one_time, _, _) = service("one_time", &database).await;
        let one_time_created = one_time
            .create_api_key(payload("postgres-one-time"))
            .await
            .expect("postgres one-time key should create");
        assert!(!one_time_created.detail.can_reveal);
        assert_eq!(
            load_secret_tuple(&database, one_time_created.detail.id).await,
            (None, None, None, None)
        );
    })
    .await;
    drop(database);

    TestDatabase::reset_dedicated_postgres_schema(&database_url, POSTGRES_SMOKE_DATABASE);
}
