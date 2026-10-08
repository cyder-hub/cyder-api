use super::settings::*;
use crate::{
    config::SecretEncryptionConfig,
    service::{
        operation_audit::{OperationAuditService, VerifiedOperationActor},
        secret_encryption::{
            EncryptedSecret, SecretDomain, SecretEncryptionService, prepare_secrets_before_startup,
        },
    },
};
use cyder_database::operations::NotificationSecretField;
use cyder_database::{
    TestDatabase, operations::OperationsRepository, startup::StartupDatabaseConnection,
};
use cyder_domain::{
    credit::AccountCurrency,
    operations::*,
    user::{UserIdentity, UserOperation, UserRole},
};
use std::{sync::Arc, time::Duration};

const KEY_A: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const KEY_B: &str = "101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";
const KEY_C: &str = "202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f";
fn config(current: &str, previous: Option<&str>) -> SecretEncryptionConfig {
    let previous = previous
        .map(|key| format!("previous_encryption_key: '{key}'\n"))
        .unwrap_or_default();
    serde_yaml::from_str(&format!("encryption_key: '{current}'\n{previous}")).unwrap()
}
pub(super) fn actor(role: UserRole, permission: UserOperation) -> VerifiedOperationActor {
    VerifiedOperationActor::from_verified_identity(
        UserIdentity::try_new(7, "operations_operator").unwrap(),
        role,
        permission,
    )
    .unwrap()
}
pub(super) async fn database(name: &str) -> TestDatabase {
    let db = TestDatabase::new_sqlite_default(name).await;
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            db.database_url(),
            Duration::from_secs(5),
            db.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    db
}
pub(super) async fn postgres_database() -> TestDatabase {
    const NAME: &str = "cyder_pre1_operations_notifications_test";
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("dedicated loopback PostgreSQL 17 URL required");
    let address = url
        .strip_prefix("postgres://")
        .or_else(|| url.strip_prefix("postgresql://"))
        .unwrap();
    let (authority, name) = address.split_once('/').unwrap();
    let (credential, host) = authority.rsplit_once('@').unwrap();
    assert!(credential == "postgres" || credential.starts_with("postgres:"));
    assert!(
        host.strip_prefix("127.0.0.1:")
            .and_then(|v| v.parse::<u16>().ok())
            .is_some_and(|v| v > 0)
    );
    assert_eq!(name, NAME);
    TestDatabase::reset_dedicated_postgres17_schema(&url, NAME, "postgres");
    let db = TestDatabase::new_postgres(&url).await;
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            db.database_url(),
            Duration::from_secs(5),
            db.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    db
}
pub(super) fn service(db: &TestDatabase, key: &str) -> OperationsSettingsService {
    OperationsSettingsService::new(
        db.runtime(),
        Arc::new(SecretEncryptionService::from_config(&config(key, None))),
        Arc::new(OperationAuditService::new(db.runtime())),
    )
}
fn input(revision: i64, url: &str) -> NotificationSettingsUpdate {
    serde_json::from_value(serde_json::json!({"expected_revision":revision,"webhook_enabled":true,
        "smtp":{"enabled":true,"host":"127.0.0.1","port":2525,"security":"REQUIRED_STARTTLS","sender":"ops@example.invalid","recipients":["first@example.invalid","second@example.invalid"]},
        "rules":[],"webhook_url":{"action":"REPLACE","value":url},"webhook_signing_key":{"action":"REPLACE","value":"PRIVATE_SIGNING_KEY_012345678901234567890123456789"},
        "smtp_username":{"action":"REPLACE","value":"PRIVATE_SMTP_USER"},"smtp_password":{"action":"REPLACE","value":"PRIVATE_SMTP_PASSWORD"}})).unwrap()
}

