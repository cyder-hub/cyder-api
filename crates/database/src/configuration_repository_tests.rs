//! Current configuration repositories, not legacy Source adapters. Secret bytes
//! below are opaque dummy persistence fixtures, never usable credentials.

use cyder_domain::{
    channel::{
        ChannelConfig, ChannelCredentialForm, ChannelType, KnownApiRootConfig, VertexChannelConfig,
    },
    enums::{BillingMode, ModelKind, ProviderApiKeyMode},
    model::ModelExecutionDraft,
    provider::{ProviderCatalogAggregate, ProviderRoot, ProviderVersion, ProviderVersionDraft},
};
use diesel::{QueryableByName, sql_types::BigInt};

use crate::{
    StoredSecretEnvelope, TestDatabase,
    error::PersistenceError,
    model::{
        ModelRepository, ModelVersionedRepository, ModelVersionedWriteError, ModelVersionedWriter,
    },
    provider::{
        NewProviderApiKey, ProviderApiKeyRepository, ProviderVersionedRepository,
        ProviderVersionedRepositoryError, UpdateProviderApiKeyMetadata, VersionedWriteOutcome,
    },
    runtime::{DatabaseWorkload, db_execute as async_db_execute},
};

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

async fn count(database: &TestDatabase, sql: &str) -> i64 {
    let sql = sql.to_owned();
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query(sql),
                        &mut **conn,
                    )
                    .await
                    .map(|row| row.count)
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .unwrap()
}

fn initial_provider(id: i64, version_id: i64) -> ProviderCatalogAggregate {
    ProviderCatalogAggregate {
        root: ProviderRoot {
            id,
            current_version_id: version_id,
            provider_key: format!("provider-{id}"),
            current_name: format!("Provider {id}"),
            balance_query_config: None,
            revision: 0,
            deleted_at: None,
            created_at: 0,
            updated_at: 0,
        },
        current: ProviderVersion {
            id: version_id,
            provider_id: id,
            version_no: 1,
            name: format!("Provider {id}"),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
            created_at: 0,
        },
    }
}

async fn seed(database: &TestDatabase) {
    for (id, version_id) in [(1, 11), (6, 66)] {
        assert!(matches!(
            ProviderVersionedRepository::create(database, initial_provider(id, version_id))
                .await
                .unwrap(),
            VersionedWriteOutcome::Appended { .. }
        ));
    }
    // Fixed IDs keep the versioned repository assertions independent of the
    // management producer's ID generator. Management writes are tested below.
    database
        .execute_batch(
            "BEGIN;
         INSERT INTO model (id, provider_id, current_version_id, current_public_name,
             model_kind, billing_mode, revision, created_at, updated_at)
         VALUES (2, 1, 22, 'model', 'CHAT', 'FREE', 0, 0, 0),
                (7, 6, 77, 'other-model', 'CHAT', 'FREE', 0, 0, 0);
         INSERT INTO model_version (id, model_id, provider_id, version_no, public_name,
             upstream_model_name, is_enabled, direct_access_enabled, created_at)
         VALUES (22, 2, 1, 1, 'model', 'remote-model', true, true, 0),
                (77, 7, 6, 1, 'other-model', 'other-remote', true, true, 0);
         COMMIT;",
        )
        .await
        .unwrap();
}

fn draft(current: &ProviderVersion, config: ChannelConfig) -> ProviderVersionDraft {
    ProviderVersionDraft {
        name: current.name.clone(),
        is_enabled: current.is_enabled,
        credential_selection_mode: current.credential_selection_mode.clone(),
        channel_type: config.channel_type(),
        config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
        channel_config: config,
    }
}

