#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;

use cyder_database::{
    StoredProviderSecretEnvelope, StoredProviderSecretEnvelopeState, StoredSecretEnvelope,
    TestDatabase,
    error::PersistenceError,
    provider::{
        NewProvider, NewProviderCredential, ProviderCredentialRepository as Credentials,
        ProviderCredentialRepositoryError, ProviderRepository, UpdateProviderCredentialMetadata,
    },
    runtime::DatabaseBackendKind,
    startup::{ProviderSecretRotation, StartupDatabaseConnection, with_startup_secret_transaction},
};
use cyder_domain::{
    channel::{CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelType, KnownApiRootConfig},
    credit::AccountCurrency,
    enums::ProviderApiKeyMode,
};

const NOW: i64 = 1_700_000_000_000;

async fn seed(db: &TestDatabase) -> (i64, i64) {
    let runtime = db.runtime();
    let provider_id = runtime.id_generator().generate_id();
    let id = runtime.id_generator().generate_id();
    ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: provider_id,
            provider_key: "credential-test".into(),
            name: "Credential test".into(),
            is_enabled: true,
            created_at: NOW,
            updated_at: NOW,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        },
    )
    .await
    .unwrap();
    let sql = format!(
        "INSERT INTO provider_credential(id,provider_id,description,key_mask,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form,revision) VALUES({id},{provider_id},'original','legacy****mask',X'010203',X'040506',1,'synthetic-old-fingerprint','synthetic-old-hmac',TRUE,{NOW},{NOW},'API_KEY',5)"
    );
    let sql = if db.backend() == DatabaseBackendKind::Postgres {
        sql.replace("X'", "'\\x")
    } else {
        sql
    };
    db.execute_batch(sql).await.unwrap();
    (provider_id, id)
}

fn startup(db: &TestDatabase) -> StartupDatabaseConnection {
    StartupDatabaseConnection::establish_with_id_generator_and_currency(
        db.database_url(),
        std::time::Duration::from_secs(5),
        db.runtime().id_generator().as_ref(),
        AccountCurrency::Usd,
    )
    .unwrap()
}

fn scanned(db: &TestDatabase, id: i64) -> (i64, StoredProviderSecretEnvelope) {
    with_startup_secret_transaction::<_, PersistenceError>(&mut startup(db), |store| {
        let row = store
            .load_provider_secrets()?
            .into_iter()
            .find(|row| row.id == id)
            .unwrap();
        let StoredProviderSecretEnvelopeState::Complete(secret) = row.secret else {
            panic!("synthetic credential must be complete")
        };
        Ok((row.revision, secret))
    })
    .unwrap()
}

fn replacement() -> StoredProviderSecretEnvelope {
    StoredProviderSecretEnvelope::new(
        StoredSecretEnvelope::new(
            vec![7, 8, 9],
            vec![10, 11, 12],
            2,
            "synthetic-new-fingerprint".into(),
        ),
        "synthetic-new-hmac".into(),
    )
}

fn rotate(
    db: &TestDatabase,
    provider_id: i64,
    id: i64,
    revision: i64,
    expected: StoredProviderSecretEnvelope,
) -> usize {
    with_startup_secret_transaction::<_, PersistenceError>(&mut startup(db), |store| {
        Ok(store.rotate_provider_secret(ProviderSecretRotation {
            id,
            provider_id,
            expected_revision: revision,
            expected,
            replacement: replacement(),
        })?)
    })
    .unwrap()
}

fn metadata(db: &TestDatabase, id: i64) -> Vec<String> {
    fixture::rows(
        db,
        &format!(
            "SELECT CAST(revision AS TEXT)||'|'||key_mask||'|'||COALESCE(description,'')||'|'||CAST(created_at AS TEXT)||'|'||CAST(updated_at AS TEXT) AS value FROM provider_credential WHERE id={id}"
        ),
    )
}

