use super::*;
use cyder_database::{StoredSecretEnvelope, operation_audit::DatabaseMutationAudit, provider::*};
use cyder_domain::{
    channel::{
        CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelCredentialForm, ChannelType,
        GenerationApiPolicy, KnownApiRootConfig,
    },
    enums::ProviderApiKeyMode,
    provider::ProviderVersionDraft,
};

fn audit(
    id: i64,
    kind: OperationKind,
    target: OperationTarget,
    revision: Option<i64>,
) -> DatabaseMutationAudit {
    let credential = matches!(
        kind,
        OperationKind::ProviderCredentialCreate
            | OperationKind::ProviderCredentialUpdate
            | OperationKind::ProviderCredentialDelete
    );
    let revision = match kind {
        OperationKind::ProviderCredentialCreate => Some(1),
        OperationKind::ProviderCredentialUpdate => Some(2),
        OperationKind::ProviderCredentialDelete => revision.or(Some(3)),
        _ => revision,
    };
    DatabaseMutationAudit::new(
        AuditedOperation::new(
            OperationId::new(id).unwrap(),
            actor(7, UserRole::Manager),
            kind,
            target,
            AuditSummary::ProviderConfig {
                is_enabled: if credential {
                    Some(matches!(kind, OperationKind::ProviderCredentialCreate))
                } else {
                    Some(
                        matches!(
                            kind,
                            OperationKind::ProviderCreate | OperationKind::ProviderBootstrap
                        ) || id == 50008,
                    )
                },
                channel: if credential {
                    None
                } else {
                    Some(ChannelType::Openai)
                },
                credential_changed: credential || matches!(kind, OperationKind::ProviderBootstrap),
                name_changed: id == 50007,
                config_changed: matches!(
                    kind,
                    OperationKind::ProviderCreate | OperationKind::ProviderBootstrap
                ) || matches!(id, 50006 | 50008),
            },
            100,
            revision,
            OperationLinks::default(),
        )
        .unwrap(),
    )
    .unwrap()
}

fn config() -> ChannelConfig {
    ChannelConfig::Openai(KnownApiRootConfig {
        generation_api_policy: GenerationApiPolicy::initial(ChannelType::Openai),
        base_url_override: Some("https://provider.example.test/v1".into()),
        use_proxy: false,
    })
}

pub(super) fn provider(id: i64) -> NewProvider {
    NewProvider {
        id,
        provider_key: format!("audit-provider-{id}"),
        name: "fixture-name-must-not-enter-audit".into(),
        is_enabled: true,
        created_at: 100,
        updated_at: 100,
        credential_selection_mode: ProviderApiKeyMode::Queue,
        channel_type: ChannelType::Openai,
        config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
        channel_config: config(),
    }
}

fn credential(id: i64, provider_id: i64) -> NewProviderApiKey {
    NewProviderApiKey {
        id,
        provider_id,
        credential_form: ChannelCredentialForm::ApiKey,
        description: Some("fixture-secret-description-must-not-enter-audit".into()),
        key_mask: "sk-t****test".to_string(),
        encrypted_secret: StoredSecretEnvelope::new(vec![1, 2, 3], vec![0; 24], 1, "a".repeat(64)),
        secret_hmac: format!("{id:064x}"),
        is_enabled: true,
        created_at: 100,
        updated_at: 100,
    }
}

fn bootstrap() -> BootstrapProviderInput {
    let key = credential(20002, 10002);
    BootstrapProviderInput {
        provider_id: 10002,
        provider_key: "audit-bootstrap".into(),
        name: "bootstrap name".into(),
        channel_type: ChannelType::Openai,
        channel_config: config(),
        config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
        credential_selection_mode: ProviderApiKeyMode::Queue,
        credential_id: key.id,
        credential_form: key.credential_form,
        credential_description: key.description,
        key_mask: key.key_mask,
        encrypted_secret: key.encrypted_secret,
        secret_hmac: key.secret_hmac,
    }
}

fn draft(enabled: bool) -> ProviderVersionDraft {
    ProviderVersionDraft {
        name: "fixture-name-must-not-enter-audit".into(),
        is_enabled: enabled,
        credential_selection_mode: ProviderApiKeyMode::Queue,
        channel_type: ChannelType::Openai,
        config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
        channel_config: config(),
    }
}