async fn switch_and_credential_contract(database: &TestDatabase) {
    let before = ProviderVersionedRepository::get(database, 1).await.unwrap();
    let model_before = ModelVersionedRepository::get(database, 2).await.unwrap();
    for (id, form) in [
        (5, ChannelCredentialForm::ApiKey),
        (8, ChannelCredentialForm::VertexServiceAccount),
    ] {
        let summary = ProviderApiKeyRepository::insert(
            database,
            &NewProviderApiKey {
                id,
                provider_id: 1,
                credential_form: form,
                description: None,
                key_prefix: "fixture".into(),
                key_last4: "1234".into(),
                encrypted_secret: StoredSecretEnvelope::new(
                    vec![0; 8],
                    vec![0; 8],
                    1,
                    "fixture-fingerprint".into(),
                ),
                secret_hmac: "fixture-hmac".into(),
                is_enabled: true,
                created_at: 0,
                updated_at: 0,
            },
        )
        .await
        .unwrap();
        assert_eq!(summary.credential_form, form);
    }
    let saved_secret = ProviderApiKeyRepository::get_stored_by_id(database, 1, 5)
        .await
        .unwrap()
        .stored_secret()
        .unwrap();
    let vertex = before
        .current
        .channel_config
        .plan_type_switch(
            ChannelType::VertexAi,
            Some(VertexChannelConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::VertexAi,
                ),
                project: "fixture-project".into(),
                location: "global".into(),
                use_proxy: false,
            }),
        )
        .unwrap()
        .config;
    assert_eq!(
        ProviderVersionedRepository::update_provider(
            database,
            1,
            0,
            12,
            1,
            draft(&before.current, vertex),
            None
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Appended {
            root_id: 1,
            version_id: 12,
            revision: 1
        }
    );
    let vertex_current = ProviderVersionedRepository::get(database, 1).await.unwrap();
    assert_eq!(vertex_current.current.channel_type, ChannelType::VertexAi);
    assert_eq!(
        vertex_current
            .current
            .channel_config
            .resolved_api_root()
            .unwrap()
            .host_str(),
        Some("aiplatform.googleapis.com")
    );
    // Stale writers cannot insert an orphan or collide with a winner's version_no.
    assert!(matches!(
        ProviderVersionedRepository::update_provider(
            database,
            1,
            0,
            13,
            2,
            draft(&before.current, before.current.channel_config.clone()),
            None
        )
        .await,
        Err(ProviderVersionedRepositoryError::Contract(_))
            | Err(ProviderVersionedRepositoryError::RevisionConflict)
    ));
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM provider_version WHERE id=13"
        )
        .await,
        0
    );
    let openai = vertex_current
        .current
        .channel_config
        .plan_type_switch(ChannelType::Openai, None)
        .unwrap()
        .config;
    assert_eq!(
        ProviderVersionedRepository::update_provider(
            database,
            1,
            1,
            14,
            2,
            draft(&vertex_current.current, openai),
            None
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Appended {
            root_id: 1,
            version_id: 14,
            revision: 2
        }
    );
    let after = ProviderVersionedRepository::get(database, 1).await.unwrap();
    assert_eq!(after.current.channel_config, before.current.channel_config);
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM provider_version WHERE id=11 AND channel_type='OPENAI'"
        )
        .await,
        1
    );
    let model_after = ModelVersionedRepository::get(database, 2).await.unwrap();
    assert_eq!(model_before.root, model_after.root);
    assert_eq!(model_before.current, model_after.current);
    let selections = ProviderApiKeyRepository::list_selections_by_provider_id(database, 1)
        .await
        .unwrap();
    assert_eq!(selections.len(), 2); // Inapplicable forms are retained, not converted/deleted.
    assert_eq!(selections[0].credential_form, ChannelCredentialForm::ApiKey);
    assert_eq!(
        selections[1].credential_form,
        ChannelCredentialForm::VertexServiceAccount
    );
    let saved_after = ProviderApiKeyRepository::get_stored_by_id(database, 1, 5)
        .await
        .unwrap();
    assert_eq!(saved_after.stored_secret().unwrap(), saved_secret);
    assert_eq!(saved_after.credential_form, ChannelCredentialForm::ApiKey);
    assert!(
        ProviderApiKeyRepository::get_stored_by_id(database, 6, 5)
            .await
            .is_err()
    );
    assert!(database.execute_batch("UPDATE provider_credential SET credential_form='VERTEX_SERVICE_ACCOUNT' WHERE id=5;").await.is_err());
    let updated = ProviderApiKeyRepository::update_metadata(
        database,
        1,
        5,
        &UpdateProviderApiKeyMetadata {
            description: Some("metadata only".into()),
            is_enabled: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.credential_form, ChannelCredentialForm::ApiKey);
    assert!(!updated.is_enabled);
    assert_eq!(
        ProviderApiKeyRepository::get_stored_by_id(database, 1, 5)
            .await
            .unwrap()
            .stored_secret()
            .unwrap(),
        saved_secret
    );
}