async fn rewrap_preserves_business_state_and_checks_every_old_secret_field(db: TestDatabase) {
    let (provider_id, id) = seed(&db).await;
    let (revision, original) = scanned(&db, id);
    assert_eq!(revision, 5);
    let before = metadata(&db, id);
    for field in 0..5 {
        let secret = original.secret();
        let wrong = StoredProviderSecretEnvelope::new(
            StoredSecretEnvelope::new(
                if field == 0 {
                    vec![99]
                } else {
                    secret.ciphertext().to_vec()
                },
                if field == 1 {
                    vec![99]
                } else {
                    secret.nonce().to_vec()
                },
                if field == 2 {
                    99
                } else {
                    secret.format_version()
                },
                if field == 3 {
                    "wrong-fingerprint".into()
                } else {
                    secret.key_fingerprint().into()
                },
            ),
            if field == 4 {
                "wrong-hmac".into()
            } else {
                original.hmac().into()
            },
        );
        assert_eq!(rotate(&db, provider_id, id, revision, wrong), 0);
        assert_eq!(scanned(&db, id), (revision, original.clone()));
    }
    assert_eq!(
        rotate(&db, provider_id, id, revision - 1, original.clone()),
        0
    );
    assert_eq!(
        rotate(&db, provider_id + 1, id, revision, original.clone()),
        0
    );
    assert_eq!(rotate(&db, provider_id, id, revision, original.clone()), 1);
    assert_eq!(metadata(&db, id), before);
    assert_eq!(scanned(&db, id), (revision, replacement()));
    assert_eq!(rotate(&db, provider_id, id, revision, original), 0);
    db.runtime().close_and_drain().await;
}

async fn rewrap_cannot_overwrite_metadata_or_restore_deleted_secret(db: TestDatabase) {
    let (provider_id, id) = seed(&db).await;
    let (revision, original) = scanned(&db, id);
    db.execute_batch(format!("UPDATE provider_credential SET revision=revision+1,description='concurrent edit',is_enabled=FALSE,updated_at=updated_at+1 WHERE id={id}")).await.unwrap();
    let after_edit = metadata(&db, id);
    assert_eq!(rotate(&db, provider_id, id, revision, original.clone()), 0);
    assert_eq!(metadata(&db, id), after_edit);
    assert_eq!(scanned(&db, id), (revision + 1, original.clone()));
    db.execute_batch(format!("UPDATE provider_credential SET revision=revision+1,deleted_at=updated_at+1,updated_at=updated_at+1,is_enabled=FALSE,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL WHERE id={id}")).await.unwrap();
    let after_delete = metadata(&db, id);
    assert_eq!(rotate(&db, provider_id, id, revision + 1, original), 0);
    assert_eq!(metadata(&db, id), after_delete);
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT key_mask AS value FROM provider_credential WHERE id={id} AND deleted_at IS NOT NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL"
            )
        ),
        ["legacy****mask"]
    );
    let ids = with_startup_secret_transaction::<_, PersistenceError>(&mut startup(&db), |store| {
        Ok(store
            .load_provider_secrets()?
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>())
    })
    .unwrap();
    assert!(!ids.contains(&id));
    db.runtime().close_and_drain().await;
}

