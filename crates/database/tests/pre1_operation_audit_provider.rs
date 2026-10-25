use super::*;
use cyder_database::{StoredSecretEnvelope, provider::*};
use cyder_domain::{
    channel::{
        CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelCredentialForm, ChannelType,
        GenerationApiPolicy, KnownApiRootConfig,
    },
    enums::ProviderApiKeyMode,
    provider::ProviderVersionDraft,
};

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
            "CREATE TRIGGER audit_provider_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'controlled audit append failure'); END;"
        }
        (DatabaseBackendKind::Sqlite, false) => "DROP TRIGGER audit_provider_fault;",
        (DatabaseBackendKind::Postgres, true) => {
            "CREATE FUNCTION audit_provider_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'controlled audit append failure'; END $$; CREATE TRIGGER audit_provider_fault BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION audit_provider_fault_fn();"
        }
        (DatabaseBackendKind::Postgres, false) => {
            "DROP TRIGGER audit_provider_fault ON operation_audit; DROP FUNCTION audit_provider_fault_fn();"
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
    fail_audit(db, true).await;
    ProviderRepository::create(db, &provider(10001))
        .await
        .unwrap();
    ProviderRepository::bootstrap(db, &bootstrap())
        .await
        .unwrap();
    assert_eq!(count(db, "provider", "id IN (10001,10002)"), 2);
    assert_eq!(
        count(db, "provider_version", "provider_id IN (10001,10002)"),
        2
    );
    assert_eq!(count(db, "provider_credential", "id=20002"), 1);
    ProviderApiKeyRepository::insert(db, &credential(20001, 10001))
        .await
        .unwrap();
    let change = UpdateProviderApiKeyMetadata {
        expected_revision: 1,
        description: Some("new secret-bearing description".into()),
        is_enabled: false,
    };
    let updated = ProviderApiKeyRepository::update_metadata(db, 10001, 20001, &change)
        .await
        .unwrap();
    assert_eq!(updated.revision, 2);
    assert!(!updated.is_enabled);
    assert!(
        ProviderApiKeyRepository::update_metadata(db, 10002, 20001, &change)
            .await
            .is_err()
    );
    assert!(
        ProviderApiKeyRepository::update_metadata(db, 10001, 20001, &change)
            .await
            .is_err()
    );
    assert_eq!(
        count(
            db,
            "provider_credential",
            "id=20001 AND deleted_at IS NULL AND secret_ciphertext IS NOT NULL"
        ),
        1
    );
    ProviderVersionedRepository::update_provider(db, 10001, 0, 11001, 200, draft(false))
        .await
        .unwrap();
    let mut renamed = draft(false);
    renamed.name = "renamed-root-only".into();
    ProviderVersionedRepository::update_provider(db, 10001, 1, 11002, 201, renamed.clone())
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
        "rename keeps the current config version"
    );
    assert!(
        ProviderVersionedRepository::update_provider(db, 10001, 1, 11003, 202, draft(true))
            .await
            .is_err()
    );
    assert_eq!(
        ProviderVersionedRepository::update_provider(db, 10001, 2, 11004, 202, renamed)
            .await
            .unwrap(),
        VersionedWriteOutcome::Noop
    );
    ProviderApiKeyRepository::soft_delete(db, 10001, 20001, 2)
        .await
        .unwrap();
    assert_eq!(
        count(
            db,
            "provider_credential",
            "id=20001 AND deleted_at IS NOT NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_hmac IS NULL"
        ),
        1
    );
    ProviderRepository::delete_with_dependents(db, 10001)
        .await
        .unwrap();
    assert_eq!(
        count(db, "provider", "id=10001 AND deleted_at IS NOT NULL"),
        1
    );
    assert_eq!(count(db, "operation_audit", "1=1"), 0);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_provider_and_credentials_commit_with_logging_unavailable() {
    let db = TestDatabase::new_sqlite_source16_default("provider-audit.sqlite").await;
    contract(&db).await;
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_provider_and_credentials_commit_with_logging_unavailable() {
    let db = TestDatabase::new_postgres_source16(&pg_url()).await;
    contract(&db).await;
}