async fn model_append_contract(database: &TestDatabase) {
    let before = ModelVersionedRepository::get(database, 2).await.unwrap();
    let execution = ModelExecutionDraft {
        public_name: "after".into(),
        upstream_model_name: "remote-after".into(),
        is_enabled: true,
        direct_access_enabled: true,
    };
    let winner = before
        .plan_execution_update(0, 23, 1, execution.clone())
        .unwrap();
    let stale = before.plan_execution_update(0, 24, 1, execution).unwrap();
    assert_eq!(
        ModelVersionedWriter::commit_execution(database, winner, 1)
            .await
            .unwrap(),
        Some(23)
    );
    assert!(matches!(
        ModelVersionedWriter::commit_execution(database, stale, 1).await,
        Err(ModelVersionedWriteError::RevisionConflict)
    ));
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM model_version WHERE id=24"
        )
        .await,
        0
    );
    let after = ModelVersionedRepository::get(database, 2).await.unwrap();
    assert_eq!(after.root.revision, 1);
    assert_eq!(after.current.version_no, 2);
    assert_eq!(after.current.public_name, "after");
    assert_eq!(count(database, "SELECT COUNT(*) AS count FROM model_version WHERE id=22 AND public_name='model' AND upstream_model_name='remote-model'").await, 1);
    // Public plan DTOs cannot leave a changed root if a version insert fails.
    let mut invalid = after
        .plan_execution_update(
            1,
            25,
            2,
            ModelExecutionDraft {
                public_name: "invalid".into(),
                upstream_model_name: "valid".into(),
                is_enabled: true,
                direct_access_enabled: true,
            },
        )
        .unwrap();
    if let cyder_domain::model::ModelExecutionMutationPlan::AppendVersion { version, .. } =
        &mut invalid
    {
        version.upstream_model_name.clear();
    } else {
        panic!("fixture must append");
    }
    assert!(
        ModelVersionedWriter::commit_execution(database, invalid, 2)
            .await
            .is_err()
    );
    let unchanged = ModelVersionedRepository::get(database, 2).await.unwrap();
    assert_eq!(unchanged.root, after.root);
    assert_eq!(unchanged.current, after.current);
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM model_version WHERE id=25"
        )
        .await,
        0
    );
    // Unlike the invalid-name case above, this is a valid domain plan whose
    // version INSERT fails after the root CAS: historical ID 22 already exists.
    let duplicate_history = after
        .plan_execution_update(
            1,
            22,
            2,
            ModelExecutionDraft {
                public_name: "sql-rollback".into(),
                upstream_model_name: "valid".into(),
                is_enabled: true,
                direct_access_enabled: true,
            },
        )
        .unwrap();
    assert!(matches!(
        ModelVersionedWriter::commit_execution(database, duplicate_history, 2).await,
        Err(ModelVersionedWriteError::Persistence(_))
    ));
    assert_eq!(
        ModelVersionedRepository::get(database, 2).await.unwrap(),
        after
    );
    assert_eq!(count(database, "SELECT COUNT(*) AS count FROM model_version WHERE id=22 AND version_no=1 AND public_name='model'").await, 1);
}

async fn forged_model_plan_contract(database: &TestDatabase) {
    let before = ModelVersionedRepository::get(database, 2).await.unwrap();
    let now = before.current.created_at + 1;
    let valid = before
        .plan_execution_update(
            before.root.revision,
            124,
            now,
            ModelExecutionDraft {
                public_name: "validated-plan".into(),
                upstream_model_name: "remote".into(),
                is_enabled: true,
                direct_access_enabled: true,
            },
        )
        .unwrap();
    for mutation in 0..8 {
        let mut forged = valid.clone();
        let cyder_domain::model::ModelExecutionMutationPlan::AppendVersion {
            new_revision,
            version,
            ..
        } = &mut forged
        else {
            panic!("fixture must append");
        };
        match mutation {
            0 => *new_revision = before.root.revision,
            1 => *new_revision += 1,
            2 => version.version_no = before.current.version_no,
            3 => version.version_no += 1,
            4 => version.provider_id = 6,
            5 => version.created_at = before.current.created_at,
            6 => version.public_name = " padded ".into(),
            7 => version.upstream_model_name = "line\nbreak".into(),
            _ => unreachable!(),
        }
        assert!(
            matches!(
                ModelVersionedWriter::commit_execution(database, forged, now).await,
                Err(ModelVersionedWriteError::Contract(_))
            ),
            "mutation {mutation}"
        );
        assert_eq!(
            ModelVersionedRepository::get(database, 2).await.unwrap(),
            before
        );
        assert_eq!(
            count(
                database,
                "SELECT COUNT(*) AS count FROM model_version WHERE id=124"
            )
            .await,
            0
        );
    }
    for new_revision in [
        before.root.revision,
        before.root.revision + 1,
        before.root.revision + 2,
    ] {
        let forged = cyder_domain::model::ModelGovernanceMutationPlan::UpdateRoot {
            expected_revision: before.root.revision,
            new_revision,
            billing_mode: before.root.billing_mode.clone(),
            current_rate_card_id: before.root.current_rate_card_id,
        }; // Even +1 is invalid: unchanged governance is a Noop.
        assert!(matches!(
            ModelVersionedWriter::commit_governance(database, 2, forged, now).await,
            Err(ModelVersionedWriteError::Contract(_))
        ));
        assert_eq!(
            ModelVersionedRepository::get(database, 2).await.unwrap(),
            before
        );
    }
}

