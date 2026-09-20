use cyder_domain::channel::ChannelType;
use std::sync::Arc;

use cyder_domain::logical_model::{
    LogicalPublicNameDiagnosticKind, LogicalPublicNameImpactOperation, LogicalPublicNameImpactRoot,
    LogicalPublicNameImpactRootKind,
};

use super::*;
use crate::runtime::db_execute as async_db_execute;
use crate::{TestDatabase, runtime::DatabaseWorkload};

const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_schema_test";
const POSTGRES_USER: &str = "postgres";

fn projection_fixture(
    other_provider_version: i64,
    other_channel: DbChannelType,
    other_revision: i64,
) -> LogicalPublicNameDatabaseSnapshot {
    build_snapshot(
        vec![
            (1, 101, ChannelType::Openai.into(), 0, 1, None),
            (
                6,
                other_provider_version,
                other_channel,
                other_revision,
                2,
                None,
            ),
        ],
        vec![(2, "chat".into(), 10, 0, None, 1)],
        vec![(10, 1, 110, 0, None, 1)],
        vec![(
            1000,
            11000,
            1,
            "CHAT_COMPLETIONS".into(),
            0,
            None,
            Some("fast".into()),
            false,
            None,
            1,
        )],
    )
    .unwrap()
}

#[test]
fn r101_unreferenced_provider_channel_switch_invalidates_public_name_preview() {
    let before = projection_fixture(106, ChannelType::Openai.into(), 0);
    let switched = projection_fixture(206, ChannelType::Gemini.into(), 1);
    assert_eq!(before.state, switched.state);
    assert_eq!(before.registry, switched.registry);
    assert_ne!(before.preconditions, switched.preconditions);
    // Even a Preview for another root must not omit the unreferenced Provider.
    let old_preview = build_logical_rename_impact(&before, 2, "renamed".into()).unwrap();
    let new_preview = build_logical_rename_impact(&switched, 2, "renamed".into()).unwrap();
    assert!(matches!(
        verify_impact_fingerprint(old_preview.fingerprint().unwrap(), &new_preview),
        Err(LogicalPublicNameRepositoryError::StateConflict { .. })
    ));
    assert!(old_preview.preconditions().iter().any(|condition| matches!(
        condition,
        LogicalPublicNameImpactPrecondition::Provider {
            id: 6,
            current_version_id: 106,
            channel_type: cyder_domain::channel::ChannelType::Openai,
            revision: 0,
            ..
        }
    )));
    let returned = projection_fixture(306, ChannelType::Openai.into(), 2);
    assert_eq!(before.registry, returned.registry);
    assert_eq!(before.state.patch_variants, returned.state.patch_variants);
    assert!(matches!(
        verify_impact_fingerprint(
            old_preview.fingerprint().unwrap(),
            &build_logical_rename_impact(&returned, 2, "renamed".into()).unwrap(),
        ),
        Err(LogicalPublicNameRepositoryError::StateConflict { .. })
    ));
}

#[test]
fn r101_public_name_projection_retains_deleted_root_preconditions() {
    let snapshot = build_snapshot(
        vec![(1, 101, ChannelType::Gemini.into(), 1, 2, Some(2))],
        vec![(2, "chat".into(), 10, 1, Some(2), 2)],
        vec![(10, 1, 110, 1, Some(2), 2)],
        vec![(
            1000,
            11000,
            1,
            "RESPONSES".into(),
            1,
            Some(10),
            None,
            false,
            Some(2),
            2,
        )],
    )
    .unwrap();
    assert!(snapshot.registry.entries.is_empty());
    assert!(snapshot.state.target_models.is_empty());
    assert!(snapshot.state.patch_variants.is_empty());
    assert_eq!(snapshot.preconditions.len(), 4);
    assert!(
        snapshot
            .preconditions
            .iter()
            .all(|condition| match condition {
                LogicalPublicNameImpactPrecondition::LogicalModel { deleted, .. }
                | LogicalPublicNameImpactPrecondition::TargetModel { deleted, .. }
                | LogicalPublicNameImpactPrecondition::Provider { deleted, .. }
                | LogicalPublicNameImpactPrecondition::PatchVariant { deleted, .. } => *deleted,
            })
    );
    assert!(snapshot.preconditions.iter().any(|condition| matches!(
        condition,
        LogicalPublicNameImpactPrecondition::PatchVariant {
            id: 1000,
            current_version_id: 11000,
            provider_id: 1,
            request_contract: ApiRequestContractId::Responses,
            model_id: Some(10),
            enabled: false,
            ..
        }
    )));
}