async fn credential_repository_cas_and_historical_mask(db: TestDatabase) {
    let (provider_id, id) = seed(&db).await;
    let runtime = db.runtime();
    let before = Credentials::get(&runtime, provider_id, id).await.unwrap();
    let (_, original_secret) = scanned(&db, id);
    let dto = serde_json::to_value(&before).unwrap();
    assert_eq!(dto["key_mask"], "legacy****mask");
    assert_eq!(dto["revision"], 5);
    for field in [
        "key_prefix",
        "key_last4",
        "secret_hmac",
        "secret_ciphertext",
        "secret_nonce",
        "secret_format_version",
        "secret_key_fingerprint",
    ] {
        assert!(dto.get(field).is_none());
    }
    let noop = UpdateProviderCredentialMetadata {
        expected_revision: 5,
        description: before.description.clone(),
        is_enabled: true,
    };
    assert_eq!(
        Credentials::update(&runtime, provider_id, id, &noop)
            .await
            .unwrap(),
        before
    );
    let a = UpdateProviderCredentialMetadata {
        expected_revision: 5,
        description: Some("edit A".into()),
        is_enabled: false,
    };
    let b = UpdateProviderCredentialMetadata {
        expected_revision: 5,
        description: Some("edit B".into()),
        is_enabled: true,
    };
    let (left, right) = tokio::join!(
        Credentials::update(&runtime, provider_id, id, &a),
        Credentials::update(&runtime, provider_id, id, &b)
    );
    assert_eq!(
        usize::from(left.is_ok()) + usize::from(right.is_ok()),
        1,
        "{left:?}; {right:?}"
    );
    let loser = if left.is_ok() {
        right.unwrap_err()
    } else {
        left.unwrap_err()
    };
    assert!(matches!(
        loser,
        ProviderCredentialRepositoryError::RevisionConflict {
            expected_revision: 5,
            actual_revision: 6,
            ..
        }
    ));
    let current = Credentials::get(&runtime, provider_id, id).await.unwrap();
    assert_eq!(current.revision, 6);
    assert_eq!(current.key_mask, before.key_mask);
    assert_eq!(current.created_at, before.created_at);
    assert!(current.updated_at > before.updated_at);
    assert_eq!(scanned(&db, id), (6, original_secret.clone()));
    assert!(matches!(
        Credentials::delete(&runtime, provider_id, id, 5).await,
        Err(ProviderCredentialRepositoryError::RevisionConflict {
            actual_revision: 6,
            ..
        })
    ));
    let deleted = Credentials::delete(&runtime, provider_id, id, 6)
        .await
        .unwrap();
    assert_eq!(deleted.revision, 7);
    assert_eq!(deleted.key_mask, before.key_mask);
    assert_eq!(deleted.created_at, before.created_at);
    assert!(!deleted.is_enabled);
    assert_eq!(
        Credentials::get_historical(&runtime, provider_id, id)
            .await
            .unwrap(),
        deleted
    );
    assert!(Credentials::get(&runtime, provider_id, id).await.is_err());
    assert!(
        Credentials::get_historical(&runtime, provider_id + 1, id)
            .await
            .is_err()
    );
    assert!(matches!(
        Credentials::delete(&runtime, provider_id, id, 6).await,
        Err(ProviderCredentialRepositoryError::RevisionConflict {
            actual_revision: 7,
            ..
        })
    ));
    assert!(
        Credentials::delete(&runtime, provider_id, id, 7)
            .await
            .is_err()
    );
    assert!(
        Credentials::update(
            &runtime,
            provider_id,
            id,
            &UpdateProviderCredentialMetadata {
                expected_revision: 7,
                description: None,
                is_enabled: true
            }
        )
        .await
        .is_err()
    );
    assert!(
        Credentials::list(&runtime, provider_id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT key_mask AS value FROM provider_credential WHERE id={id} AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL"
            )
        ),
        ["legacy****mask"]
    );
    let new_id = runtime.id_generator().generate_id();
    let input = NewProviderCredential {
        id: new_id,
        provider_id,
        credential_form: before.credential_form,
        description: Some("replacement".into()),
        key_mask: cyder_domain::credential_mask::provider_credential_mask("xy"),
        encrypted_secret: original_secret.secret().clone(),
        secret_hmac: original_secret.hmac().into(),
        is_enabled: true,
        created_at: NOW + 1,
        updated_at: NOW + 1,
    };
    let created = Credentials::create(&runtime, &input).await.unwrap();
    assert_eq!(created.id, new_id);
    assert_eq!(created.revision, 1);
    assert_eq!(created.key_mask, "x****");
    assert_eq!(
        Credentials::get_historical(&runtime, provider_id, id)
            .await
            .unwrap(),
        deleted
    );
    assert_eq!(
        Credentials::list(&runtime, provider_id).await.unwrap(),
        [created]
    );
    assert!(Credentials::create(&runtime, &input).await.is_err());
    let duplicate_secret = NewProviderCredential {
        id: runtime.id_generator().generate_id(),
        ..input.clone()
    };
    let independent = Credentials::create(&runtime, &duplicate_secret)
        .await
        .unwrap();
    assert_ne!(
        independent.id, new_id,
        "distinct credential roots may share a secret fingerprint"
    );
    assert_eq!(independent.revision, 1);
    let invalid_form = NewProviderCredential {
        credential_form: cyder_domain::channel::ChannelCredentialForm::VertexServiceAccount,
        id: runtime.id_generator().generate_id(),
        secret_hmac: "another synthetic hmac".into(),
        ..duplicate_secret
    };
    assert!(Credentials::create(&runtime, &invalid_form).await.is_err());
    runtime.close_and_drain().await;
}