#[tokio::test]
async fn model_writer_revalidates_mutable_execution_and_governance_plans_before_root_cas() {
    let database = TestDatabase::new_sqlite_default("configuration-model-plan.sqlite").await;
    seed(&database).await;
    forged_model_plan_contract(&database).await;
}

async fn ownership_and_live_name_contract(database: &TestDatabase) {
    let provider_before = ProviderVersionedRepository::get(database, 6).await.unwrap();
    let model_before = ModelVersionedRepository::get(database, 2).await.unwrap();
    // Disabling execution does not release either Provider uniqueness key.
    let mut disabled = draft(
        &provider_before.current,
        provider_before.current.channel_config.clone(),
    );
    disabled.is_enabled = false;
    ProviderVersionedRepository::update_provider(database, 6, 0, 67, 1, disabled, None)
        .await
        .unwrap();
    for duplicate_key in [true, false] {
        let mut duplicate = initial_provider(9, 99);
        if duplicate_key {
            duplicate.root.provider_key = provider_before.root.provider_key.clone();
        } else {
            duplicate.root.current_name = provider_before.root.current_name.clone();
            duplicate.current.name = provider_before.current.name.clone();
        }
        assert!(
            ProviderVersionedRepository::create(database, duplicate)
                .await
                .is_err()
        );
        assert_eq!(
            count(
                database,
                "SELECT COUNT(*) AS count FROM provider WHERE id=9"
            )
            .await,
            0
        );
        assert_eq!(
            count(
                database,
                "SELECT COUNT(*) AS count FROM provider_version WHERE id=99"
            )
            .await,
            0
        );
    }
    // Physical names are reserved per Provider, including disabled Models.
    let reserved = ModelRepository::create(
        database,
        1,
        "reserved",
        None,
        ModelKind::Chat,
        BillingMode::Free,
        false,
    )
    .await
    .unwrap();
    let model_count = count(database, "SELECT COUNT(*) AS count FROM model").await;
    let version_count = count(database, "SELECT COUNT(*) AS count FROM model_version").await;
    assert!(
        ModelRepository::create(
            database,
            1,
            "reserved",
            None,
            ModelKind::Chat,
            BillingMode::Free,
            true,
        )
        .await
        .is_err()
    );
    assert_eq!(
        count(database, "SELECT COUNT(*) AS count FROM model").await,
        model_count
    );
    assert_eq!(
        count(database, "SELECT COUNT(*) AS count FROM model_version").await,
        version_count
    );
    let other_owner = ModelRepository::create(
        database,
        6,
        "reserved",
        None,
        ModelKind::Chat,
        BillingMode::Free,
        false,
    )
    .await
    .unwrap();
    assert_ne!(reserved.id, other_owner.id);
    assert_eq!(other_owner.provider_id, 6);
    let conflicting = model_before
        .plan_execution_update(
            model_before.root.revision,
            123,
            1,
            ModelExecutionDraft {
                public_name: "reserved".into(),
                upstream_model_name: "remote".into(),
                is_enabled: true,
                direct_access_enabled: true,
            },
        )
        .unwrap();
    assert!(matches!(
        ModelVersionedWriter::commit_execution(database, conflicting, 1).await,
        Err(ModelVersionedWriteError::PublicNameConflict)
    ));
    assert_eq!(
        ModelVersionedRepository::get(database, 2).await.unwrap(),
        model_before
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM model_version WHERE id=123"
        )
        .await,
        0
    );

    let credential = NewProviderApiKey {
        id: 90,
        provider_id: 999,
        credential_form: ChannelCredentialForm::ApiKey,
        description: None,
        key_prefix: "fixture".into(),
        key_last4: "1234".into(),
        encrypted_secret: StoredSecretEnvelope::new(
            vec![0; 8],
            vec![0; 8],
            1,
            "fixture-fingerprint".into(),
        ),
        secret_hmac: "fixture-hmac".into(),
        is_enabled: true,
        created_at: 0,
        updated_at: 0,
    };
    assert!(
        ProviderApiKeyRepository::insert(database, &credential)
            .await
            .is_err()
    );
    assert_eq!(
        count(
            database,
            "SELECT COUNT(*) AS count FROM provider_credential WHERE id=90"
        )
        .await,
        0
    );
    let credential = NewProviderApiKey {
        provider_id: 1,
        ..credential
    };
    ProviderApiKeyRepository::insert(database, &credential)
        .await
        .unwrap();
    let secret_before = ProviderApiKeyRepository::get_stored_by_id(database, 1, 90)
        .await
        .unwrap()
        .stored_secret()
        .unwrap();
    assert!(
        ProviderApiKeyRepository::get_summary_by_id(database, 6, 90)
            .await
            .is_err()
    );
    assert!(
        ProviderApiKeyRepository::update_metadata(
            database,
            6,
            90,
            &UpdateProviderApiKeyMetadata {
                description: Some("wrong owner".into()),
                is_enabled: false
            },
        )
        .await
        .is_err()
    );
    assert_eq!(
        ProviderApiKeyRepository::soft_delete(database, 6, 90)
            .await
            .unwrap(),
        0
    );
    let still_owned = ProviderApiKeyRepository::get_stored_by_id(database, 1, 90)
        .await
        .unwrap();
    assert!(still_owned.is_enabled);
    assert_eq!(still_owned.description, None);
    assert_eq!(still_owned.stored_secret().unwrap(), secret_before);
}