#[test]
fn r101_public_name_projection_rejects_unknown_and_utility_contract_without_echoing_input() {
    for value in [
        "private-contract-sentinel",
        "GEMINI_COUNT_TOKENS",
        "responses",
    ] {
        for deleted in [None, Some(2)] {
            let error = build_snapshot(
                vec![],
                vec![],
                vec![],
                vec![(
                    1000,
                    11000,
                    1,
                    value.into(),
                    0,
                    None,
                    None,
                    false,
                    deleted,
                    1,
                )],
            )
            .unwrap_err();
            assert!(matches!(
                error,
                LogicalPublicNameRepositoryError::Persistence(_)
            ));
            assert!(!error.to_string().contains(value));
            assert!(!format!("{error:?}").contains(value));
        }
    }
    for (value, expected) in [
        ("CHAT_COMPLETIONS", ApiRequestContractId::ChatCompletions),
        ("RESPONSES", ApiRequestContractId::Responses),
        (
            "ANTHROPIC_MESSAGES",
            ApiRequestContractId::AnthropicMessages,
        ),
        (
            "GEMINI_GENERATE_CONTENT",
            ApiRequestContractId::GeminiGenerateContent,
        ),
    ] {
        assert_eq!(decode_contract(value).unwrap(), expected);
    }
}

async fn seed_valid_graph(database: &TestDatabase) {
    let blob32 = match database.runtime().backend() {
        crate::runtime::DatabaseBackendKind::Postgres => "decode(repeat('00',32),'hex')",
        crate::runtime::DatabaseBackendKind::Sqlite => "zeroblob(32)",
    };
    // SQL-only namespace fixture; the zero rule digest is not canonical evidence.
    database.execute_unbounded_fixture_batch(format!("BEGIN;
        INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
            VALUES(1,10001,'provider-1','Provider 1',0,1,1);
        INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,channel_type,config_structure_version,config_json,created_at)
            VALUES(10001,1,1,'Provider 1',FALSE,'QUEUE','OPENAI_COMPATIBLE',1,
                '{{\"base_url\":\"https://example.test/v1\",\"use_proxy\":false}}',1);
        INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
            VALUES(10,1,10010,'physical-chat',0,1,1);
        INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
            VALUES(10010,10,1,1,'physical-chat','physical-chat',TRUE,TRUE,1);
        INSERT INTO model_version_capability(model_version_id,capability)
            VALUES(10010,'CONVERSATION');
        INSERT INTO request_patch_variant(id,provider_id,request_contract,model_id,current_version_id,current_suffix,revision,created_at,updated_at)
            VALUES(1000,1,'CHAT_COMPLETIONS',NULL,11000,'fast',0,1,1);
        INSERT INTO request_patch_variant_version(id,variant_id,version_no,suffix,is_enabled,expose_in_models,rules_schema_version,rules_payload,payload_hash,created_at)
            VALUES(11000,1000,1,'fast',TRUE,FALSE,1,'[]',{blob32},1);
        COMMIT;")).await;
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
                id, current_version_id, current_public_name, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES ({id}, {version_id}, '{name}', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id,
                is_enabled, capability_policy, created_at
             ) VALUES ({version_id}, {id}, 1, '{name}', 10, TRUE, 'FOLLOW_TARGET', 1);
             COMMIT;"
        ))
        .await;
}

fn logical_root(logical_model_id: i64) -> LogicalPublicNameImpactRoot {
    LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::LogicalModel,
        id: logical_model_id,
        affected_logical_model_ids: vec![logical_model_id],
        affected_provider_ids: vec![1],
        affected_variant_ids: vec![1000],
    }
}

