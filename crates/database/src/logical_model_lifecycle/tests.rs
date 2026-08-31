use super::*;
use crate::{
    TestDatabase,
    runtime::{DatabaseWorkload, db_execute as async_db_execute},
};
use diesel::{QueryableByName, sql_types::BigInt};

const POSTGRES_URL_ENV: &str = "CYDER_R52_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r52_migration_test";
const POSTGRES_USER: &str = "postgres";

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

async fn count(database: &TestDatabase, sql: impl Into<String>) -> i64 {
    let sql = sql.into();
    database
        .runtime()
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query(sql),
                        &mut **conn,
                    )
                    .await
                    .map(|value| value.count)
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .expect("lifecycle count query should succeed")
}

async fn seed_lifecycle_graph(database: &TestDatabase) {
    database
        .execute_unbounded_fixture_batch(
            "INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, deleted_at, created_at, updated_at
             ) VALUES
                (10, 'provider-a', 'Provider A', 'QUEUE', TRUE, NULL, 1, 1),
                (11, 'provider-b', 'Provider B', 'QUEUE', FALSE, NULL, 1, 1),
                (12, 'provider-delete', 'Provider Delete', 'QUEUE', TRUE, NULL, 1, 1);
             INSERT INTO model (
                id, provider_id, model_name, real_model_name, model_kind,
                source_selection_mode, billing_mode, is_enabled,
                is_direct_access_enabled, deleted_at, created_at, updated_at
             ) VALUES
                (20, 10, 'physical-a', NULL, 'CHAT', 'INHERIT_ALL', 'FREE',
                 TRUE, TRUE, NULL, 1, 1),
                (21, 10, 'model-delete', NULL, 'CHAT', 'INHERIT_ALL', 'FREE',
                 TRUE, TRUE, NULL, 1, 1),
                (22, 10, 'physical-embedding', NULL, 'EMBEDDING', 'INHERIT_ALL', 'FREE',
                 TRUE, TRUE, NULL, 1, 1),
                (23, 10, 'invalid/name', NULL, 'CHAT', 'INHERIT_ALL', 'FREE',
                 TRUE, TRUE, NULL, 1, 1),
                (24, 10, 'deleted-target', NULL, 'CHAT', 'INHERIT_ALL', 'FREE',
                 FALSE, FALSE, 5, 1, 5),
                (30, 11, 'physical-b', NULL, 'CHAT', 'INHERIT_ALL', 'FREE',
                 FALSE, FALSE, NULL, 1, 1),
                (120, 12, 'provider-child-a', NULL, 'CHAT', 'INHERIT_ALL', 'FREE',
                 TRUE, TRUE, NULL, 1, 1),
                (121, 12, 'provider-child-b', NULL, 'CHAT', 'INHERIT_ALL', 'FREE',
                 FALSE, TRUE, NULL, 1, 1),
                (122, 12, 'provider-child-deleted', NULL, 'CHAT', 'INHERIT_ALL', 'FREE',
                 TRUE, TRUE, 5, 1, 5);
             INSERT INTO logical_model (
                id, name, description, model_kind, target_model_id,
                is_enabled, revision, deleted_at, created_at, updated_at
             ) VALUES
                (40, 'Shared', 'preserve me', 'CHAT', 20, TRUE, 0, NULL, 1, 1),
                (50, 'DeleteLogical', NULL, 'CHAT', 20, TRUE, 0, NULL, 1, 1),
                (60, 'DeleteModelA', NULL, 'CHAT', 21, TRUE, 0, NULL, 1, 1),
                (61, 'DeleteModelB', NULL, 'CHAT', 21, FALSE, 3, NULL, 1, 1),
                (140, 'DeleteProvider', NULL, 'CHAT', 120, TRUE, 0, NULL, 1, 1);
             INSERT INTO api_key (
                id, api_key_hash, key_prefix, key_last4, name, default_action,
                is_enabled, created_at, updated_at
             ) VALUES
                (501, 'hash-501', 'cyde', '0501', 'Key 501', 'ALLOW', TRUE, 1, 1),
                (502, 'hash-502', 'cyde', '0502', 'Key 502', 'DENY', FALSE, 1, 1);
             INSERT INTO api_key_acl_rule (
                id, api_key_id, effect, scope, logical_model_id, priority,
                is_enabled, created_at, updated_at
             ) VALUES
                (5001, 501, 'ALLOW', 'LOGICAL_MODEL', 50, 0, TRUE, 1, 1),
                (5002, 502, 'DENY', 'LOGICAL_MODEL', 50, 1, FALSE, 1, 1),
                (6001, 501, 'ALLOW', 'LOGICAL_MODEL', 60, 0, FALSE, 1, 1),
                (6002, 501, 'ALLOW', 'LOGICAL_MODEL', 61, 1, TRUE, 1, 1),
                (14001, 502, 'DENY', 'LOGICAL_MODEL', 140, 0, FALSE, 1, 1);
             INSERT INTO rate_card (
                id, name, name_key, description, model_kind, currency_code,
                state, revision, created_at, updated_at
             ) VALUES (700, 'Lifecycle Card', 'lifecycle-card', NULL, 'CHAT', 'USD',
                       'ACTIVE', 0, 1, 1);
             INSERT INTO model_rate_card_binding (
                model_id, rate_card_id, revision, created_at, updated_at
             ) VALUES (21, 700, 0, 1, 1), (120, 700, 0, 1, 1);
             INSERT INTO upstream_source (
                id, provider_id, profile_type, reported_cost_profile, base_url, use_proxy,
                chat_completions_enabled, embeddings_enabled, rerank_enabled,
                is_enabled, is_default, created_at, updated_at
             ) VALUES
                (1000, 10, 'OPENAI_COMPATIBLE', 'NONE', 'https://provider-a.example/v1',
                 FALSE, TRUE, FALSE, FALSE, TRUE, TRUE, 1, 1),
                (1200, 12, 'OPENAI_COMPATIBLE', 'NONE', 'https://provider-delete.example/v1',
                 FALSE, TRUE, FALSE, FALSE, TRUE, TRUE, 1, 1);
             INSERT INTO request_patch_variant (
                id, source_id, model_id, suffix, enabled, expose_in_models,
                deleted_at, created_at, updated_at
             ) VALUES
                (1001, 1000, 21, 'batch', TRUE, TRUE, NULL, 1, 1),
                (1300, 1200, 120, 'fast', TRUE, TRUE, NULL, 1, 1);
             INSERT INTO request_patch_rule (
                id, variant_id, placement, target, operation, value_json,
                description, deleted_at, created_at, updated_at
             ) VALUES (1301, 1300, 'BODY', '/temperature', 'SET', '1',
                       NULL, NULL, 1, 1);
             INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, logical_model_id, logical_model_name_snapshot,
                logical_model_revision, upstream_outcome, actual_response_mode,
                downstream_http_status, status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
             ) VALUES (
                9000, '00000000-0000-4000-8000-000000005200', 502, 'Key 502', 'cyde',
                '0502', 'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                140, 'DeleteProvider', 0, 'NOT_DISPATCHED', 'NON_STREAMING',
                200, 'SUCCESS', 'downstream_send', 'headers_committed', 1, 2, 3, 1
             );",
        )
        .await;
    crate::provider::ProviderApiKeyRepository::insert(
        database.runtime().as_ref(),
        &crate::provider::NewProviderApiKey {
            id: 1201,
            provider_id: 12,
            description: None,
            key_prefix: "sk-test".to_string(),
            key_last4: "1201".to_string(),
            encrypted_secret: crate::StoredSecretEnvelope::new(
                vec![1, 2, 3],
                vec![7; 24],
                1,
                "a".repeat(64),
            ),
            secret_hmac: "b".repeat(64),
            is_enabled: false,
            created_at: 1,
            updated_at: 1,
        },
    )
    .await
    .expect("provider lifecycle key fixture should insert");
}

