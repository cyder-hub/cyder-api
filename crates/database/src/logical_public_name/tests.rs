use std::sync::Arc;

use cyder_domain::logical_model::{
    LogicalPublicNameDiagnosticKind, LogicalPublicNameImpactOperation, LogicalPublicNameImpactRoot,
    LogicalPublicNameImpactRootKind,
};

use super::*;
use crate::{TestDatabase, runtime::DatabaseWorkload};

const POSTGRES_URL_ENV: &str = "CYDER_R53_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r53";
const POSTGRES_USER: &str = "cyder";

async fn seed_valid_graph(database: &TestDatabase) {
    let blob32 = match database.runtime().backend() {
        crate::runtime::DatabaseBackendKind::Postgres => "decode(repeat('00', 32), 'hex')",
        crate::runtime::DatabaseBackendKind::Sqlite => {
            "X'0000000000000000000000000000000000000000000000000000000000000000'"
        }
    };
    database
        .execute_unbounded_fixture_batch(format!(
            "BEGIN;
             INSERT INTO provider (
                id, current_version_id, provider_key, current_name, revision,
                deleted_at, created_at, updated_at
             ) VALUES (1, 10001, 'provider-1', 'Provider 1', 0, NULL, 1, 1);
             INSERT INTO upstream_source (
                id, provider_id, current_version_id, wire_family, profile_type,
                revision, deleted_at, created_at, updated_at
             ) VALUES (100, 1, 10100, 'OPENAI', 'OPENAI_COMPATIBLE', 0, NULL, 1, 1);
             INSERT INTO provider_version (
                id, provider_id, version_no, name, is_enabled,
                credential_selection_mode, default_source_id, created_at
             ) VALUES (10001, 1, 1, 'Provider 1', TRUE, 'QUEUE', NULL, 1);
             INSERT INTO upstream_source_version (
                id, source_id, version_no, is_enabled, reported_cost_profile, base_url,
                use_proxy, chat_completions_enabled, chat_completions_path_override,
                embeddings_enabled, embeddings_path_override, rerank_enabled,
                rerank_path_override, created_at
             ) VALUES (
                10100, 100, 1, FALSE, 'NONE', 'https://example.test/v1', FALSE,
                TRUE, NULL, FALSE, NULL, FALSE, NULL, 1
             );
             INSERT INTO model (
                id, provider_id, current_version_id, current_public_name, model_kind,
                billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
             ) VALUES (10, 1, 10010, 'physical-chat', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1);
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name, upstream_model_name,
                source_selection_mode, is_enabled, direct_access_enabled, created_at
             ) VALUES (
                10010, 10, 1, 1, 'physical-chat', 'physical-chat',
                'INHERIT_ALL', TRUE, TRUE, 1
             );
             INSERT INTO request_patch_variant (
                id, source_id, model_id, current_version_id, current_suffix,
                revision, deleted_at, created_at, updated_at
             ) VALUES (1000, 100, NULL, 11000, 'fast', 0, NULL, 1, 1);
             INSERT INTO request_patch_variant_version (
                id, variant_id, version_no, suffix, is_enabled, expose_in_models,
                rules_schema_version, rules_payload, payload_hash, created_at
             ) VALUES (11000, 1000, 1, 'fast', TRUE, FALSE, 1, '[]', {blob32}, 1);
             COMMIT;"
        ))
        .await;
}

const fn logical_version_id(id: i64) -> i64 {
    20_000 + id
}

async fn insert_logical_fixture(database: &TestDatabase, id: i64, name: &str) {
    let version_id = logical_version_id(id);
    database
        .execute_unbounded_fixture_batch(format!(
            "BEGIN;
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES ({id}, {version_id}, '{name}', 'CHAT', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id,
                is_enabled, created_at
             ) VALUES ({version_id}, {id}, 1, '{name}', 10, TRUE, 1);
             COMMIT;"
        ))
        .await;
}