fn variant_root() -> LogicalPublicNameImpactRoot {
    LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::PatchVariant,
        id: 1000,
        affected_logical_model_ids: vec![1, 2],
        affected_provider_ids: vec![1],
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
                                id, current_version_id, current_public_name,
                                description, revision, deleted_at, created_at, updated_at
                             ) VALUES (
                                {logical_model_id}, {version_id}, '{name}', NULL,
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
                                target_model_id, is_enabled, capability_policy, created_at
                             ) VALUES (
                                {version_id}, {logical_model_id}, 1, '{name}', 10, TRUE, 'FOLLOW_TARGET', 2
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
            && diagnostic.key.provider_ids == vec![1]
            && diagnostic.key.variant_ids == vec![1000]
    }));

    let input = cyder_domain::request_patch::RequestPatchVariantInput {
        provider_id: 1,
        request_contract: cyder_domain::channel::ApiRequestContractId::ChatCompletions,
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
async fn r101_public_name_sqlite_loader_diagnoses_missing_target_provider_and_invalid_patch_scope()
{
    let database = TestDatabase::new_sqlite_default("r101-public-name-missing.sqlite").await;
    seed_valid_graph(&database).await;
    database.execute_unbounded_fixture_batch("PRAGMA foreign_keys=OFF;
        INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
            VALUES(6,60006,'provider-6','Provider 6',0,1,1);
        INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,channel_type,config_structure_version,config_json,created_at)
            VALUES(60006,6,1,'Provider 6',TRUE,'QUEUE','OPENAI',1,'{}',1);
        INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
            VALUES(11,999,10011,'missing-provider',0,1,1),(12,6,10012,'foreign-scope',0,1,1);
        INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
            VALUES(10011,11,999,1,'missing-provider','missing-provider',TRUE,TRUE,1),(10012,12,6,1,'foreign-scope','foreign-scope',TRUE,TRUE,1);
        INSERT INTO logical_model(id,current_version_id,current_public_name,description,revision,created_at,updated_at)
            VALUES(1,20001,'missing-target',NULL,0,1,1),(2,20002,'missing-provider',NULL,0,1,1),(3,20003,'invalid-scope',NULL,0,1,1);
        INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at)
            VALUES(20001,1,1,'missing-target',999,TRUE,'FOLLOW_TARGET',1),(20002,2,1,'missing-provider',11,TRUE,'FOLLOW_TARGET',1),(20003,3,1,'invalid-scope',12,TRUE,'FOLLOW_TARGET',1);
        INSERT INTO request_patch_variant(id,provider_id,request_contract,model_id,current_version_id,current_suffix,revision,created_at,updated_at)
            VALUES(1001,1,'CHAT_COMPLETIONS',12,11001,'wrong',0,1,1);
        INSERT INTO request_patch_variant_version(id,variant_id,version_no,suffix,is_enabled,expose_in_models,rules_schema_version,rules_payload,payload_hash,created_at)
            VALUES(11001,1001,1,'wrong',TRUE,FALSE,1,'[]',zeroblob(32),1);
        PRAGMA foreign_keys=ON;").await;
    let report = LogicalPublicNameRepository::report(database.runtime().as_ref())
        .await
        .unwrap();
    let kinds = report
        .diagnostics
        .iter()
        .map(|d| d.key.kind)
        .collect::<std::collections::BTreeSet<_>>();
    assert!(kinds.contains(&LogicalPublicNameDiagnosticKind::MissingTargetModel));
    assert!(kinds.contains(&LogicalPublicNameDiagnosticKind::MissingProvider));
    assert!(kinds.contains(&LogicalPublicNameDiagnosticKind::InvalidPatchScope));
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
                id, current_version_id, current_public_name, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES (1, 20001, 'deleted-target', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id,
                is_enabled, capability_policy, created_at
             ) VALUES (20001, 1, 1, 'deleted-target', 10, TRUE, 'FOLLOW_TARGET', 1);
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
                            provider::table
                                .inner_join(provider_version::table.on(
                                    provider_version::dsl::id.eq(provider::dsl::current_version_id),
                                ))
                                .filter(provider::dsl::id.eq(1_i64))
                                .select(provider_version::dsl::is_enabled),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("load Provider before concurrent commit", source)
                        })?;
                        first_read_tx
                            .send(())
                            .expect("reader should signal its established snapshot");
                        writer_committed_rx
                            .await
                            .expect("writer should commit before the second read");
                        let after = diesel_async::RunQueryDsl::first::<bool>(
                            provider::table
                                .inner_join(provider_version::table.on(
                                    provider_version::dsl::id.eq(provider::dsl::current_version_id),
                                ))
                                .filter(provider::dsl::id.eq(1_i64))
                                .select(provider_version::dsl::is_enabled),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("load Provider after concurrent commit", source)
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
    let current = crate::provider::ProviderVersionedRepository::get(database.runtime().as_ref(), 1)
        .await
        .unwrap();
    crate::provider::ProviderVersionedRepository::update_provider(
        database.runtime().as_ref(),
        1,
        0,
        10002,
        2,
        cyder_domain::provider::ProviderVersionDraft {
            name: current.current.name.clone(),
            is_enabled: true,
            credential_selection_mode: current.current.credential_selection_mode.clone(),
            channel_type: current.current.channel_type,
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: current.current.channel_config.clone(),
        },
        None,
    )
    .await
    .expect("Provider update should commit while reader keeps its snapshot");
    writer_committed_tx
        .send(())
        .expect("reader should remain active until its second read");

    let (before, after) = reader.await.unwrap().unwrap();
    assert!(!before);
    assert_eq!(after, before);
    assert!(
        crate::provider::ProviderVersionedRepository::get(database.runtime().as_ref(), 1)
            .await
            .unwrap()
            .current
            .is_enabled
    );
}