async fn exercise_lifecycle_contract(database: &TestDatabase) {
    seed_lifecycle_graph(database).await;
    let runtime = database.runtime();

    let created = LogicalModelLifecycleRepository::quick_publish_at(
        runtime.as_ref(),
        20,
        Some("QuickPublic".to_string()),
        10,
    )
    .await
    .expect("quick publish should create");
    let QuickPublishRepositoryOutcome::Created { logical_model } = created else {
        panic!("first quick publish must create")
    };
    assert_eq!(logical_model.name, "QuickPublic");
    assert!(logical_model.is_enabled);
    assert_eq!(logical_model.description, None);
    assert_eq!(logical_model.revision, 0);

    let derived_conflict = LogicalModelLifecycleRepository::quick_publish(
        runtime.as_ref(),
        20,
        Some("DeleteProvider-fast".to_string()),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        derived_conflict,
        LifecycleRepositoryError::PublicName(
            crate::logical_public_name::LogicalPublicNameRepositoryError::NameConflict {
                public_name,
                owners,
            }
        ) if public_name == "DeleteProvider-fast"
            && owners.len() == 1
            && owners[0].logical_model_id == 140
            && owners[0].base_name == "DeleteProvider"
    ));

    let unchanged = LogicalModelLifecycleRepository::quick_publish_at(
        runtime.as_ref(),
        20,
        Some("QuickPublic".to_string()),
        11,
    )
    .await
    .expect("same quick publish should be a no-op");
    assert!(matches!(
        unchanged,
        QuickPublishRepositoryOutcome::Unchanged { logical_model: value }
            if value.id == logical_model.id && value.updated_at == 10 && value.revision == 0
    ));

    let concurrent_left = LogicalModelLifecycleRepository::quick_publish(
        runtime.as_ref(),
        20,
        Some("ConcurrentPublic".to_string()),
    );
    let concurrent_right = LogicalModelLifecycleRepository::quick_publish(
        runtime.as_ref(),
        20,
        Some("ConcurrentPublic".to_string()),
    );
    let (left, right) = tokio::join!(concurrent_left, concurrent_right);
    let outcomes = [left.unwrap(), right.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|value| matches!(value, QuickPublishRepositoryOutcome::Created { .. }))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|value| matches!(value, QuickPublishRepositoryOutcome::Unchanged { .. }))
            .count(),
        1
    );

    assert!(matches!(
        LogicalModelLifecycleRepository::quick_publish(runtime.as_ref(), 23, None).await,
        Err(LifecycleRepositoryError::LogicalValidation(
            LogicalModelValidationError::InvalidNameCharacter
        ))
    ));
    let switch_required = LogicalModelLifecycleRepository::quick_publish(
        runtime.as_ref(),
        30,
        Some("Shared".to_string()),
    )
    .await
    .expect("different target should require confirmation");
    assert!(matches!(
        switch_required,
        QuickPublishRepositoryOutcome::SwitchRequiresConfirmation { logical_model, preview }
            if logical_model.id == 40
                && preview.projection.operation() == LifecycleOperation::TargetSwitch
                && preview.projection.target_transition().unwrap().requested_target_model_id == 30
    ));
    assert!(matches!(
        LogicalModelLifecycleRepository::quick_publish(
            runtime.as_ref(),
            22,
            Some("Shared".to_string()),
        )
        .await,
        Err(LifecycleRepositoryError::LogicalValidation(
            LogicalModelValidationError::TargetModelKindMismatch
        ))
    ));
    assert!(matches!(
        LogicalModelLifecycleRepository::quick_publish(runtime.as_ref(), 24, None).await,
        Err(LifecycleRepositoryError::NotFound {
            kind: LifecycleRootKind::Model,
            id: 24,
        })
    ));

    let same_preview =
        LogicalModelLifecycleRepository::preview_target_switch(runtime.as_ref(), 40, 20, 0)
            .await
            .expect("same-target preview should succeed");
    let same = LogicalModelLifecycleRepository::apply_target_switch_at(
        runtime.as_ref(),
        40,
        20,
        0,
        LIFECYCLE_CONTRACT_VERSION,
        same_preview.state_fingerprint,
        20,
    )
    .await
    .expect("same-target apply should be a no-op");
    assert!(!same.changed);
    assert_eq!(same.logical_model.unwrap().updated_at, 1);

    let switch_preview =
        LogicalModelLifecycleRepository::preview_target_switch(runtime.as_ref(), 40, 30, 0)
            .await
            .expect("disabled Provider/Model remains a valid persistent target");
    assert_eq!(switch_preview.projection.providers().len(), 2);
    assert!(
        switch_preview
            .projection
            .physical_models()
            .iter()
            .any(|value| value.id == 30 && !value.is_enabled)
    );
    let switched = LogicalModelLifecycleRepository::apply_target_switch_at(
        runtime.as_ref(),
        40,
        30,
        0,
        LIFECYCLE_CONTRACT_VERSION,
        switch_preview.state_fingerprint,
        21,
    )
    .await
    .expect("real target switch should apply");
    assert!(switched.changed);
    let switched_logical = switched.logical_model.unwrap();
    assert_eq!(switched_logical.target_model_id, 30);
    assert_eq!(switched_logical.revision, 1);
    assert_eq!(switched_logical.description.as_deref(), Some("preserve me"));

    let stale_preview =
        LogicalModelLifecycleRepository::preview_target_switch(runtime.as_ref(), 40, 20, 1)
            .await
            .unwrap();
    database
        .execute_unbounded_fixture_batch(
            "UPDATE logical_model SET name='SharedChanged', revision=2, updated_at=22 WHERE id=40;",
        )
        .await;
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_target_switch_at(
            runtime.as_ref(),
            40,
            20,
            1,
            LIFECYCLE_CONTRACT_VERSION,
            stale_preview.state_fingerprint,
            23,
        )
        .await,
        Err(LifecycleRepositoryError::LifecycleStateConflict { .. })
    ));
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM logical_model WHERE id=40 AND target_model_id=30 AND revision=2",
        )
        .await,
        1
    );
    assert!(matches!(
        LogicalModelLifecycleRepository::preview_target_switch(runtime.as_ref(), 40, 22, 2).await,
        Err(LifecycleRepositoryError::LogicalValidation(
            LogicalModelValidationError::TargetModelKindMismatch
        ))
    ));
    assert!(matches!(
        LogicalModelLifecycleRepository::preview_target_switch(runtime.as_ref(), 40, 24, 2).await,
        Err(LifecycleRepositoryError::NotFound {
            kind: LifecycleRootKind::Model,
            id: 24,
        })
    ));
    database
        .execute_unbounded_fixture_batch(
            "UPDATE logical_model SET revision=9223372036854775807, updated_at=23 WHERE id=40;",
        )
        .await;
    assert!(matches!(
        LogicalModelLifecycleRepository::preview_target_switch(runtime.as_ref(), 40, 20, i64::MAX,)
            .await,
        Err(LifecycleRepositoryError::LogicalValidation(
            LogicalModelValidationError::RevisionOverflow
        ))
    ));

    let logical_delete =
        LogicalModelLifecycleRepository::preview_delete_logical_model(runtime.as_ref(), 50)
            .await
            .unwrap();
    assert_eq!(logical_delete.projection.acl_rule_count(), 2);
    assert_eq!(logical_delete.projection.enabled_acl_rule_count(), 1);
    assert_eq!(logical_delete.projection.affected_api_key_count(), 2);
    assert!(logical_delete.projection.requires_expanded_confirmation());
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_delete_logical_model_at(
            runtime.as_ref(),
            50,
            1,
            logical_delete.state_fingerprint,
            99,
        )
        .await,
        Err(LifecycleRepositoryError::Fingerprint(
            LifecycleFingerprintError::UnsupportedContractVersion { actual: 1 }
        ))
    ));
    database
        .execute_unbounded_fixture_batch("UPDATE api_key_acl_rule SET updated_at=2 WHERE id=5002;")
        .await;
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_delete_logical_model_at(
            runtime.as_ref(),
            50,
            LIFECYCLE_CONTRACT_VERSION,
            logical_delete.state_fingerprint,
            100,
        )
        .await,
        Err(LifecycleRepositoryError::LifecycleStateConflict { .. })
    ));
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM logical_model WHERE id=50 AND deleted_at IS NULL",
        )
        .await,
        1
    );
    let logical_delete =
        LogicalModelLifecycleRepository::preview_delete_logical_model(runtime.as_ref(), 50)
            .await
            .unwrap();
    LogicalModelLifecycleRepository::apply_delete_logical_model_at(
        runtime.as_ref(),
        50,
        LIFECYCLE_CONTRACT_VERSION,
        logical_delete.state_fingerprint,
        100,
    )
    .await
    .unwrap();
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM logical_model WHERE id=50 AND deleted_at=100 AND is_enabled=FALSE AND revision=1",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM api_key_acl_rule WHERE id IN (5001,5002) AND deleted_at=100 AND is_enabled=FALSE",
        )
        .await,
        2
    );

    let ordinary_model_delete =
        crate::model::ModelRepository::delete_with_dependents(runtime.as_ref(), 21)
            .await
            .expect_err("ordinary Model delete guard must remain");
    assert!(matches!(
        ordinary_model_delete,
        crate::model::ModelDeleteError::LogicalModelReferences { .. }
    ));
    let model_delete = LogicalModelLifecycleRepository::preview_delete_model(runtime.as_ref(), 21)
        .await
        .unwrap();
    assert_eq!(model_delete.projection.logical_models().len(), 2);
    let public_names = model_delete
        .projection
        .public_name_impact()
        .before_families()
        .iter()
        .filter(|family| {
            model_delete
                .projection
                .public_name_impact()
                .root()
                .affected_logical_model_ids
                .contains(&family.logical_model_id)
        })
        .flat_map(|family| family.entries.iter())
        .filter(|entry| entry.suffix.is_none())
        .map(|entry| entry.public_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(public_names, ["DeleteModelA", "DeleteModelB"]);
    let derived_public_names = model_delete
        .projection
        .public_name_impact()
        .before_families()
        .iter()
        .filter(|family| [60, 61].contains(&family.logical_model_id))
        .flat_map(|family| family.entries.iter())
        .filter(|entry| entry.suffix.as_deref() == Some("batch"))
        .map(|entry| entry.public_name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        derived_public_names,
        ["DeleteModelA-batch", "DeleteModelB-batch"]
    );
    assert_eq!(model_delete.projection.acl_rule_count(), 2);
    database
        .execute_unbounded_fixture_batch(
            "UPDATE model_rate_card_binding SET revision=1, updated_at=2 WHERE model_id=21;",
        )
        .await;
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_delete_model_at(
            runtime.as_ref(),
            21,
            LIFECYCLE_CONTRACT_VERSION,
            model_delete.state_fingerprint,
            200,
        )
        .await,
        Err(LifecycleRepositoryError::LifecycleStateConflict { .. })
    ));
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM model WHERE id=21 AND deleted_at IS NULL",
        )
        .await,
        1
    );
    let model_delete = LogicalModelLifecycleRepository::preview_delete_model(runtime.as_ref(), 21)
        .await
        .unwrap();
    LogicalModelLifecycleRepository::apply_delete_model_at(
        runtime.as_ref(),
        21,
        LIFECYCLE_CONTRACT_VERSION,
        model_delete.state_fingerprint,
        200,
    )
    .await
    .unwrap();
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM model WHERE id=21 AND deleted_at=200 AND is_enabled=FALSE AND is_direct_access_enabled=FALSE",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM logical_model WHERE id IN (60,61) AND deleted_at=200 AND is_enabled=FALSE",
        )
        .await,
        2
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM api_key_acl_rule WHERE id IN (6001,6002) AND deleted_at=200 AND is_enabled=FALSE",
        )
        .await,
        2
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM model_rate_card_binding WHERE model_id=21",
        )
        .await,
        0
    );

    let ordinary_provider_delete =
        crate::provider::ProviderRepository::delete_with_dependents(runtime.as_ref(), 12)
            .await
            .expect_err("ordinary Provider delete guard must remain");
    assert!(matches!(
        ordinary_provider_delete,
        crate::provider::ProviderDeleteError::LogicalModelReferences { .. }
    ));
    let provider_delete =
        LogicalModelLifecycleRepository::preview_delete_provider(runtime.as_ref(), 12)
            .await
            .unwrap();
    assert_eq!(provider_delete.projection.physical_models().len(), 2);
    assert_eq!(provider_delete.projection.logical_models().len(), 1);
    assert_eq!(provider_delete.projection.acl_rule_count(), 1);
    let provider_public_name_impact = provider_delete.projection.public_name_impact();
    assert!(
        provider_public_name_impact
            .before_families()
            .iter()
            .find(|family| family.logical_model_id == 140)
            .is_some_and(|family| family.entries.iter().any(|entry| {
                entry.public_name == "DeleteProvider-fast"
                    && entry.suffix.as_deref() == Some("fast")
            }))
    );
    assert!(
        provider_public_name_impact
            .root()
            .affected_source_ids
            .contains(&1200)
    );
    assert!(
        provider_public_name_impact
            .root()
            .affected_variant_ids
            .contains(&1300)
    );
    assert!(
        provider_delete
            .projection
            .dependents()
            .iter()
            .any(|value| value.kind == LifecycleDependentKind::RequestPatchRule)
    );
    database
        .execute_unbounded_fixture_batch("UPDATE model SET updated_at=2 WHERE id=121;")
        .await;
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_delete_provider_at(
            runtime.as_ref(),
            12,
            LIFECYCLE_CONTRACT_VERSION,
            provider_delete.state_fingerprint,
            300,
        )
        .await,
        Err(LifecycleRepositoryError::LifecycleStateConflict { .. })
    ));
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM provider WHERE id=12 AND deleted_at IS NULL",
        )
        .await,
        1
    );
    let provider_delete =
        LogicalModelLifecycleRepository::preview_delete_provider(runtime.as_ref(), 12)
            .await
            .unwrap();
    database
        .execute_unbounded_fixture_batch("UPDATE upstream_source SET updated_at=2 WHERE id=1200;")
        .await;
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_delete_provider_at(
            runtime.as_ref(),
            12,
            LIFECYCLE_CONTRACT_VERSION,
            provider_delete.state_fingerprint,
            300,
        )
        .await,
        Err(LifecycleRepositoryError::LifecycleStateConflict { .. })
    ));
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM provider WHERE id=12 AND deleted_at IS NULL",
        )
        .await,
        1
    );
    let provider_delete =
        LogicalModelLifecycleRepository::preview_delete_provider(runtime.as_ref(), 12)
            .await
            .unwrap();
    LogicalModelLifecycleRepository::apply_delete_provider_at(
        runtime.as_ref(),
        12,
        LIFECYCLE_CONTRACT_VERSION,
        provider_delete.state_fingerprint,
        300,
    )
    .await
    .unwrap();
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM provider WHERE id=12 AND deleted_at=300 AND is_enabled=FALSE",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM model WHERE id IN (120,121) AND deleted_at=300 AND is_enabled=FALSE AND is_direct_access_enabled=FALSE",
        )
        .await,
        2
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM model WHERE id=122 AND deleted_at=5 AND is_enabled=TRUE AND is_direct_access_enabled=TRUE",
        )
        .await,
        1,
        "already-deleted child facts must remain unchanged"
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM logical_model WHERE id=140 AND deleted_at=300 AND revision=1",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM api_key_acl_rule WHERE id=14001 AND deleted_at=300 AND is_enabled=FALSE",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM upstream_source WHERE id=1200 AND deleted_at=300 AND is_enabled=FALSE AND is_default=FALSE",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM provider_api_key WHERE id=1201 AND deleted_at=300 AND is_enabled=FALSE AND secret_ciphertext IS NULL",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM request_patch_variant WHERE id=1300 AND deleted_at=300 AND enabled=FALSE AND expose_in_models=FALSE",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM request_patch_rule WHERE id=1301 AND deleted_at=300",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM request_record WHERE record_id=9000 AND logical_model_id=140 AND logical_model_name_snapshot='DeleteProvider' AND logical_model_revision=0",
        )
        .await,
        1,
        "immutable request evidence must survive lifecycle deletion"
    );
}