async fn credential_repository_noop_and_overflow(db: TestDatabase) {
    let (provider_id, id) = seed(&db).await;
    let runtime = db.runtime();
    db.execute_batch(format!(
        "UPDATE provider_credential SET revision={} WHERE id={id}",
        i64::MAX
    ))
    .await
    .unwrap();
    let before = Credentials::get(&runtime, provider_id, id).await.unwrap();
    let noop = UpdateProviderCredentialMetadata {
        expected_revision: i64::MAX,
        description: before.description.clone(),
        is_enabled: before.is_enabled,
    };
    assert_eq!(
        Credentials::update(&runtime, provider_id, id, &noop)
            .await
            .unwrap(),
        before
    );
    let changed = UpdateProviderCredentialMetadata {
        description: None,
        ..noop
    };
    assert!(matches!(
        Credentials::update(&runtime, provider_id, id, &changed).await,
        Err(ProviderCredentialRepositoryError::Contract(
            cyder_domain::provider::ProviderContractError::Overflow
        ))
    ));
    assert!(matches!(
        Credentials::delete(&runtime, provider_id, id, i64::MAX).await,
        Err(ProviderCredentialRepositoryError::Contract(
            cyder_domain::provider::ProviderContractError::Overflow
        ))
    ));
    assert_eq!(
        Credentials::get(&runtime, provider_id, id).await.unwrap(),
        before
    );
    runtime.close_and_drain().await;
}