#[tokio::test]
async fn r101_channel_switch_retains_invalid_namespace_and_patch_configuration_without_mutating_family()
 {
    let database = TestDatabase::new_sqlite_default("r101-channel-invalid-namespace.sqlite").await;
    seed_valid_graph(&database).await;
    insert_logical_fixture(&database, 1, "chat").await;
    insert_logical_fixture(&database, 2, "chat-fast").await;
    let before = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    assert!(!before.registry.is_trusted());
    let current = crate::provider::ProviderVersionedRepository::get(database.runtime().as_ref(), 1)
        .await
        .unwrap();
    let config = cyder_domain::channel::ChannelConfig::Gemini(
        cyder_domain::channel::KnownApiRootConfig::for_channel(
            cyder_domain::channel::ChannelType::Gemini,
        ),
    );
    crate::provider::ProviderVersionedRepository::update_provider(
        database.runtime().as_ref(),
        1,
        0,
        10002,
        2,
        cyder_domain::provider::ProviderVersionDraft {
            name: current.current.name.clone(),
            is_enabled: current.current.is_enabled,
            credential_selection_mode: current.current.credential_selection_mode.clone(),
            channel_type: config.channel_type(),
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: config,
        },
        None,
    )
    .await
    .unwrap();
    let after = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    assert_eq!(before.registry, after.registry);
    assert_eq!(before.state.patch_variants, after.state.patch_variants);
    assert_ne!(before.preconditions, after.preconditions);
    assert!(after.preconditions.iter().any(|p| matches!(
        p,
        LogicalPublicNameImpactPrecondition::Provider {
            id: 1,
            current_version_id: 10002,
            revision: 1,
            ..
        }
    )));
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

async fn assert_postgres_root_lock_reads_version_committed_while_waiting(database: &TestDatabase) {
    use diesel_async::AsyncConnection;
    let before = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    let preview = build_logical_rename_impact(&before, 1, "renamed".into()).unwrap();
    let expected = preview.fingerprint().unwrap();
    let application = format!(
        "r101_namespace_wait_{}",
        database.runtime().id_generator().generate_id()
    );
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    let writer_runtime = database.runtime();
    let writer = tokio::spawn(async move {
        writer_runtime.run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let crate::runtime::RuntimeConnection::Postgres(conn) = connection else {
                    panic!("PostgreSQL namespace race must use the guarded dedicated database");
                };
                conn.transaction(async move |conn| {
                    // Valid SQL configuration fixture, deliberately held uncommitted
                    // so the actual namespace macro must wait on this root.
                    for query in [
                        "INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,channel_type,config_structure_version,config_json,created_at) VALUES(10002,1,2,'Provider 1',FALSE,'QUEUE','GEMINI',1,'{\"base_url_override\":null,\"use_proxy\":false}',2)",
                        "UPDATE provider SET current_version_id=10002,revision=1,updated_at=2 WHERE id=1",
                    ] {
                        diesel_async::RunQueryDsl::execute(diesel::sql_query(query), &mut *conn)
                            .await.map_err(|source| db_error("hold concurrent Provider type switch", source))?;
                    }
                    let _ = ready_tx.send(());
                    release_rx.await.expect("race coordinator must release the writer");
                    Ok::<(), LogicalPublicNameRepositoryError>(())
                }).await
            })
        }).await
    });
    ready_rx
        .await
        .expect("writer must hold a live uncommitted Provider root");
    let reader_runtime = database.runtime();
    let reader_application = application.clone();
    let reader_before = before.clone();
    let reader = tokio::spawn(async move {
        reader_runtime
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let crate::runtime::RuntimeConnection::Postgres(conn) = connection else {
                        panic!("PostgreSQL namespace race must use the guarded dedicated database");
                    };
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("SELECT set_config('application_name', $1, false)")
                            .bind::<diesel::sql_types::Text, _>(reader_application),
                        &mut **conn,
                    )
                    .await
                    .map_err(|source| db_error("identify namespace lock waiter", source))?;
                    // Reborrow the enum so this is the same production macro, not a
                    // hand-written approximation of its locks or joined projections.
                    let result =
                        logical_public_name_transaction!(connection as conn, load_snapshot, {
                            let current = load_snapshot!();
                            assert!(current.preconditions.iter().any(|condition| matches!(
                                condition,
                                LogicalPublicNameImpactPrecondition::Provider {
                                    id: 1,
                                    current_version_id: 10002,
                                    channel_type: cyder_domain::channel::ChannelType::Gemini,
                                    revision: 1,
                                    ..
                                }
                            )));
                            assert_eq!(current.registry, reader_before.registry);
                            let current_preview =
                                build_logical_rename_impact(&current, 1, "renamed".into())?;
                            verify_impact_fingerprint(expected, &current_preview)?;
                            Ok::<(), LogicalPublicNameRepositoryError>(())
                        });
                    let crate::runtime::RuntimeConnection::Postgres(conn) = connection else {
                        unreachable!()
                    };
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("SELECT set_config('application_name', '', false)"),
                        &mut **conn,
                    )
                    .await
                    .map_err(|source| db_error("clear namespace lock waiter identity", source))?;
                    result
                })
            })
            .await
    });
    #[derive(diesel::QueryableByName)]
    struct WaiterCount {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        count: i64,
    }
    let monitor = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        loop {
            let application = application.clone();
            let waiting = database.runtime().run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<WaiterCount>(
                            diesel::sql_query("SELECT count(*) AS count FROM pg_stat_activity WHERE datname=current_database() AND application_name=$1 AND state='active' AND wait_event_type='Lock'")
                                .bind::<diesel::sql_types::Text, _>(application), &mut **conn,
                        ).await.map(|row| row.count).map_err(PersistenceError::from)
                    })
                })
            }).await.unwrap();
            if waiting == 1 { break; }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }).await;
    // Release even when observation fails; do not leave a blocked pool task.
    let _ = release_tx.send(());
    writer.await.unwrap().unwrap();
    let result = reader.await.unwrap();
    monitor.expect("pg_stat_activity must prove a live lock wait before writer commit");
    assert!(matches!(
        result,
        Err(LogicalPublicNameRepositoryError::StateConflict { .. })
    ));
    let after = LogicalPublicNameRepository::snapshot(database.runtime().as_ref())
        .await
        .unwrap();
    assert_eq!(after.registry, before.registry);
    assert_eq!(after.state.patch_variants, before.state.patch_variants);
    assert_eq!(after.state.logical_models, before.state.logical_models);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires dedicated single-loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres_r53_logical_public_name_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let host_port = database_url
        .strip_prefix("postgres://")
        .or_else(|| database_url.strip_prefix("postgresql://"))
        .and_then(|u| u.split_once('/'))
        .filter(|(_, db)| *db == POSTGRES_DATABASE)
        .map(|(authority, _)| authority.rsplit('@').next().unwrap_or_default());
    assert!(
        !database_url.contains('?')
            && !database_url.contains('#')
            && host_port.is_some_and(|h| h
                .strip_prefix("127.0.0.1:")
                .or_else(|| h.strip_prefix("localhost:"))
                .or_else(|| h.strip_prefix("[::1]:"))
                .is_some_and(|p| !p.is_empty()
                    && p.bytes().all(|b| b.is_ascii_digit())
                    && p.parse::<u16>().is_ok_and(|p| p != 0))),
        "namespace PG reset requires dedicated single-loopback URL without overrides"
    );
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    seed_valid_graph(&database).await;
    insert_logical_fixture(&database, 1, "chat").await;

    assert_postgres_root_lock_reads_version_committed_while_waiting(&database).await;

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