fn logical_root(logical_model_id: i64) -> LogicalPublicNameImpactRoot {
    LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::LogicalModel,
        id: logical_model_id,
        affected_logical_model_ids: vec![logical_model_id],
        affected_source_ids: vec![100],
        affected_variant_ids: vec![1000],
    }
}

fn variant_root() -> LogicalPublicNameImpactRoot {
    LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::PatchVariant,
        id: 1000,
        affected_logical_model_ids: vec![1, 2],
        affected_source_ids: vec![100],
        affected_variant_ids: vec![1000],
    }
}

async fn insert_logical_validated(
    database: Arc<DatabaseRuntime>,
    logical_model_id: i64,
    name: &'static str,
) -> Result<(), LogicalPublicNameRepositoryError> {
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                logical_public_name_transaction!(connection as conn, load_snapshot, {
                    let before = load_snapshot!();
                    let version_id = logical_version_id(logical_model_id);
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(format!(
                            "INSERT INTO logical_model (
                                id, current_version_id, current_public_name, model_kind,
                                description, revision, deleted_at, created_at, updated_at
                             ) VALUES (
                                {logical_model_id}, {version_id}, '{name}', 'CHAT', NULL,
                                0, NULL, 2, 2
                             )"
                        )),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("insert validated Logical Model", source))?;
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(format!(
                            "INSERT INTO logical_model_version (
                                id, logical_model_id, version_no, public_name,
                                target_model_id, is_enabled, created_at
                             ) VALUES (
                                {version_id}, {logical_model_id}, 1, '{name}', 10, TRUE, 2
                             )"
                        )),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("insert validated Logical Model version", source))?;
                    let after = load_snapshot!();
                    validate_final_state(&logical_root(logical_model_id), &before, &after)?;
                    Ok::<(), LogicalPublicNameRepositoryError>(())
                })
            })
        })
        .await
}

#[tokio::test]
async fn r53_public_name_sqlite_loader_reports_valid_conflict_and_rejects_invalid_suffix() {
    let valid = TestDatabase::new_sqlite_default("r53-public-name-valid.sqlite").await;
    seed_valid_graph(&valid).await;
    insert_logical_fixture(&valid, 1, "chat").await;
    let report = LogicalPublicNameRepository::report(valid.runtime().as_ref())
        .await
        .unwrap();
    assert!(report.is_trusted());
    assert_eq!(
        report
            .entries
            .iter()
            .map(|entry| entry.public_name.as_str())
            .collect::<Vec<_>>(),
        vec!["chat", "chat-fast"]
    );
    assert!(
        LogicalPublicNameRepository::snapshot(valid.runtime().as_ref())
            .await
            .unwrap()
            .preconditions
            .iter()
            .any(|state| matches!(
                state,
                LogicalPublicNameImpactPrecondition::PatchVariant { id: 1000, .. }
            ))
    );

    insert_logical_fixture(&valid, 2, "chat-fast").await;
    let conflict = LogicalPublicNameRepository::report(valid.runtime().as_ref())
        .await
        .unwrap();
    assert!(!conflict.is_trusted());
    assert!(conflict.diagnostics.iter().any(|diagnostic| {
        diagnostic.key.kind == LogicalPublicNameDiagnosticKind::PublicNameConflict
            && diagnostic.key.public_name.as_deref() == Some("chat-fast")
            && diagnostic.key.logical_model_ids == vec![1, 2]
            && diagnostic.key.source_ids == vec![100]
            && diagnostic.key.variant_ids == vec![1000]
    }));

    let input = cyder_domain::request_patch::RequestPatchVariantInput {
        source_id: 100,
        model_id: None,
        suffix: Some("x".repeat(65)),
        enabled: true,
        expose_in_models: false,
        rules: Vec::new(),
    };
    assert!(matches!(
        crate::request_patch::RequestPatchVariantRepository::preview(
            valid.runtime().as_ref(),
            &input,
            Some(1000),
        )
        .await,
        Err(crate::error::PersistenceError::ParamInvalid(_))
    ));
    assert!(
        LogicalPublicNameRepository::report(valid.runtime().as_ref())
            .await
            .unwrap()
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.key.kind != LogicalPublicNameDiagnosticKind::InvalidSuffix)
    );
}