async fn credential_repository_audit_is_atomic(db: TestDatabase) {
    use cyder_database::operation_audit::DatabaseMutationAudit;
    use cyder_domain::operation_audit::*;
    let (provider_id, id) = seed(&db).await;
    let runtime = db.runtime();
    let audit = |operation_id: i64,
                 kind: OperationKind,
                 credential_id: i64,
                 revision: i64,
                 is_enabled: bool| {
        DatabaseMutationAudit::new(
            AuditedOperation::new(
                OperationId::new(operation_id).unwrap(),
                OperationActor::from_verified_identity(
                    cyder_domain::user::UserIdentity::try_new(91, "synthetic_manager").unwrap(),
                    cyder_domain::user::UserRole::Manager,
                )
                .unwrap(),
                kind,
                OperationTarget::ProviderCredential {
                    provider_id,
                    id: credential_id,
                },
                AuditSummary::ProviderConfig {
                    is_enabled: Some(is_enabled),
                    channel: None,
                    credential_changed: true,
                    name_changed: false,
                    config_changed: false,
                },
                NOW + 1,
                Some(revision),
                OperationLinks::default(),
            )
            .unwrap(),
        )
        .unwrap()
    };
    let before = Credentials::get(&runtime, provider_id, id).await.unwrap();
    let (_, secret) = scanned(&db, id);
    let new_id = runtime.id_generator().generate_id();
    let input = NewProviderCredential {
        id: new_id,
        provider_id,
        credential_form: before.credential_form,
        description: None,
        key_mask: "new-****mask".into(),
        encrypted_secret: secret.secret().clone(),
        secret_hmac: "synthetic-new-row-hmac".into(),
        is_enabled: true,
        created_at: NOW,
        updated_at: NOW,
    };
    let update = UpdateProviderCredentialMetadata {
        expected_revision: 5,
        description: Some("audited change".into()),
        is_enabled: false,
    };
    let fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER phase1_credential_audit_fault BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'synthetic audit failure'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION phase1_credential_audit_fault_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic audit failure'; END $$; CREATE TRIGGER phase1_credential_audit_fault BEFORE INSERT ON operation_audit_stage FOR EACH ROW EXECUTE FUNCTION phase1_credential_audit_fault_fn();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    assert!(
        Credentials::create_audited(
            &runtime,
            &input,
            audit(
                4101,
                OperationKind::ProviderCredentialCreate,
                new_id,
                1,
                true
            )
        )
        .await
        .is_err()
    );
    assert!(
        Credentials::get_historical(&runtime, provider_id, new_id)
            .await
            .is_err()
    );
    assert!(
        Credentials::update_audited(
            &runtime,
            provider_id,
            id,
            &update,
            audit(4102, OperationKind::ProviderCredentialUpdate, id, 6, false)
        )
        .await
        .is_err()
    );
    assert_eq!(
        Credentials::get(&runtime, provider_id, id).await.unwrap(),
        before
    );
    assert!(
        Credentials::delete_audited(
            &runtime,
            provider_id,
            id,
            5,
            audit(4103, OperationKind::ProviderCredentialDelete, id, 6, false)
        )
        .await
        .is_err()
    );
    assert_eq!(
        Credentials::get(&runtime, provider_id, id).await.unwrap(),
        before
    );
    let noop = UpdateProviderCredentialMetadata {
        expected_revision: 5,
        description: before.description.clone(),
        is_enabled: true,
    };
    assert_eq!(
        Credentials::update_audited(
            &runtime,
            provider_id,
            id,
            &noop,
            audit(4104, OperationKind::ProviderCredentialUpdate, id, 5, true)
        )
        .await
        .unwrap(),
        before
    );
    assert!(fixture::rows(&db, "SELECT CAST(id AS TEXT) AS value FROM operation_audit").is_empty());
    db.execute_batch(match db.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER phase1_credential_audit_fault;",
        DatabaseBackendKind::Postgres => "DROP TRIGGER phase1_credential_audit_fault ON operation_audit_stage; DROP FUNCTION phase1_credential_audit_fault_fn();",
    }).await.unwrap();
    assert_eq!(scanned(&db, id), (5, secret.clone()));
    assert!(
        Credentials::update_audited(
            &runtime,
            provider_id,
            id,
            &update,
            audit(4105, OperationKind::ProviderCredentialUpdate, id, 6, true)
        )
        .await
        .is_err(),
        "summary must describe the actual enabled state"
    );
    assert!(
        Credentials::update_audited(
            &runtime,
            provider_id,
            id,
            &update,
            audit(4106, OperationKind::ProviderCredentialUpdate, id, 5, false)
        )
        .await
        .is_err(),
        "audit must bind the new actual revision"
    );
    assert_eq!(
        Credentials::get(&runtime, provider_id, id).await.unwrap(),
        before
    );
    let created = Credentials::create_audited(
        &runtime,
        &input,
        audit(
            4107,
            OperationKind::ProviderCredentialCreate,
            new_id,
            1,
            true,
        ),
    )
    .await
    .unwrap();
    assert_eq!(created.revision, 1);
    let updated = Credentials::update_audited(
        &runtime,
        provider_id,
        id,
        &update,
        audit(4108, OperationKind::ProviderCredentialUpdate, id, 6, false),
    )
    .await
    .unwrap();
    assert_eq!(updated.revision, 6);
    let deleted = Credentials::delete_audited(
        &runtime,
        provider_id,
        id,
        6,
        audit(4109, OperationKind::ProviderCredentialDelete, id, 7, false),
    )
    .await
    .unwrap();
    assert_eq!(deleted.revision, 7);
    let audits = fixture::rows(
        &db,
        "SELECT root_payload AS value FROM operation_audit ORDER BY id",
    );
    assert_eq!(audits.len(), 3);
    for payload in audits {
        for secret_field in [
            "secret_hmac",
            "secret_ciphertext",
            "key_prefix",
            "key_last4",
            "synthetic-old-hmac",
            "synthetic-new-row-hmac",
        ] {
            assert!(!payload.contains(secret_field));
        }
    }
    runtime.close_and_drain().await;
}