#[tokio::test]
async fn sqlite_r52_lifecycle_repository_contract() {
    let database = TestDatabase::new_sqlite_default("r52-lifecycle-repository.sqlite").await;
    exercise_lifecycle_contract(&database).await;
}

#[tokio::test]
async fn sqlite_lifecycle_apply_failure_rolls_back_every_write() {
    let database = TestDatabase::new_sqlite_default("r52-lifecycle-rollback.sqlite").await;
    seed_lifecycle_graph(&database).await;
    let preview =
        LogicalModelLifecycleRepository::preview_delete_model(database.runtime().as_ref(), 21)
            .await
            .unwrap();
    database
        .execute_sqlite_batch(
            "CREATE TRIGGER fail_r52_acl_update
             BEFORE UPDATE ON api_key_acl_rule
             WHEN OLD.id = 6001
             BEGIN
                 SELECT RAISE(ABORT, 'injected lifecycle ACL failure');
             END;",
        )
        .await
        .unwrap();
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_delete_model_at(
            database.runtime().as_ref(),
            21,
            LIFECYCLE_CONTRACT_VERSION,
            preview.state_fingerprint,
            400,
        )
        .await,
        Err(LifecycleRepositoryError::Database { .. })
    ));
    assert_eq!(
        count(
            &database,
            "SELECT COUNT(*) AS count FROM model WHERE id=21 AND deleted_at IS NULL AND is_enabled=TRUE AND is_direct_access_enabled=TRUE",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &database,
            "SELECT COUNT(*) AS count FROM logical_model WHERE id IN (60,61) AND deleted_at IS NULL",
        )
        .await,
        2
    );
    assert_eq!(
        count(
            &database,
            "SELECT COUNT(*) AS count FROM api_key_acl_rule WHERE id IN (6001,6002) AND deleted_at IS NULL",
        )
        .await,
        2
    );
}