#[tokio::test]
async fn r53_public_name_sqlite_loader_diagnoses_missing_target_source_and_binding() {
    let database = TestDatabase::new_sqlite_default("r53-public-name-missing.sqlite").await;
    seed_valid_graph(&database).await;
    database
        .execute_unbounded_fixture_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES (1, 20001, 'missing-target', 'CHAT', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id,
                is_enabled, created_at
             ) VALUES (20001, 1, 1, 'missing-target', 999, TRUE, 1);
             INSERT INTO model (
                id, provider_id, current_version_id, current_public_name, model_kind,
                billing_mode, current_rate_card_id, revision, deleted_at, created_at, updated_at
             ) VALUES
                (11, 1, 10011, 'explicit-missing', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1),
                (12, 1, 10012, 'inherit-with-binding', 'CHAT', 'FREE', NULL, 0, NULL, 1, 1);
             INSERT INTO model_version (
                id, model_id, provider_id, version_no, public_name, upstream_model_name,
                source_selection_mode, is_enabled, direct_access_enabled, created_at
             ) VALUES
                (10011, 11, 1, 1, 'explicit-missing', 'explicit-missing', 'EXPLICIT', TRUE, TRUE, 1),
                (10012, 12, 1, 1, 'inherit-with-binding', 'inherit-with-binding', 'INHERIT_ALL', TRUE, TRUE, 1);
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES
                (2, 20002, 'missing-source', 'CHAT', NULL, 0, NULL, 1, 1),
                (3, 20003, 'invalid-binding', 'CHAT', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id,
                is_enabled, created_at
             ) VALUES
                (20002, 2, 1, 'missing-source', 11, TRUE, 1),
                (20003, 3, 1, 'invalid-binding', 12, TRUE, 1);
             INSERT INTO model_version_source_binding (
                model_version_id, provider_id, source_id, is_default
             ) VALUES (10011, 1, 999, TRUE), (10012, 1, 100, TRUE);
             PRAGMA foreign_keys = ON;",
        )
        .await;

    let report = LogicalPublicNameRepository::report(database.runtime().as_ref())
        .await
        .unwrap();
    let kinds = report
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.key.kind)
        .collect::<std::collections::BTreeSet<_>>();
    assert!(kinds.contains(&LogicalPublicNameDiagnosticKind::MissingTargetModel));
    assert!(kinds.contains(&LogicalPublicNameDiagnosticKind::MissingDeclaredSource));
    assert!(kinds.contains(&LogicalPublicNameDiagnosticKind::InvalidSourceBinding));
    assert!(report.diagnostics.iter().all(|diagnostic| {
        serde_json::to_string(diagnostic)
            .is_ok_and(|json| !json.contains("value_json") && !json.contains("credential"))
    }));
}