async fn provider_parent_delete_is_checked_and_preserves_credential_history(db: TestDatabase) {
    let (provider_id, id) = seed(&db).await;
    let runtime = db.runtime();
    let first = Credentials::get(&runtime, provider_id, id).await.unwrap();
    let (_, secret) = scanned(&db, id);
    let second_id = runtime.id_generator().generate_id();
    let second = Credentials::create(
        &runtime,
        &NewProviderCredential {
            id: second_id,
            provider_id,
            credential_form: first.credential_form,
            description: None,
            key_mask: "short****mask".into(),
            encrypted_secret: secret.secret().clone(),
            secret_hmac: "second-parent-synthetic-hmac".into(),
            is_enabled: false,
            created_at: NOW,
            updated_at: NOW,
        },
    )
    .await
    .unwrap();
    db.execute_batch(format!(
        "UPDATE provider_credential SET revision={} WHERE id={second_id}",
        i64::MAX
    ))
    .await
    .unwrap();
    assert!(
        ProviderRepository::delete_with_dependents(&runtime, provider_id)
            .await
            .is_err()
    );
    assert!(
        ProviderRepository::get_by_id(&runtime, provider_id)
            .await
            .is_ok()
    );
    assert_eq!(
        Credentials::get(&runtime, provider_id, id).await.unwrap(),
        first
    );
    assert_eq!(scanned(&db, id), (first.revision, secret));
    assert_eq!(
        Credentials::get(&runtime, provider_id, second_id)
            .await
            .unwrap()
            .revision,
        i64::MAX
    );
    db.execute_batch(format!(
        "UPDATE provider_credential SET revision=1 WHERE id={second_id}"
    ))
    .await
    .unwrap();
    assert_eq!(
        ProviderRepository::delete_with_dependents(&runtime, provider_id)
            .await
            .unwrap()
            .updated,
        1
    );
    let deleted = Credentials::get_historical(&runtime, provider_id, id)
        .await
        .unwrap();
    assert_eq!(deleted.key_mask, first.key_mask);
    assert_eq!(deleted.created_at, first.created_at);
    assert_eq!(deleted.revision, first.revision + 1);
    let second_deleted = Credentials::get_historical(&runtime, provider_id, second_id)
        .await
        .unwrap();
    assert_eq!(second_deleted.key_mask, second.key_mask);
    assert_eq!(second_deleted.revision, 2);
    assert_eq!(fixture::rows(&db, &format!("SELECT CAST(id AS TEXT) AS value FROM provider_credential WHERE provider_id={provider_id} AND deleted_at IS NOT NULL AND is_enabled=FALSE AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND secret_hmac IS NULL ORDER BY id")).len(), 2);
    assert_eq!(
        ProviderRepository::delete_with_dependents(&runtime, provider_id)
            .await
            .unwrap()
            .updated,
        0
    );
    assert_eq!(
        Credentials::get_historical(&runtime, provider_id, id)
            .await
            .unwrap(),
        deleted
    );
    runtime.close_and_drain().await;
}