#[tokio::test]
async fn current_configuration_repositories_enforce_owned_credentials_and_live_name_reservation() {
    let database = TestDatabase::new_sqlite_default("configuration-owned-names.sqlite").await;
    seed(&database).await;
    ownership_and_live_name_contract(&database).await;
}

#[tokio::test]
async fn current_provider_model_catalogs_use_one_query_each() {
    let database = TestDatabase::new_sqlite_default("configuration-catalog.sqlite").await;
    seed(&database).await;
    let counter = database.query_counter().await;
    let start = counter.queries();
    assert_eq!(
        ProviderVersionedRepository::list(&database)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        counter.queries() - start,
        1 + 1,
        "one catalog SQL plus the bb8 SQLite checkout validation query"
    );
    let start = counter.queries();
    assert_eq!(
        ModelVersionedRepository::list(&database)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        counter.queries() - start,
        1 + 1,
        "one catalog SQL plus the bb8 SQLite checkout validation query"
    );
}

#[tokio::test]
async fn provider_type_switch_retains_models_both_credential_forms_and_secret_identity() {
    let database = TestDatabase::new_sqlite_default("configuration-switch.sqlite").await;
    seed(&database).await;
    switch_and_credential_contract(&database).await;
}

#[tokio::test]
async fn model_append_claims_root_cas_before_version_uniqueness_and_rolls_back_failed_insert() {
    let database = TestDatabase::new_sqlite_default("configuration-model-cas.sqlite").await;
    seed(&database).await;
    model_append_contract(&database).await;
}

