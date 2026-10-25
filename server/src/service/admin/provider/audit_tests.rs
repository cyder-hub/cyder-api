use super::*;
use crate::service::app_state::create_test_app_state;
use cyder_database::{
    TestDatabase, startup::StartupDatabaseConnection, user_auth::AuthRequestContext,
};
use cyder_domain::{
    channel::{GenerationApiPolicy, KnownApiRootConfig},
    user::{UserOperation, UserRole, Username},
};
use diesel::{QueryableByName, sql_types::BigInt};

#[derive(QueryableByName)]
struct AuditId {
    #[diesel(sql_type = BigInt)]
    id: i64,
}

#[tokio::test]
async fn cancelled_provider_response_preserves_commit_and_cache_with_logging_unavailable() {
    let database = TestDatabase::new_sqlite_default("provider-audit-cancellation.sqlite").await;
    let url = database.database_url().to_owned();
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            &url,
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    let state = create_test_app_state(database).await;
    cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().batch_execute("CREATE TRIGGER phase3_provider_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;").unwrap();
    let actor = VerifiedOperationActor::from_authorized_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: UserRole::Manager,
            session_id: 1,

            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        UserOperation::ProviderManagement,
    )
    .unwrap();
    let service = Arc::clone(&state.admin().provider);
    let gate = service.mutation_runner().pause_before_effects_for_test();
    let response = tokio::spawn(async move {
        service
            .create_provider_audited(
                &actor,
                ProviderUpsertInput {
                    name: "cancelled provider response".into(),
                    key: "audit-cancellation".into(),
                    is_enabled: true,
                    credential_selection_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
                    channel_type: ChannelType::Openai,
                    channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                        generation_api_policy: GenerationApiPolicy::initial(ChannelType::Openai),
                        base_url_override: None,
                        use_proxy: false,
                    }),
                },
            )
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_reached(),
    )
    .await
    .unwrap();
    let provider = ProviderRepository::get_by_key(state.database(), "audit-cancellation")
        .await
        .unwrap()
        .unwrap();
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_completed(),
    )
    .await
    .unwrap();
    let mut conn = cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap();
    assert!(
        conn.load::<AuditId>("SELECT id FROM operation_audit")
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        state
            .catalog()
            .get_provider_by_id(provider.id)
            .await
            .unwrap()
            .unwrap()
            .id,
        provider.id
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn credential_sync_failure_retains_the_saved_key_and_closed_committed_receipt() {
    let database = TestDatabase::new_sqlite_default("provider-credential-audit-sync.sqlite").await;
    let url = database.database_url().to_owned();
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            &url,
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    let state = create_test_app_state(database).await;
    cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().batch_execute("CREATE TRIGGER phase3_provider_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic log failure'); END;").unwrap();
    let actor = VerifiedOperationActor::from_authorized_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: UserRole::Manager,
            session_id: 1,

            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        UserOperation::ProviderManagement,
    )
    .unwrap();
    let provider_id = state.database().id_generator().generate_id();
    let provider = ProviderRepository::create(
        state.database(),
        &cyder_database::provider::NewProvider {
            id: provider_id,
            provider_key: "credential-sync-fixture".into(),
            name: "Credential sync fixture".into(),
            is_enabled: true,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
            credential_selection_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        },
    )
    .await
    .unwrap()
    .provider;
    state
        .catalog()
        .set_provider_api_keys_invalidation_hook(Arc::new(|_| {
            Box::pin(async {
                Err(crate::service::app_state::AppStoreError::CacheError(
                    "controlled key snapshot sync failure".into(),
                ))
            })
        }))
        .await;
    let error = state
        .admin()
        .provider
        .create_provider_credential_audited(
            &actor,
            provider.id,
            CreateProviderCredentialInput {
                api_key: "sk-credential-sync-fixture-private".into(),
                description: Some("private description".into()),
            },
        )
        .await
        .unwrap_err();
    let receipt = match error {
        ProviderAdminError::RuntimeSync { receipt } => receipt,
        other => panic!("{other}"),
    };
    assert_eq!(receipt.resource_kind, "provider_credential");
    assert_eq!(receipt.revision, Some(1));
    assert!(
        ProviderApiKeyRepository::get_summary_by_id(
            state.database(),
            provider.id,
            receipt.resource_id
        )
        .await
        .is_ok()
    );
    assert!(
        state
            .catalog()
            .get_provider_api_keys(provider.id)
            .await
            .is_err(),
        "failed snapshot stays closed"
    );
    let mut conn = cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap();
    assert!(
        conn.load::<AuditId>("SELECT id FROM operation_audit")
            .unwrap()
            .is_empty()
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn phase3_credential_noop_cas_and_secret_release_do_not_depend_on_logging() {
    use axum::{body::to_bytes, response::IntoResponse};
    use cyder_database::provider::{
        NewProvider, NewProviderCredential, ProviderCredentialRepository,
    };
    let db = TestDatabase::new_sqlite_phase1_for_test(
        "phase1-credential-service.sqlite",
        1_700_000_000_000,
    )
    .await;
    let url = db.database_url().to_owned();
    let config: crate::config::SecretEncryptionConfig = serde_yaml::from_str(
        "encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
    )
    .unwrap();
    let state = crate::service::bootstrap::TestAppStateBuilder::new(db)
        .secret_encryption_config(config)
        .build()
        .await;
    let provider_id = state.database().id_generator().generate_id();
    ProviderRepository::create(
        state.database(),
        &NewProvider {
            id: provider_id,
            provider_key: "phase1-service".into(),
            name: "Service".into(),
            is_enabled: true,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        },
    )
    .await
    .unwrap();
    let id = state.database().id_generator().generate_id();
    let secret = SensitiveSecret::new("phase1-service-private-credential".into());
    let initial = ProviderCredentialRepository::create(
        state.database(),
        &NewProviderCredential {
            id,
            provider_id,
            credential_form: ChannelCredentialForm::ApiKey,
            description: Some("original".into()),
            key_mask: cyder_domain::credential_mask::provider_credential_mask(secret.expose()),
            encrypted_secret: state
                .secret_encryption()
                .encrypt_current(SecretDomain::ProviderApiKey(id), &secret)
                .unwrap()
                .to_stored_envelope(),
            secret_hmac: state
                .secret_encryption()
                .provider_secret_fingerprint(provider_id, &secret)
                .unwrap()
                .as_str()
                .into(),
            is_enabled: true,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        },
    )
    .await
    .unwrap();
    let context = AuthRequestContext {
        user_id: 7,
        username: Username::parse("operator").unwrap(),
        nickname: String::new(),
        role: UserRole::Manager,
        session_id: 1,
        credential_epoch: uuid::Uuid::new_v4().to_string(),
    };
    let actor = VerifiedOperationActor::from_authorized_context(
        &context,
        UserOperation::ProviderManagement,
    )
    .unwrap();
    let mut inspection =
        cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap();
    inspection.batch_execute("CREATE TRIGGER phase1_noop_audit_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic audit unavailable'); END;").unwrap();
    let invalidations = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = Arc::clone(&invalidations);
    state
        .catalog()
        .set_provider_api_keys_invalidation_hook(Arc::new(move |_| {
            observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async {
                Err(crate::service::app_state::AppStoreError::CacheError(
                    "no-op must not invalidate".into(),
                ))
            })
        }))
        .await;
    let unchanged = state
        .admin()
        .provider
        .update_provider_credential_audited(
            &actor,
            provider_id,
            id,
            UpdateProviderCredentialInput {
                expected_revision: 1,
                description: initial.description.clone(),
                is_enabled: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(unchanged, initial);
    assert_eq!(invalidations.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(
        inspection
            .load::<AuditId>("SELECT id FROM operation_audit")
            .unwrap()
            .is_empty()
    );
    inspection
        .batch_execute("DROP TRIGGER phase1_noop_audit_fault;")
        .unwrap();
    assert!(matches!(
        state
            .admin()
            .provider
            .update_provider_credential_audited(
                &actor,
                provider_id,
                id,
                UpdateProviderCredentialInput {
                    expected_revision: 2,
                    description: None,
                    is_enabled: false
                }
            )
            .await,
        Err(ProviderAdminError::CredentialRevisionConflict {
            expected_revision: 2,
            actual_revision: 1,
            ..
        })
    ));
    assert_eq!(
        ProviderCredentialRepository::get(state.database(), provider_id, id)
            .await
            .unwrap(),
        initial
    );
    inspection.batch_execute("CREATE TRIGGER phase1_sensitive_audit_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic read log unavailable'); END;").unwrap();
    let value = state
        .admin()
        .provider
        .reveal_provider_credential(provider_id, id)
        .await
        .unwrap();
    assert_eq!(value.summary, initial);
    assert!(
        state
            .admin()
            .provider
            .reveal_provider_credential(provider_id + 1, id)
            .await
            .is_err()
    );
    let response = crate::utils::HttpResult::new(value).into_response();
    let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(
        String::from_utf8(bytes.to_vec())
            .unwrap()
            .contains(secret.expose())
    );
    assert!(!body.to_string().contains("secret_ciphertext"));
    assert!(!body.to_string().contains("secret_hmac"));
    inspection
        .batch_execute("DROP TRIGGER phase1_sensitive_audit_fault;")
        .unwrap();
    let left = UpdateProviderCredentialInput {
        expected_revision: 1,
        description: Some("left".into()),
        is_enabled: false,
    };
    let right = UpdateProviderCredentialInput {
        expected_revision: 1,
        description: Some("right".into()),
        is_enabled: true,
    };
    let (left_result, right_result) = tokio::join!(
        state
            .admin()
            .provider
            .update_provider_credential_audited(&actor, provider_id, id, left),
        state
            .admin()
            .provider
            .update_provider_credential_audited(&actor, provider_id, id, right),
    );
    let committed = |result: &Result<ProviderCredentialSummary, ProviderAdminError>| matches!(result, Err(ProviderAdminError::RuntimeSync { receipt }) if receipt.resource_kind == "provider_credential" && receipt.revision == Some(2));
    assert_eq!(
        usize::from(committed(&left_result)) + usize::from(committed(&right_result)),
        1
    );
    let conflicted = |result: &Result<ProviderCredentialSummary, ProviderAdminError>| {
        matches!(
            result,
            Err(ProviderAdminError::CredentialRevisionConflict {
                expected_revision: 1,
                actual_revision: 2,
                ..
            })
        )
    };
    assert_eq!(
        usize::from(conflicted(&left_result)) + usize::from(conflicted(&right_result)),
        1
    );
    let changed = ProviderCredentialRepository::get(state.database(), provider_id, id)
        .await
        .unwrap();
    assert_eq!(changed.revision, 2);
    assert_eq!(changed.key_mask, initial.key_mask);
    assert_eq!(changed.created_at, initial.created_at);
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn provider_write_requires_its_granted_permission_before_any_effect() {
    let database = TestDatabase::new_sqlite_default("provider-unauthorized.sqlite").await;
    let state = create_test_app_state(database).await;
    let context = AuthRequestContext {
        user_id: 7,
        username: Username::parse("operator").unwrap(),
        nickname: String::new(),
        role: UserRole::Manager,
        session_id: 1,
        credential_epoch: uuid::Uuid::new_v4().to_string(),
    };
    let actor =
        VerifiedOperationActor::from_authorized_context(&context, UserOperation::PricingManagement)
            .unwrap();
    let result = state
        .admin()
        .provider
        .create_provider_audited(
            &actor,
            ProviderUpsertInput {
                name: "Rejected".into(),
                key: "must-not-exist".into(),
                is_enabled: true,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openai,
                channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
            },
        )
        .await;
    assert!(matches!(result, Err(ProviderAdminError::PermissionDenied)));
    assert!(
        ProviderRepository::get_by_key(state.database(), "must-not-exist")
            .await
            .unwrap()
            .is_none()
    );
    state.shutdown_persistence().await;
}