#[tokio::test]
async fn r53_public_name_sqlite_loader_treats_soft_deleted_target_as_missing() {
    let database = TestDatabase::new_sqlite_default("r53-public-name-deleted-target.sqlite").await;
    seed_valid_graph(&database).await;
    database
        .execute_unbounded_fixture_batch(
            "BEGIN;
             UPDATE model SET deleted_at = 2, updated_at = 2 WHERE id = 10;
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, model_kind, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES (1, 20001, 'deleted-target', 'CHAT', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id,
                is_enabled, created_at
             ) VALUES (20001, 1, 1, 'deleted-target', 10, TRUE, 1);
             COMMIT;",
        )
        .await;

    let snapshot = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    assert!(
        snapshot
            .state
            .target_models
            .iter()
            .all(|target| target.model_id != 10)
    );
    assert!(snapshot.preconditions.iter().any(|precondition| matches!(
        precondition,
        LogicalPublicNameImpactPrecondition::TargetModel {
            id: 10,
            deleted: true,
            ..
        }
    )));
    assert!(!snapshot.registry.is_trusted());
    assert!(snapshot.registry.diagnostics.iter().any(|diagnostic| {
        diagnostic.key.kind == LogicalPublicNameDiagnosticKind::MissingTargetModel
            && diagnostic.key.logical_model_ids == vec![1]
    }));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn r53_public_name_sqlite_snapshot_transaction_keeps_one_committed_view() {
    let database = TestDatabase::new_sqlite_default("r53-public-name-read-snapshot.sqlite").await;
    seed_valid_graph(&database).await;
    let runtime = database.runtime();
    let (first_read_tx, first_read_rx) = tokio::sync::oneshot::channel();
    let (writer_committed_tx, writer_committed_rx) = tokio::sync::oneshot::channel();

    let reader = tokio::spawn(async move {
        runtime
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_snapshot_transaction!(connection as conn, {
                        let before = diesel_async::RunQueryDsl::first::<bool>(
                            upstream_source::table
                                .inner_join(
                                    upstream_source_version::table
                                        .on(upstream_source_version::dsl::id
                                            .eq(upstream_source::dsl::current_version_id)),
                                )
                                .filter(upstream_source::dsl::id.eq(100_i64))
                                .select(upstream_source_version::dsl::is_enabled),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("load Source before concurrent commit", source)
                        })?;
                        first_read_tx
                            .send(())
                            .expect("reader should signal its established snapshot");
                        writer_committed_rx
                            .await
                            .expect("writer should commit before the second read");
                        let after = diesel_async::RunQueryDsl::first::<bool>(
                            upstream_source::table
                                .inner_join(
                                    upstream_source_version::table
                                        .on(upstream_source_version::dsl::id
                                            .eq(upstream_source::dsl::current_version_id)),
                                )
                                .filter(upstream_source::dsl::id.eq(100_i64))
                                .select(upstream_source_version::dsl::is_enabled),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("load Source after concurrent commit", source)
                        })?;
                        Ok::<(bool, bool), LogicalPublicNameRepositoryError>((before, after))
                    })
                })
            })
            .await
    });

    first_read_rx
        .await
        .expect("reader should establish its database snapshot");
    crate::provider::UpstreamSourceRepository::update(
        database.runtime().as_ref(),
        100,
        1,
        &crate::provider::UpdateUpstreamSourceData {
            is_enabled: Some(true),
            updated_at: 2,
            ..crate::provider::UpdateUpstreamSourceData::test_defaults()
        },
    )
    .await
    .expect("Source update should commit while the reader keeps its snapshot");
    writer_committed_tx
        .send(())
        .expect("reader should remain active until its second read");

    let (before, after) = reader.await.unwrap().unwrap();
    assert!(!before);
    assert_eq!(after, before);
    assert!(
        crate::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
            database.runtime().as_ref(),
            100,
            1,
        )
        .await
        .unwrap()
        .is_enabled
    );
}

#[tokio::test]
async fn r53_source_creation_rejects_family_change_while_registry_is_invalid() {
    let database = TestDatabase::new_sqlite_default("r53-source-create-governance.sqlite").await;
    seed_valid_graph(&database).await;
    insert_logical_fixture(&database, 1, "chat").await;
    insert_logical_fixture(&database, 2, "chat-fast").await;
    assert!(
        !LogicalPublicNameRepository::report(database.runtime().as_ref())
            .await
            .unwrap()
            .is_trusted()
    );

    let mut source = crate::provider::NewUpstreamSource::test_defaults(
        cyder_domain::enums::UpstreamProfileType::Responses,
    );
    source.id = 101;
    source.provider_id = 1;
    source.base_url = "https://responses.example.test/v1".to_string();
    source.created_at = 2;
    source.updated_at = 2;
    let error =
        crate::provider::UpstreamSourceRepository::create(database.runtime().as_ref(), &source)
            .await
            .expect_err("Source creation must not change a family without repairing the Registry");
    assert!(matches!(
        error,
        crate::provider::SourceCreationError::PublicName(
            LogicalPublicNameRepositoryError::RegistryTransition { .. }
        )
    ));
    assert!(matches!(
        crate::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
            database.runtime().as_ref(),
            101,
            1,
        )
        .await,
        Err(crate::error::PersistenceError::NotFound(_))
    ));
}