#[tokio::test]
async fn provider_invalid_create_ownership_and_update_config_write_nothing() {
    let database = TestDatabase::new_sqlite_default("configuration-invalid-write.sqlite").await;
    let mut invalid = initial_provider(1, 11);
    invalid.current.provider_id = 6;
    assert!(
        ProviderVersionedRepository::create(&database, invalid)
            .await
            .is_err()
    );
    assert_eq!(
        count(&database, "SELECT COUNT(*) AS count FROM provider").await,
        0
    );
    seed(&database).await;
    let before = ProviderVersionedRepository::get(&database, 1)
        .await
        .unwrap();
    let mut invalid = draft(&before.current, before.current.channel_config.clone());
    invalid.channel_type = ChannelType::VertexAi;
    assert!(
        ProviderVersionedRepository::update_provider(&database, 1, 0, 12, 1, invalid, None)
            .await
            .is_err()
    );
    assert_eq!(
        ProviderVersionedRepository::get(&database, 1)
            .await
            .unwrap(),
        before
    );
    assert_eq!(
        count(&database, "SELECT COUNT(*) AS count FROM provider_version").await,
        2
    );
}

#[tokio::test]
async fn repository_rejects_persisted_unknown_required_and_unsafe_channel_fields() {
    for (channel, config) in [
        (
            "OPENAI",
            r#"{"use_proxy":false,"path_override":"sentinel-private"}"#,
        ),
        (
            "OPENAI",
            r#"{"base_url_override":"https://user:sentinel-private@example.com/v1","use_proxy":false}"#,
        ),
        (
            "OPENAI",
            r#"{"base_url_override":null,"use_proxy":"false"}"#,
        ),
        ("OPENAI_COMPATIBLE", r#"{"base_url":"","use_proxy":false}"#),
        ("VERTEX_AI", r#"{"location":"global","use_proxy":false}"#),
    ] {
        let database = TestDatabase::new_sqlite_default("configuration-invalid-read.sqlite").await;
        database.execute_batch(format!(
            "BEGIN; INSERT INTO provider (id, current_version_id, provider_key, current_name, revision, created_at, updated_at)
             VALUES (1, 11, 'provider', 'Provider', 0, 0, 0);
             INSERT INTO provider_version (id, provider_id, version_no, name, is_enabled, credential_selection_mode,
                 channel_type, config_structure_version, config_json, created_at)
             VALUES (11, 1, 1, 'Provider', true, 'QUEUE', '{channel}', 1, '{config}', 0); COMMIT;"
        )).await.unwrap(); // Valid DB object shape is not sufficient domain configuration.
        let error = ProviderVersionedRepository::get(&database, 1)
            .await
            .unwrap_err();
        assert!(!error.to_string().contains("sentinel-private"));
        assert!(ProviderVersionedRepository::list(&database).await.is_err());
    }
}

#[tokio::test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
async fn postgres_current_configuration_repositories_preserve_cas_and_credential_contracts() {
    use diesel::{RunQueryDsl, connection::SimpleConnection, sql_types::Text};
    #[derive(QueryableByName)]
    struct SchemaRow {
        #[diesel(sql_type = Text)]
        value: String,
    }
    struct OwnedSchema {
        connection: diesel::PgConnection,
        name: String,
    }
    impl Drop for OwnedSchema {
        fn drop(&mut self) {
            if let Err(error) = self
                .connection
                .batch_execute(&format!("DROP SCHEMA {} CASCADE;", self.name))
            {
                // Cleanup failure fails a normal test; do not double-panic and
                // abort the process while an earlier assertion is unwinding.
                assert!(
                    std::thread::panicking(),
                    "owned test schema cleanup failed: {error}"
                );
            }
        }
    }
    // Reuse the existing loopback/database/PG17 guard, never reset public.
    let mut connection = crate::channel_migration_smoke_tests::isolated_postgres_connection();
    let name = diesel::sql_query("SELECT current_schema()::text AS value")
        .get_result::<SchemaRow>(&mut connection)
        .unwrap()
        .value;
    assert!(
        name.starts_with("r101_channel_")
            && name.len() == 45
            && name[13..].bytes().all(|b| b.is_ascii_hexdigit())
    );
    connection.batch_execute("COMMIT;").unwrap(); // Other runtime pool connections must see this schema.
    let _owned = OwnedSchema {
        connection,
        name: name.clone(),
    };
    let base = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    let url = format!("{base}?options=-csearch_path%3D{name}"); // Test-only, owned namespace, not runtime config overrides.
    let database = TestDatabase::new_postgres(&url).await;
    seed(&database).await;
    switch_and_credential_contract(&database).await;
    model_append_contract(&database).await;
    ownership_and_live_name_contract(&database).await;
    forged_model_plan_contract(&database).await;
    assert!(database.close_and_drain().await.completed);
    drop(database);
}