async fn exercise_postgres_transaction_rollback(database: &TestDatabase) {
    database
        .execute_unbounded_fixture_batch(
            "INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, created_at, updated_at
             ) VALUES (99, 'rollback-provider', 'Rollback Provider', 'QUEUE', TRUE, 1, 1);
             INSERT INTO model (
                id, provider_id, model_name, model_kind, source_selection_mode,
                billing_mode, is_enabled, is_direct_access_enabled, created_at, updated_at
             ) VALUES (99, 99, 'rollback-model', 'CHAT', 'INHERIT_ALL',
                       'FREE', TRUE, TRUE, 1, 1);
             INSERT INTO logical_model (
                id, name, model_kind, target_model_id, is_enabled,
                revision, created_at, updated_at
             ) VALUES (99, 'RollbackLogical', 'CHAT', 99, TRUE, 0, 1, 1);
             INSERT INTO api_key_acl_rule (
                id, api_key_id, effect, scope, logical_model_id, priority,
                is_enabled, created_at, updated_at
             ) VALUES (9901, 501, 'ALLOW', 'LOGICAL_MODEL', 99, 0, TRUE, 1, 1);
             CREATE FUNCTION fail_r52_acl_update() RETURNS trigger
             LANGUAGE plpgsql AS $$
             BEGIN
                 IF OLD.id = 9901 THEN
                     RAISE EXCEPTION 'injected lifecycle ACL failure';
                 END IF;
                 RETURN NEW;
             END;
             $$;
             CREATE TRIGGER fail_r52_acl_update
             BEFORE UPDATE ON api_key_acl_rule
             FOR EACH ROW EXECUTE FUNCTION fail_r52_acl_update();",
        )
        .await;
    let preview =
        LogicalModelLifecycleRepository::preview_delete_model(database.runtime().as_ref(), 99)
            .await
            .unwrap();
    assert!(matches!(
        LogicalModelLifecycleRepository::apply_delete_model_at(
            database.runtime().as_ref(),
            99,
            LIFECYCLE_CONTRACT_VERSION,
            preview.state_fingerprint,
            500,
        )
        .await,
        Err(LifecycleRepositoryError::Database { .. })
    ));
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM model WHERE id=99 AND deleted_at IS NULL AND is_enabled=TRUE AND is_direct_access_enabled=TRUE",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM logical_model WHERE id=99 AND deleted_at IS NULL AND revision=0",
        )
        .await,
        1
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM api_key_acl_rule WHERE id=9901 AND deleted_at IS NULL AND is_enabled=TRUE",
        )
        .await,
        1
    );
}

#[tokio::test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_R52_POSTGRES_URL database"]
async fn postgres_r52_lifecycle_repository_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    exercise_lifecycle_contract(&database).await;
    exercise_postgres_transaction_rollback(&database).await;
}