pub(super) async fn fail_audit(db: &TestDatabase, enabled: bool) {
    let sql = match (db.backend(), enabled) {
        (DatabaseBackendKind::Sqlite, true) => {
            "CREATE TRIGGER audit_provider_fault BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'controlled audit append failure'); END;"
        }
        (DatabaseBackendKind::Sqlite, false) => "DROP TRIGGER audit_provider_fault;",
        (DatabaseBackendKind::Postgres, true) => {
            "CREATE FUNCTION audit_provider_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'controlled audit append failure'; END $$; CREATE TRIGGER audit_provider_fault BEFORE INSERT ON operation_audit_stage FOR EACH ROW EXECUTE FUNCTION audit_provider_fault_fn();"
        }
        (DatabaseBackendKind::Postgres, false) => {
            "DROP TRIGGER audit_provider_fault ON operation_audit_stage; DROP FUNCTION audit_provider_fault_fn();"
        }
    };
    db.execute_batch(sql).await.unwrap();
}

pub(super) fn count(db: &TestDatabase, table: &str, filter: &str) -> i64 {
    scalar(
        db,
        &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table} WHERE {filter}"),
    )
}

async fn contract(db: &TestDatabase) {
    current(db).await;
    let root = OperationTarget::Provider { id: 10001 };
    // Evidence cannot be attached to a different actual mutation target.
    assert!(
        ProviderRepository::create_audited(
            db,
            &provider(10001),
            audit(
                50001,
                OperationKind::ProviderCreate,
                OperationTarget::Provider { id: 999 },
                Some(0)
            )
        )
        .await
        .is_err()
    );
    assert_eq!(count(db, "provider", "id=10001"), 0);
    fail_audit(db, true).await;
    assert!(
        ProviderRepository::create_audited(
            db,
            &provider(10001),
            audit(50001, OperationKind::ProviderCreate, root.clone(), Some(0))
        )
        .await
        .is_err()
    );
    assert!(
        ProviderRepository::bootstrap_audited(
            db,
            &bootstrap(),
            audit(
                50002,
                OperationKind::ProviderBootstrap,
                OperationTarget::Provider { id: 10002 },
                Some(0)
            )
        )
        .await
        .is_err()
    );
    for (table, filter) in [
        ("provider", "id IN (10001,10002)"),
        ("provider_version", "provider_id IN (10001,10002)"),
        ("provider_credential", "id=20002"),
        ("operation_audit", "id IN (50001,50002)"),
    ] {
        assert_eq!(
            count(db, table, filter),
            0,
            "{table} must roll back with audit"
        );
    }
    fail_audit(db, false).await;
    ProviderRepository::create_audited(
        db,
        &provider(10001),
        audit(50001, OperationKind::ProviderCreate, root.clone(), Some(0)),
    )
    .await
    .unwrap();
    ProviderRepository::bootstrap_audited(
        db,
        &bootstrap(),
        audit(
            50002,
            OperationKind::ProviderBootstrap,
            OperationTarget::Provider { id: 10002 },
            Some(0),
        ),
    )
    .await
    .unwrap();
    assert_eq!(count(db, "provider_credential", "id=20002"), 1);
    let key_target = OperationTarget::ProviderCredential {
        provider_id: 10001,
        id: 20001,
    };
    fail_audit(db, true).await;
    assert!(
        ProviderApiKeyRepository::insert_audited(
            db,
            &credential(20001, 10001),
            audit(
                50003,
                OperationKind::ProviderCredentialCreate,
                key_target.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert_eq!(count(db, "provider_credential", "id=20001"), 0);
    fail_audit(db, false).await;
    ProviderApiKeyRepository::insert_audited(
        db,
        &credential(20001, 10001),
        audit(
            50003,
            OperationKind::ProviderCredentialCreate,
            key_target.clone(),
            None,
        ),
    )
    .await
    .unwrap();
    let change = UpdateProviderApiKeyMetadata {
        expected_revision: 1,
        description: Some("new secret-bearing description".into()),
        is_enabled: false,
    };
    fail_audit(db, true).await;
    assert!(
        ProviderApiKeyRepository::update_metadata_audited(
            db,
            10001,
            20001,
            &change,
            audit(
                50004,
                OperationKind::ProviderCredentialUpdate,
                key_target.clone(),
                None
            )
        )
        .await
        .is_err()
    );
    assert!(
        ProviderApiKeyRepository::soft_delete_audited(
            db,
            10001,
            20001,
            1,
            audit(
                50005,
                OperationKind::ProviderCredentialDelete,
                key_target.clone(),
                Some(2)
            )
        )
        .await
        .is_err()
    );
    assert!(
        ProviderVersionedRepository::update_provider_audited(
            db,
            10001,
            0,
            11001,
            200,
            draft(false),
            audit(50006, OperationKind::ProviderUpdate, root.clone(), Some(1))
        )
        .await
        .is_err()
    );
    assert!(
        ProviderRepository::delete_with_dependents_audited(
            db,
            10001,
            audit(50009, OperationKind::ProviderDelete, root.clone(), None)
        )
        .await
        .is_err()
    );
    assert!(
        ProviderRepository::get_by_id(db, 10001)
            .await
            .unwrap()
            .is_enabled
    );
    assert!(
        ProviderApiKeyRepository::get_summary_by_id(db, 10001, 20001)
            .await
            .unwrap()
            .is_enabled
    );
    assert_eq!(
        count(
            db,
            "provider_credential",
            "id=20001 AND deleted_at IS NULL AND secret_ciphertext IS NOT NULL"
        ),
        1
    );
    assert_eq!(count(db, "provider_version", "provider_id=10001"), 1);
    assert_eq!(count(db, "operation_audit", "id>=50004"), 0);
    fail_audit(db, false).await;
    ProviderApiKeyRepository::update_metadata_audited(
        db,
        10001,
        20001,
        &change,
        audit(
            50004,
            OperationKind::ProviderCredentialUpdate,
            key_target.clone(),
            None,
        ),
    )
    .await
    .unwrap();
    ProviderVersionedRepository::update_provider_audited(
        db,
        10001,
        0,
        11001,
        200,
        draft(false),
        audit(50006, OperationKind::ProviderUpdate, root.clone(), Some(1)),
    )
    .await
    .unwrap();
    let mut renamed = draft(false);
    renamed.name = "renamed-root-only".into();
    ProviderVersionedRepository::update_provider_audited(
        db,
        10001,
        1,
        11002,
        201,
        renamed.clone(),
        audit(50007, OperationKind::ProviderUpdate, root.clone(), Some(2)),
    )
    .await
    .unwrap();
    assert_eq!(
        ProviderRepository::get_by_id(db, 10001)
            .await
            .unwrap()
            .revision,
        2
    );
    assert_eq!(
        count(db, "provider_version", "provider_id=10001"),
        2,
        "rename-only update appends no config version"
    );
    assert!(
        ProviderVersionedRepository::update_provider_audited(
            db,
            10001,
            1,
            11003,
            202,
            draft(true),
            audit(50008, OperationKind::ProviderUpdate, root.clone(), Some(2))
        )
        .await
        .is_err()
    );
    assert_eq!(
        ProviderVersionedRepository::update_provider_audited(
            db,
            10001,
            2,
            11004,
            202,
            renamed,
            audit(50010, OperationKind::ProviderUpdate, root.clone(), Some(2))
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Noop
    );
    assert_eq!(
        count(db, "operation_audit", "id IN (50008,50010)"),
        0,
        "CAS conflict and NOOP cannot claim COMMITTED"
    );
    ProviderApiKeyRepository::soft_delete_audited(
        db,
        10001,
        20001,
        2,
        audit(
            50005,
            OperationKind::ProviderCredentialDelete,
            key_target,
            None,
        ),
    )
    .await
    .unwrap();
    ProviderRepository::delete_with_dependents_audited(
        db,
        10001,
        audit(50009, OperationKind::ProviderDelete, root, None),
    )
    .await
    .unwrap();
    for id in [50001, 50002, 50003, 50004, 50005, 50006, 50007, 50009] {
        let record = OperationAuditRepository::get(
            db,
            OperationId::new(id).unwrap(),
            OperationReadScope::from_verified_actor(actor(7, UserRole::Manager)),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(record.stages.len(), 1);
        assert_eq!(record.stages[0].phase(), OperationPhase::Committed);
        let payload = serde_json::to_string(&record.operation).unwrap();
        for forbidden in [
            "fixture-name",
            "description",
            "provider.example",
            "balance.example",
            "token=",
            "secret_hmac",
            "ciphertext",
            "sk-t",
        ] {
            assert!(!payload.contains(forbidden), "{forbidden}");
        }
    }
    assert_eq!(count(db, "operation_audit", "id>=50001"), 8);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_provider_and_credentials_commit_with_audit_or_roll_back() {
    let db = TestDatabase::new_sqlite_default("provider-audit.sqlite").await;
    contract(&db).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_operation_audit_test"]
async fn postgres17_provider_and_credentials_commit_with_audit_or_roll_back() {
    let db = TestDatabase::new_postgres(&pg_url()).await;
    contract(&db).await;
}