async fn credential_bootstrap_and_selection_read_the_same_current_metadata(db: TestDatabase) {
    use cyder_database::provider::{BootstrapProviderInput, ProviderApiKeyRepository as Keys};
    let runtime = db.runtime();
    let provider_id = runtime.id_generator().generate_id();
    let id = runtime.id_generator().generate_id();
    let result = ProviderRepository::bootstrap(
        &runtime,
        &BootstrapProviderInput {
            provider_id,
            provider_key: "short-bootstrap".into(),
            name: "Short Bootstrap".into(),
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
            credential_form: cyder_domain::channel::ChannelCredentialForm::ApiKey,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            credential_id: id,
            credential_description: Some("label".into()),
            key_mask: cyder_domain::credential_mask::provider_credential_mask("xy"),
            encrypted_secret: replacement().secret().clone(),
            secret_hmac: "bootstrap-synthetic-hmac".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(result.created_credential.key_mask, "x****");
    assert_eq!(result.created_credential.revision, 1);
    assert_eq!(
        Keys::get_summary_by_id(&runtime, provider_id, id)
            .await
            .unwrap(),
        result.created_credential
    );
    assert_eq!(
        Keys::list_summaries_by_provider_id(&runtime, provider_id)
            .await
            .unwrap(),
        [result.created_credential.clone()]
    );
    assert_eq!(
        Keys::list_all_summaries(&runtime).await.unwrap(),
        [result.created_credential.clone()]
    );
    let selection = Keys::list_selections_by_provider_id(&runtime, provider_id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(selection.key_mask, result.created_credential.key_mask);
    assert_eq!(selection.revision, 1);
    assert_eq!(selection.description, result.created_credential.description);
    assert_eq!(selection.created_at, result.created_credential.created_at);
    assert_eq!(selection.updated_at, result.created_credential.updated_at);
    let stored = Keys::get_stored_by_id(&runtime, provider_id, id)
        .await
        .unwrap();
    assert_eq!(stored.key_mask, selection.key_mask);
    assert_eq!(stored.revision, selection.revision);
    assert!(!format!("{stored:?}").contains("bootstrap-synthetic-hmac"));
    let disabled = Keys::update_metadata(
        &runtime,
        provider_id,
        id,
        &cyder_database::provider::UpdateProviderApiKeyMetadata {
            expected_revision: 1,
            description: Some("edited".into()),
            is_enabled: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(disabled.key_mask, result.created_credential.key_mask);
    assert_eq!(disabled.revision, 2);
    assert!(
        Keys::list_selections_by_provider_id(&runtime, provider_id)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        Keys::soft_delete(&runtime, provider_id, id, 1)
            .await
            .is_err()
    );
    Keys::soft_delete(&runtime, provider_id, id, 2)
        .await
        .unwrap();
    assert_eq!(
        Keys::get_historical_summary_by_id(&runtime, provider_id, id)
            .await
            .unwrap()
            .key_mask,
        "x****"
    );
    runtime.close_and_drain().await;
}

macro_rules! paired {
    ($sqlite:ident, $postgres:ident, $case:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $case(
                TestDatabase::new_sqlite_phase1_for_test(
                    concat!(stringify!($sqlite), ".sqlite"),
                    NOW,
                )
                .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $postgres() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            $case(TestDatabase::new_postgres_phase1_for_test(&url, NOW).await).await;
        }
    };
}
paired!(
    sqlite_credential_rewrap_conditions,
    postgres17_credential_rewrap_conditions,
    rewrap_preserves_business_state_and_checks_every_old_secret_field
);
paired!(
    sqlite_credential_rewrap_lifecycle,
    postgres17_credential_rewrap_lifecycle,
    rewrap_cannot_overwrite_metadata_or_restore_deleted_secret
);

paired!(
    sqlite_credential_repository_cas,
    postgres17_credential_repository_cas,
    credential_repository_cas_and_historical_mask
);
paired!(
    sqlite_credential_repository_overflow,
    postgres17_credential_repository_overflow,
    credential_repository_noop_and_overflow
);

paired!(
    sqlite_credential_repository_audit,
    postgres17_credential_repository_audit,
    credential_repository_audit_is_atomic
);

paired!(
    sqlite_credential_parent_delete,
    postgres17_credential_parent_delete,
    provider_parent_delete_is_checked_and_preserves_credential_history
);
paired!(
    sqlite_credential_bootstrap_selection,
    postgres17_credential_bootstrap_selection,
    credential_bootstrap_and_selection_read_the_same_current_metadata
);