#[test]
fn settings_secret_structure_is_closed_and_debug_redacted() {
    let input: NotificationSecretUpdate = serde_json::from_value(
        serde_json::json!({"action":"REPLACE","value":"PRIVATE_SECRET_VALUE"}),
    )
    .unwrap();
    assert!(!format!("{input:?}").contains("PRIVATE_SECRET_VALUE"));
    assert!(
        serde_json::from_value::<NotificationSecretUpdate>(
            serde_json::json!({"action":"KEEP","value":"injected"})
        )
        .is_err()
    );
    assert!(
        validate_secret(
            NotificationSecretField::WebhookUrl,
            "http://unsafe.example/"
        )
        .is_err()
    );
    assert!(
        validate_secret(
            NotificationSecretField::WebhookUrl,
            "https://10.0.0.1/hook?secret=allowed"
        )
        .is_ok()
    );
    assert!(validate_secret(NotificationSecretField::WebhookSigningKey, &"k".repeat(32)).is_ok());
    assert!(validate_secret(NotificationSecretField::WebhookSigningKey, "short").is_err());
    assert!(
        validate_secret(
            NotificationSecretField::SmtpPassword,
            "password\r\ninjection"
        )
        .is_err()
    );
}

#[tokio::test]
async fn saves_are_structural_admin_only_and_secret_views_never_echo_values() {
    let db = database("ops-settings-service.sqlite").await;
    verify_structural_save(&db).await;
}
async fn verify_structural_save(db: &TestDatabase) {
    let service = service(&db, KEY_A);
    let admin = actor(UserRole::Admin, UserOperation::SystemGovernance);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = format!("https://127.0.0.1:{port}/PRIVATE_WEBHOOK_PATH?token=PRIVATE_URL_TOKEN");
    let mut request = input(1, &url);
    request.smtp.as_mut().unwrap().port = port;
    let saved = service.save(&admin, request).await.unwrap();
    assert_eq!(saved.revision.get(), 2);
    let view = serde_json::to_string(&service.get(&admin).await.unwrap()).unwrap();
    for secret in [
        "PRIVATE_WEBHOOK_PATH",
        "PRIVATE_URL_TOKEN",
        "PRIVATE_SIGNING_KEY",
        "PRIVATE_SMTP_USER",
        "PRIVATE_SMTP_PASSWORD",
        "ciphertext",
        "key_fingerprint",
    ] {
        assert!(!view.contains(secret), "{secret} leaked");
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err(),
        "save must not open Webhook or SMTP connections"
    );
    let stored = OperationsRepository::settings(&db.runtime()).await.unwrap();
    for field in NotificationSecretField::ALL {
        let encrypted =
            EncryptedSecret::from_stored_envelope(stored.secrets.get(field).unwrap().clone())
                .unwrap();
        let crypto = SecretEncryptionService::from_config(&config(KEY_A, None));
        assert!(
            crypto
                .decrypt_current(SecretDomain::OperationsNotification(field), &encrypted)
                .is_ok()
        );
        for other in NotificationSecretField::ALL {
            if other != field {
                assert!(
                    crypto
                        .decrypt_current(SecretDomain::OperationsNotification(other), &encrypted)
                        .is_err()
                );
            }
        }
        assert!(
            crypto
                .decrypt_current(SecretDomain::ProviderApiKey(1), &encrypted)
                .is_err()
        );
    }
    let manager = actor(UserRole::Manager, UserOperation::OperationsEventManage);
    assert!(matches!(
        service.get(&manager).await,
        Err(OperationsSettingsError::Forbidden)
    ));
    assert!(matches!(
        service.save(&manager, input(2, &url)).await,
        Err(OperationsSettingsError::Forbidden)
    ));
    let wrong_permission = actor(UserRole::Admin, UserOperation::OperationsRead);
    assert!(matches!(
        service.get(&wrong_permission).await,
        Err(OperationsSettingsError::Forbidden)
    ));
    assert!(matches!(
        service.save(&admin, input(1, &url)).await,
        Err(OperationsSettingsError::Conflict)
    ));
    assert_eq!(
        OperationsRepository::settings(&db.runtime()).await.unwrap(),
        stored
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn startup_rotates_all_notification_fields_without_config_or_outbox_retargeting() {
    let db = database("ops-settings-rotation.sqlite").await;
    verify_startup_rotation(&db).await;
}
async fn verify_startup_rotation(db: &TestDatabase) {
    let service = service(&db, KEY_A);
    let admin = actor(UserRole::Admin, UserOperation::SystemGovernance);
    service
        .save(
            &admin,
            input(1, "https://127.0.0.1:9443/PRIVATE_WEBHOOK?token=private"),
        )
        .await
        .unwrap();
    let before = OperationsRepository::settings(&db.runtime()).await.unwrap();
    let ids = queued_pair(db, chrono::Utc::now().timestamp_millis()).await;
    let jobs_before = [
        OperationsRepository::job(&db.runtime(), ids[0])
            .await
            .unwrap(),
        OperationsRepository::job(&db.runtime(), ids[1])
            .await
            .unwrap(),
    ];
    let queue_before = OperationsRepository::queue(&db.runtime()).await.unwrap();
    let config = config(KEY_B, Some(KEY_A));
    let mut startup = StartupDatabaseConnection::establish_with_id_generator_and_currency(
        db.database_url(),
        Duration::from_secs(5),
        db.runtime().id_generator(),
        AccountCurrency::Usd,
    )
    .unwrap();
    let summary = prepare_secrets_before_startup(&config, &mut startup).unwrap();
    assert_eq!(summary.operations_notifications.rotated, 4);
    assert!(!config.has_previous_encryption_key());
    let after = OperationsRepository::settings(&db.runtime()).await.unwrap();
    assert_eq!(after.settings, before.settings);
    assert_eq!(after.updated_at_ms, before.updated_at_ms);
    assert_ne!(after.secrets, before.secrets);
    for (id, job) in ids.into_iter().zip(jobs_before) {
        assert_eq!(
            OperationsRepository::job(&db.runtime(), id).await.unwrap(),
            job
        );
    }
    assert_eq!(
        OperationsRepository::queue(&db.runtime()).await.unwrap(),
        queue_before
    );
    let crypto = SecretEncryptionService::from_config(&config);
    for field in NotificationSecretField::ALL {
        let encrypted =
            EncryptedSecret::from_stored_envelope(after.secrets.get(field).unwrap().clone())
                .unwrap();
        assert!(
            crypto
                .decrypt_current(SecretDomain::OperationsNotification(field), &encrypted)
                .is_ok()
        );
        assert!(
            SecretEncryptionService::from_config(&super::tests::config(KEY_A, None))
                .decrypt_current(SecretDomain::OperationsNotification(field), &encrypted)
                .is_err()
        );
    }
    assert_eq!(
        prepare_secrets_before_startup(&config, &mut startup)
            .unwrap()
            .operations_notifications
            .current,
        4
    );
    drop(startup);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn startup_wrong_key_fails_safely_and_retains_previous_key_and_ciphertext() {
    let db = database("ops-settings-wrong-key.sqlite").await;
    verify_wrong_key(&db).await;
}
async fn verify_wrong_key(db: &TestDatabase) {
    let service = service(&db, KEY_A);
    let admin = actor(UserRole::Admin, UserOperation::SystemGovernance);
    service
        .save(&admin, input(1, "https://127.0.0.1:9443/PRIVATE_WEBHOOK"))
        .await
        .unwrap();
    let before = OperationsRepository::settings(&db.runtime()).await.unwrap();
    let config = config(KEY_B, Some(KEY_C));
    let mut startup = StartupDatabaseConnection::establish_with_id_generator_and_currency(
        db.database_url(),
        Duration::from_secs(5),
        db.runtime().id_generator(),
        AccountCurrency::Usd,
    )
    .unwrap();
    let error = prepare_secrets_before_startup(&config, &mut startup).unwrap_err();
    let text = format!("{error:?}");
    assert!(text.contains("unknown_key"));
    for secret in [
        "PRIVATE_WEBHOOK",
        "PRIVATE_SMTP",
        "PRIVATE_SIGNING",
        KEY_A,
        KEY_B,
        KEY_C,
    ] {
        assert!(!text.contains(secret));
    }
    assert!(config.has_previous_encryption_key());
    assert_eq!(
        OperationsRepository::settings(&db.runtime()).await.unwrap(),
        before
    );
    drop(startup);
    db.runtime().close_and_drain().await;
}

fn operation_event(id: i64, now: i64) -> OperationsEvent {
    OperationsEvent::active(
        EventId::new(id).unwrap(),
        EventKey {
            rule: RuleKind::UpstreamAvailability,
            scope: EventScope::Service {
                provider_id: 1,
                channel_api: cyder_domain::channel::ChannelApiId::ChatCompletions,
                operation: cyder_domain::enums::RequestOperation::Conversation,
                response_mode: cyder_domain::enums::ActualResponseMode::NonStreaming,
            },
        },
        EventEvidence {
            affected_count: 3,
            window_start_ms: now,
            window_end_ms: now,
            sample_requests: vec![],
        },
        false,
        now,
    )
    .unwrap()
}
async fn queued_pair(db: &TestDatabase, now: i64) -> Vec<NotificationId> {
    let settings = OperationsRepository::settings(&db.runtime()).await.unwrap();
    let event = operation_event(10000, now);
    let mut requests = Vec::new();
    for (index, destination) in settings
        .settings
        .destinations()
        .unwrap()
        .into_iter()
        .enumerate()
        .take(2)
    {
        requests.push(cyder_database::operations::NotificationRequest {
            id: NotificationId::new(20000 + index as i64).unwrap(),
            key: NotificationDedupKey {
                subject: NotificationSubject::Event {
                    id: event.id(),
                    version: event.version(),
                },
                phase: NotificationPhase::First,
                destination,
                settings_revision: settings.settings.revision,
                sequence: NotificationSequence::new(1).unwrap(),
            },
        });
    }
    let ids = requests.iter().map(|r| r.id).collect();
    OperationsRepository::apply_event(&db.runtime(), event, None, requests, None, now)
        .await
        .unwrap();
    ids
}

#[tokio::test]
async fn settings_service_supersedes_unsent_and_preserves_owned_inflight_revision() {
    let db = database("ops-settings-outbox.sqlite").await;
    verify_settings_outbox(&db).await;
}
async fn verify_settings_outbox(db: &TestDatabase) {
    let service = service(&db, KEY_A);
    let admin = actor(UserRole::Admin, UserOperation::SystemGovernance);
    service
        .save(
            &admin,
            input(1, "https://127.0.0.1:9443/old-private-target"),
        )
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let ids = queued_pair(&db, now).await;
    let claim = OperationsRepository::claim(&db.runtime(), AttemptId::new(30000).unwrap(), now)
        .await
        .unwrap()
        .unwrap();
    let mut replacement = input(2, "https://127.0.0.1:9443/new-private-target");
    replacement.webhook_signing_key = NotificationSecretUpdate::Keep {};
    replacement.smtp_username = NotificationSecretUpdate::Keep {};
    replacement.smtp_password = NotificationSecretUpdate::Keep {};
    let saved = service.save(&admin, replacement).await.unwrap();
    assert_eq!(saved.revision.get(), 3);
    assert_eq!(claim.settings.settings.revision.get(), 2);
    assert_eq!(
        OperationsRepository::job(&db.runtime(), ids[1])
            .await
            .unwrap()
            .state(),
        DeliveryState::Superseded
    );
    assert_eq!(
        OperationsRepository::job(&db.runtime(), claim.job.id())
            .await
            .unwrap()
            .state(),
        DeliveryState::Dispatching
    );
    OperationsRepository::finish(
        &db.runtime(),
        claim.job.id(),
        claim.attempt_id,
        DeliveryOutcome::Accepted,
        chrono::Utc::now().timestamp_millis(),
        0,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        OperationsRepository::job(&db.runtime(), claim.job.id())
            .await
            .unwrap()
            .key()
            .settings_revision
            .get(),
        2
    );
    let mut clear = input(3, "https://127.0.0.1:9443/unused");
    clear.webhook_enabled = false;
    clear.smtp = None;
    clear.webhook_url = NotificationSecretUpdate::Clear {};
    clear.webhook_signing_key = NotificationSecretUpdate::Clear {};
    clear.smtp_username = NotificationSecretUpdate::Clear {};
    clear.smtp_password = NotificationSecretUpdate::Clear {};
    let cleared = service.save(&admin, clear).await.unwrap();
    assert!(!cleared.webhook.endpoint_configured);
    assert!(cleared.smtp.is_none());
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn startup_field_swap_failure_rolls_back_other_secret_domains_and_keeps_old_key() {
    let db = database("ops-settings-global-rollback.sqlite").await;
    verify_startup_rollback(&db).await;
}
async fn verify_startup_rollback(db: &TestDatabase) {
    use cyder_database::{
        api_key::ApiKeyIssuance,
        startup::with_startup_secret_transaction,
        user::{CreateUserKeyInput, UserKeyRepository},
        user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
    };
    let service = service(&db, KEY_A);
    let admin = actor(UserRole::Admin, UserOperation::SystemGovernance);
    service
        .save(&admin, input(1, "https://127.0.0.1:9443/PRIVATE_WEBHOOK"))
        .await
        .unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let user=UserAuthRepository::create_user(&db.runtime(),CreateAuthenticatedUserInput {username:"ops_rotation_user".into(),nickname:"ops_rotation_user".into(),currency:AccountCurrency::Usd,opening_balance:cyder_domain::credit::ManagerAmountMicros::try_new(0).unwrap(),password_verifier:"$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),credential_epoch:uuid::Uuid::new_v4().to_string(),now_ms:now,now_sec:now/1000}).await.unwrap();
    let encrypted = SecretEncryptionService::from_config(&config(KEY_A, None))
        .encrypt_current(
            SecretDomain::DownstreamApiKey(40000),
            &crate::service::secret_encryption::SensitiveSecret::new(
                "sk-PRIVATE_DOWNSTREAM_SECRET".into(),
            ),
        )
        .unwrap();
    UserKeyRepository::issue(
        &db.runtime(),
        CreateUserKeyInput {
            user_id: user.user_id,
            name: "ops_rotation_key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: now,
        },
        &ApiKeyIssuance::new(
            40000,
            "sk-PRIVATE_DOWNSTREAM_SECRET",
            Some(encrypted.to_stored_envelope()),
        ),
    )
    .await
    .unwrap();
    let mut startup = StartupDatabaseConnection::establish_with_id_generator_and_currency(
        db.database_url(),
        Duration::from_secs(5),
        db.runtime().id_generator(),
        AccountCurrency::Usd,
    )
    .unwrap();
    with_startup_secret_transaction::<_, cyder_database::error::PersistenceError>(
        &mut startup,
        |transaction| {
            let stored = transaction.load_notification_secrets()?;
            let mut swapped = stored.secrets.clone();
            std::mem::swap(&mut swapped.webhook_url, &mut swapped.webhook_signing_key);
            assert_eq!(
                transaction.rotate_notification_secrets(&stored, &swapped)?,
                1
            );
            Ok(())
        },
    )
    .unwrap();
    let before = OperationsRepository::settings(&db.runtime()).await.unwrap();
    let config = config(KEY_B, Some(KEY_A));
    let error = prepare_secrets_before_startup(&config, &mut startup).unwrap_err();
    assert!(format!("{error}").contains("decrypt_failed"));
    assert!(config.has_previous_encryption_key());
    assert_eq!(
        OperationsRepository::settings(&db.runtime()).await.unwrap(),
        before
    );
    with_startup_secret_transaction::<_, cyder_database::error::PersistenceError>(
        &mut startup,
        |transaction| {
            let fields = transaction.load_downstream_secrets()?;
            let key = fields.into_iter().find(|key| key.id == 40000).unwrap();
            let cyder_database::StoredSecretEnvelopeState::Complete(envelope) = key.secret else {
                panic!("complete downstream envelope")
            };
            assert_eq!(
                envelope,
                encrypted.to_stored_envelope(),
                "earlier domain rotation must roll back with notification failure"
            );
            Ok(())
        },
    )
    .unwrap();
    drop(startup);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_settings_structural_save_and_secret_redaction() {
    verify_structural_save(&postgres_database().await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_settings_rotation_preserves_config_and_outbox() {
    verify_startup_rotation(&postgres_database().await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_settings_wrong_key_retains_ciphertext_and_previous_key() {
    verify_wrong_key(&postgres_database().await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_settings_supersedes_pending_and_preserves_inflight_revision() {
    verify_settings_outbox(&postgres_database().await).await;
}
#[tokio::test]
#[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
async fn postgres17_settings_field_swap_rolls_back_all_secret_domains() {
    verify_startup_rollback(&postgres_database().await).await;
}