#[tokio::test]
async fn r53_public_name_sqlite_conflict_and_stale_fingerprint_roll_back_without_side_effects() {
    let database = TestDatabase::new_sqlite_default("r53-public-name-rollback.sqlite").await;
    seed_valid_graph(&database).await;
    insert_logical_fixture(&database, 1, "chat").await;

    let conflict = insert_logical_validated(database.runtime(), 2, "chat-fast")
        .await
        .unwrap_err();
    assert!(matches!(
        conflict,
        LogicalPublicNameRepositoryError::RegistryTransition { .. }
    ));
    let report = LogicalPublicNameRepository::report(database.runtime().as_ref())
        .await
        .unwrap();
    assert!(report.is_trusted());
    assert_eq!(report.families.len(), 1);

    let preview_before = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    let mut preview_after = preview_before.clone();
    preview_after
        .state
        .patch_variants
        .iter_mut()
        .find(|variant| variant.variant_id == 1000)
        .unwrap()
        .suffix = Some("safe".to_string());
    preview_after.registry = LogicalPublicNameRegistry::build(&preview_after.state);
    let expected = preview_before
        .build_impact(
            LogicalPublicNameImpactOperation::PatchVariantUpdate,
            variant_root(),
            &preview_after,
        )
        .unwrap()
        .fingerprint()
        .unwrap();

    database
        .execute_unbounded_fixture_batch(
            "UPDATE request_patch_variant SET updated_at = 2 WHERE id = 1000;",
        )
        .await;
    let stale = database
        .runtime()
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                logical_public_name_transaction!(connection as conn, load_snapshot, {
                    let before = load_snapshot!();
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(
                            "UPDATE request_patch_variant
                             SET current_suffix = 'safe', updated_at = 3 WHERE id = 1000",
                        ),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("apply stale Patch Variant", source))?;
                    let after = load_snapshot!();
                    let impact = before.build_impact(
                        LogicalPublicNameImpactOperation::PatchVariantUpdate,
                        variant_root(),
                        &after,
                    )?;
                    verify_impact_fingerprint(expected, &impact)?;
                    validate_final_state(&variant_root(), &before, &after)?;
                    Ok::<(), LogicalPublicNameRepositoryError>(())
                })
            })
        })
        .await
        .unwrap_err();
    assert!(matches!(
        stale,
        LogicalPublicNameRepositoryError::StateConflict { .. }
    ));
    let current = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    let variant = current
        .state
        .patch_variants
        .iter()
        .find(|variant| variant.variant_id == 1000)
        .unwrap();
    assert_eq!(variant.suffix.as_deref(), Some("fast"));
    assert!(current.preconditions.iter().any(|state| matches!(
        state,
        LogicalPublicNameImpactPrecondition::PatchVariant {
            id: 1000,
            updated_at: 2,
            ..
        }
    )));
}

#[tokio::test]
async fn r53_public_name_sqlite_concurrent_writers_commit_at_most_one_valid_registry() {
    let database = TestDatabase::new_sqlite_default("r53-public-name-concurrent.sqlite").await;
    seed_valid_graph(&database).await;
    let left = tokio::spawn(insert_logical_validated(database.runtime(), 1, "chat"));
    let right = tokio::spawn(insert_logical_validated(database.runtime(), 2, "chat-fast"));
    let results = [left.await.unwrap(), right.await.unwrap()];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(
                result,
                Err(LogicalPublicNameRepositoryError::RegistryTransition { .. })
            ))
            .count(),
        1
    );
    let report = LogicalPublicNameRepository::report(database.runtime().as_ref())
        .await
        .unwrap();
    assert!(report.is_trusted());
    assert_eq!(report.families.len(), 1);
}

#[tokio::test]
async fn r53_public_name_sqlite_allows_strict_subset_repair_and_rejects_diagnostic_replacement() {
    let database = TestDatabase::new_sqlite_default("r53-public-name-repair.sqlite").await;
    seed_valid_graph(&database).await;
    insert_logical_fixture(&database, 1, "chat").await;
    insert_logical_fixture(&database, 2, "chat-fast").await;
    assert!(
        !LogicalPublicNameRepository::report(database.runtime().as_ref())
            .await
            .unwrap()
            .is_trusted()
    );

    let replacement = database
        .runtime()
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                logical_public_name_transaction!(connection as conn, load_snapshot, {
                    let before = load_snapshot!();
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(
                            "UPDATE logical_model SET current_public_name = 'chat-safe', revision = 1, updated_at = 2
                             WHERE id = 2",
                        ),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("replace conflict Logical name", source))?;
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(
                            "UPDATE request_patch_variant SET current_suffix = 'safe', updated_at = 2
                             WHERE id = 1000",
                        ),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("replace conflict Patch suffix", source))?;
                    let after = load_snapshot!();
                    validate_final_state(&variant_root(), &before, &after)?;
                    Ok::<(), LogicalPublicNameRepositoryError>(())
                })
            })
        })
        .await
        .unwrap_err();
    assert!(matches!(
        replacement,
        LogicalPublicNameRepositoryError::RegistryTransition { .. }
    ));
    let still_invalid = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    assert_eq!(
        still_invalid
            .state
            .logical_models
            .iter()
            .find(|logical| logical.logical_model_id == 2)
            .unwrap()
            .base_name,
        "chat-fast"
    );

    database
        .runtime()
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                logical_public_name_transaction!(connection as conn, load_snapshot, {
                    let before = load_snapshot!();
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(
                            "UPDATE logical_model SET deleted_at = 3, revision = 1, updated_at = 3
                             WHERE id = 2",
                        ),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("repair conflicting Logical Model", source))?;
                    let after = load_snapshot!();
                    validate_final_state(&logical_root(2), &before, &after)?;
                    Ok::<(), LogicalPublicNameRepositoryError>(())
                })
            })
        })
        .await
        .unwrap();
    let repaired = LogicalPublicNameRepository::report(database.runtime().as_ref())
        .await
        .unwrap();
    assert!(repaired.is_trusted());
    assert_eq!(repaired.families.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_R53_POSTGRES_URL database"]
async fn postgres_r53_logical_public_name_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    seed_valid_graph(&database).await;
    insert_logical_fixture(&database, 1, "chat").await;

    let valid = LogicalPublicNameRepository::report(database.runtime().as_ref())
        .await
        .unwrap();
    assert!(valid.is_trusted());
    assert_eq!(
        valid
            .entries
            .iter()
            .map(|entry| entry.public_name.as_str())
            .collect::<Vec<_>>(),
        vec!["chat", "chat-fast"]
    );

    insert_logical_fixture(&database, 2, "chat-fast").await;
    let conflicted = LogicalPublicNameRepository::report(database.runtime().as_ref())
        .await
        .unwrap();
    assert_eq!(conflicted.diagnostics.len(), 1);
    assert_eq!(
        conflicted.diagnostics[0].key.kind,
        LogicalPublicNameDiagnosticKind::PublicNameConflict
    );

    let replacement = database
        .runtime()
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                logical_public_name_transaction!(connection as conn, load_snapshot, {
                    let before = load_snapshot!();
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(
                            "UPDATE logical_model SET current_public_name = 'chat-safe', revision = 1, updated_at = 2
                             WHERE id = 2",
                        ),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("replace conflict Logical name", source))?;
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(
                            "UPDATE request_patch_variant SET current_suffix = 'safe', updated_at = 2
                             WHERE id = 1000",
                        ),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("replace conflict Patch suffix", source))?;
                    let after = load_snapshot!();
                    validate_final_state(&variant_root(), &before, &after)?;
                    Ok::<(), LogicalPublicNameRepositoryError>(())
                })
            })
        })
        .await
        .unwrap_err();
    assert!(matches!(
        replacement,
        LogicalPublicNameRepositoryError::RegistryTransition { .. }
    ));
    let rolled_back = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    assert_eq!(
        rolled_back
            .state
            .logical_models
            .iter()
            .find(|logical| logical.logical_model_id == 2)
            .unwrap()
            .base_name,
        "chat-fast"
    );
    assert_eq!(
        rolled_back
            .state
            .patch_variants
            .iter()
            .find(|variant| variant.variant_id == 1000)
            .unwrap()
            .suffix
            .as_deref(),
        Some("fast")
    );

    database
        .runtime()
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                logical_public_name_transaction!(connection as conn, load_snapshot, {
                    let before = load_snapshot!();
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(
                            "UPDATE logical_model SET deleted_at = 3, revision = 1, updated_at = 3
                             WHERE id = 2",
                        ),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("repair conflicting Logical Model", source))?;
                    let after = load_snapshot!();
                    validate_final_state(&logical_root(2), &before, &after)?;
                    Ok::<(), LogicalPublicNameRepositoryError>(())
                })
            })
        })
        .await
        .unwrap();
    assert!(
        LogicalPublicNameRepository::report(database.runtime().as_ref())
            .await
            .unwrap()
            .is_trusted()
    );

    let preview_before = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    let mut preview_after = preview_before.clone();
    preview_after
        .state
        .patch_variants
        .iter_mut()
        .find(|variant| variant.variant_id == 1000)
        .unwrap()
        .suffix = Some("safe".to_string());
    preview_after.registry = LogicalPublicNameRegistry::build(&preview_after.state);
    let expected = preview_before
        .build_impact(
            LogicalPublicNameImpactOperation::PatchVariantUpdate,
            variant_root(),
            &preview_after,
        )
        .unwrap()
        .fingerprint()
        .unwrap();
    database
        .execute_unbounded_fixture_batch(
            "UPDATE request_patch_variant SET updated_at = 4 WHERE id = 1000;",
        )
        .await;
    let stale = database
        .runtime()
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                logical_public_name_transaction!(connection as conn, load_snapshot, {
                    let before = load_snapshot!();
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(
                            "UPDATE request_patch_variant
                             SET current_suffix = 'safe', updated_at = 5 WHERE id = 1000",
                        ),
                        &mut *conn,
                    )
                    .await
                    .map_err(|source| db_error("apply stale Patch Variant", source))?;
                    let after = load_snapshot!();
                    let impact = before.build_impact(
                        LogicalPublicNameImpactOperation::PatchVariantUpdate,
                        variant_root(),
                        &after,
                    )?;
                    verify_impact_fingerprint(expected, &impact)?;
                    validate_final_state(&variant_root(), &before, &after)?;
                    Ok::<(), LogicalPublicNameRepositoryError>(())
                })
            })
        })
        .await
        .unwrap_err();
    assert!(matches!(
        stale,
        LogicalPublicNameRepositoryError::StateConflict { .. }
    ));
    let current = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    let variant = current
        .state
        .patch_variants
        .iter()
        .find(|variant| variant.variant_id == 1000)
        .unwrap();
    assert_eq!(variant.suffix.as_deref(), Some("fast"));
    assert!(current.preconditions.iter().any(|state| matches!(
        state,
        LogicalPublicNameImpactPrecondition::PatchVariant {
            id: 1000,
            updated_at: 4,
            ..
        }
    )));

    let left = tokio::spawn(insert_logical_validated(database.runtime(), 3, "nova"));
    let right = tokio::spawn(insert_logical_validated(database.runtime(), 4, "nova-fast"));
    let results = [left.await.unwrap(), right.await.unwrap()];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(
                result,
                Err(LogicalPublicNameRepositoryError::RegistryTransition { .. })
            ))
            .count(),
        1
    );
    let final_report = LogicalPublicNameRepository::report(database.runtime().as_ref())
        .await
        .unwrap();
    assert!(final_report.is_trusted());
    assert_eq!(final_report.families.len(), 2);
}
