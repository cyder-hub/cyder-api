use super::*;

use cyder_database::api_key::{ApiKeyIssuance, CreateApiKeyPayload};
use cyder_database::manager_auth::{ManagerCredential, NewManagerCredential};
use cyder_database::provider::{
    NewProvider, NewProviderApiKey, ProviderApiKeyRepository, StoredProviderApiKey,
};
use cyder_database::{TestDatabase, runtime::DatabaseRuntime};
use cyder_domain::auth::MANAGER_ID;
use cyder_domain::channel::{
    CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelCredentialForm, ChannelType,
    KnownApiRootConfig,
};
use cyder_domain::enums::{Action, ProviderApiKeyMode};
use cyder_domain::provider::Provider;
use std::env;

#[path = "../../../../crates/database/tests/fixtures/user_login_baseline/mod.rs"]
mod user_login_fixture;

use cyder_database::CandidateFailure;
use cyder_domain::credit::AccountCurrency;

const KEY_A: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const KEY_B: &str = "101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";
const KEY_C: &str = "202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f";
const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_SMOKE_DATABASE: &str = "cyder_schema_test";

async fn sensitive_content_database(name: &str) -> TestDatabase {
    let database = TestDatabase::new_sqlite_default(name).await;
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    database
}
async fn sensitive_content_user(database: &TestDatabase, username: &str) -> i64 {
    cyder_database::user_auth::UserAuthRepository::create_user(&database.runtime(), cyder_database::user_auth::CreateAuthenticatedUserInput {
        username: username.into(), nickname: username.into(), currency: AccountCurrency::Usd,
        opening_balance: cyder_domain::credit::ManagerAmountMicros::try_new(0).unwrap(),
        password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
        credential_epoch: uuid::Uuid::new_v4().to_string(), now_ms: 1_800_000_000_000,
    }).await.unwrap().user_id
}
async fn sensitive_content_save(
    database: &TestDatabase,
    user_id: i64,
    key: &str,
    payload: String,
) -> cyder_database::sensitive_content::StoredSensitivePolicy {
    let encrypted = service_for_key(key)
        .encrypt_current(
            SecretDomain::UserSensitiveContentPolicy {
                user_id,
                policy_revision: 1,
                payload_format_version: 1,
            },
            &SensitiveSecret::new(payload),
        )
        .unwrap();
    cyder_database::sensitive_content::SensitivePolicyRepository::compare_and_swap(
        &database.runtime(),
        cyder_database::sensitive_content::SensitivePolicyWrite {
            user_id,
            expected_revision: 0,
            payload_format_version: 1,
            secret: encrypted.to_stored_envelope(),
            now_ms: 1_800_000_000_000,
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn sensitive_content_startup_rotates_disabled_policies_without_changing_targets_or_revision()
{
    use cyder_database::sensitive_content::SensitivePolicyRepository;
    use cyder_domain::sensitive_content::{
        ExactRuleDraft, PolicyDraft, Replacement, RuleAction, SensitivePolicy,
    };
    let database = sensitive_content_database("sensitive-rotation.sqlite").await;
    let first = sensitive_content_user(&database, "first_policy_user").await;
    let second = sensitive_content_user(&database, "second_policy_user").await;
    let (policy, _) = SensitivePolicy::from_draft(PolicyDraft {
        exact_rules: vec![ExactRuleDraft {
            id: None,
            enabled: false,
            action: RuleAction::Replace,
            original: "synthetic-private-word".into(),
            replacement: Replacement::default(),
        }],
        ..PolicyDraft::default()
    })
    .unwrap();
    assert!(!policy.is_enabled());
    let before = sensitive_content_save(
        &database,
        first,
        KEY_B,
        serde_json::to_string(&policy).unwrap(),
    )
    .await;
    sensitive_content_save(
        &database,
        second,
        KEY_A,
        serde_json::to_string(&SensitivePolicy::empty()).unwrap(),
    )
    .await;
    let config = rotation_config(DownstreamSecretMode::OneTime);
    let mut connection = StartupDatabaseConnection::establish_with_id_generator_and_currency(
        database.database_url(),
        std::time::Duration::from_secs(5),
        database.runtime().id_generator().as_ref(),
        AccountCurrency::Usd,
    )
    .unwrap();
    let summary = prepare_secrets_before_startup(&config, &mut connection).unwrap();
    assert_eq!(summary.sensitive_content.rotated, 1);
    assert_eq!(summary.sensitive_content.current, 1);
    assert_eq!(summary.sensitive_content.unavailable_preserved, 0);
    assert!(!config.has_previous_encryption_key());
    let after = SensitivePolicyRepository::load(&database.runtime(), first)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(after.secret.nonce(), before.secret.nonce());
    assert_eq!(after.policy_revision, before.policy_revision);
    assert_eq!(after.created_at, before.created_at);
    assert_eq!(after.updated_at, before.updated_at);
    let plain = service_for_key(KEY_A)
        .decrypt_current(
            SecretDomain::UserSensitiveContentPolicy {
                user_id: first,
                policy_revision: 1,
                payload_format_version: 1,
            },
            &EncryptedSecret::from_stored_envelope(after.secret).unwrap(),
        )
        .unwrap();
    let decoded = SensitivePolicy::decode(plain.expose().as_bytes()).unwrap();
    assert_eq!(decoded, policy);
    assert_eq!(
        decoded.exact_rules()[0].final_target,
        policy.exact_rules()[0].final_target
    );
    let again = prepare_secrets_before_startup(&config, &mut connection).unwrap();
    assert_eq!(again.sensitive_content.current, 2);
    assert_eq!(again.sensitive_content.rotated, 0);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sensitive_content_bad_ciphertext_or_invalid_policy_aborts_all_rotations() {
    use cyder_database::sensitive_content::{SensitivePolicyRepository, SensitivePolicyWrite};
    use cyder_domain::sensitive_content::SensitivePolicy;
    for bad_cipher in [true, false] {
        let database =
            sensitive_content_database(&format!("sensitive-bad-{bad_cipher}.sqlite")).await;
        let first = sensitive_content_user(&database, "valid_policy_user").await;
        let second = sensitive_content_user(&database, "bad_policy_user").await;
        let before = sensitive_content_save(
            &database,
            first,
            KEY_B,
            serde_json::to_string(&SensitivePolicy::empty()).unwrap(),
        )
        .await;
        if bad_cipher {
            SensitivePolicyRepository::compare_and_swap(
                &database.runtime(),
                SensitivePolicyWrite {
                    user_id: second,
                    expected_revision: 0,
                    payload_format_version: 1,
                    secret: StoredSecretEnvelope::new(
                        vec![0; 32],
                        vec![0; 24],
                        1,
                        service_for_key(KEY_A)
                            .current_fingerprint()
                            .unwrap()
                            .as_str()
                            .into(),
                    ),
                    now_ms: 1_800_000_000_000,
                },
            )
            .await
            .unwrap();
        } else {
            sensitive_content_save(
                &database,
                second,
                KEY_A,
                "invalid-policy-synthetic-secret".into(),
            )
            .await;
        }
        let config = rotation_config(DownstreamSecretMode::OneTime);
        let mut connection = StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .unwrap();
        let error = prepare_secrets_before_startup(&config, &mut connection).unwrap_err();
        assert!(matches!(
            error,
            SecretPreparationError::SensitivePolicy { .. }
        ));
        assert!(!format!("{error:?} {error}").contains("invalid-policy-synthetic-secret"));
        assert!(config.has_previous_encryption_key());
        assert_eq!(
            SensitivePolicyRepository::load(&database.runtime(), first)
                .await
                .unwrap()
                .unwrap(),
            before
        );
        database.runtime().close_and_drain().await;
    }
}

fn rotation_config(mode: DownstreamSecretMode) -> SecretEncryptionConfig {
    serde_yaml::from_str(&format!(
        "downstream_mode: {}\nencryption_key: '{KEY_A}'\nprevious_encryption_key: '{KEY_B}'\n",
        match mode {
            DownstreamSecretMode::OneTime => "one_time",
            DownstreamSecretMode::Recoverable => "recoverable",
        }
    ))
    .expect("rotation config should parse")
}

fn service_for_key(key: &str) -> SecretEncryptionService {
    let config: SecretEncryptionConfig = serde_yaml::from_str(&format!(
        "downstream_mode: one_time\nencryption_key: '{key}'\n"
    ))
    .expect("single key config should parse");
    SecretEncryptionService::from_config(&config)
}

fn user_totp_config(current: &str, previous: Option<&str>) -> SecretEncryptionConfig {
    let previous = previous
        .map(|key| format!("previous_encryption_key: '{key}'\n"))
        .unwrap_or_default();
    serde_yaml::from_str(&format!("encryption_key: '{current}'\n{previous}")).unwrap()
}

fn prepare_user_totp(
    context: &TestDatabase,
    config: &SecretEncryptionConfig,
) -> ManagerTotpPreparationSummary {
    prepare_user_totp_before_startup(config, &mut user_totp_startup(context)).unwrap()
}

fn user_totp_startup(context: &TestDatabase) -> StartupDatabaseConnection {
    StartupDatabaseConnection::establish_user_login_candidate_for_test(context.database_url())
        .unwrap()
}

fn loaded_user_totp(context: &TestDatabase) -> StoredUserTotpSecret {
    with_startup_secret_transaction::<_, ()>(&mut user_totp_startup(context), |store| {
        Ok(store.load_user_totp_secret()?.unwrap())
    })
    .unwrap()
}

async fn assert_user_totp_legacy_rebinding_and_key_rotation(context: &TestDatabase) {
    user_login_fixture::install(context, user_login_fixture::Case::retained()).await;
    assert!(
        context
            .apply_candidate_user_login(
                AccountCurrency::Usd,
                1_800_000_000_000,
                CandidateFailure::None
            )
            .unwrap()
    );
    let legacy = loaded_user_totp(context);
    assert_eq!(legacy.binding_version, "LEGACY_MANAGER_V1");
    assert_eq!(legacy.last_accepted_step, 123456);
    let before = user_login_fixture::source_graph(context);
    assert_eq!(
        prepare_user_totp(context, &user_totp_config(KEY_C, None)).failure,
        Some(ManagerTotpPreparationFailure::UnknownKey)
    );
    assert_eq!(user_login_fixture::source_graph(context), before);

    let first = prepare_user_totp(context, &user_totp_config(KEY_B, Some(KEY_A)));
    assert_eq!(first.state, ManagerTotpPreparationState::Rotated);
    let rebound = loaded_user_totp(context);
    assert_eq!(rebound.binding_version, "USER_V1");
    assert_eq!(rebound.last_accepted_step, legacy.last_accepted_step);
    assert_eq!(rebound.enabled_at, legacy.enabled_at);
    let StoredSecretEnvelopeState::Complete(rebound_stored) = rebound.secret else {
        panic!("complete User envelope");
    };
    let rebound_encrypted = EncryptedSecret::from_stored_envelope(rebound_stored.clone()).unwrap();
    assert_eq!(
        service_for_key(KEY_B)
            .decrypt_current(SecretDomain::UserTotp(rebound.user_id), &rebound_encrypted)
            .unwrap()
            .expose(),
        "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"
    );
    assert!(matches!(
        service_for_key(KEY_B).decrypt_current(
            SecretDomain::UserTotp(rebound.user_id + 1),
            &rebound_encrypted
        ),
        Err(SecretEncryptionError::DecryptFailed)
    ));
    assert!(matches!(
        service_for_key(KEY_B)
            .decrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &rebound_encrypted),
        Err(SecretEncryptionError::DecryptFailed)
    ));
    let rebound_snapshot = user_login_fixture::source_graph(context);
    assert_eq!(
        prepare_user_totp(context, &user_totp_config(KEY_B, None)).state,
        ManagerTotpPreparationState::Current
    );
    assert_eq!(user_login_fixture::source_graph(context), rebound_snapshot);
    let stale_cas =
        with_startup_secret_transaction::<_, ()>(&mut user_totp_startup(context), |store| {
            let StoredSecretEnvelopeState::Complete(expected) = legacy.secret else {
                panic!("legacy complete");
            };
            Ok(store.rotate_user_totp_secret(UserTotpSecretRotation {
                user_id: legacy.user_id,
                expected_binding_version: "LEGACY_MANAGER_V1".into(),
                expected: expected.clone(),
                expected_last_accepted_step: legacy.last_accepted_step,
                expected_enabled_at: legacy.enabled_at,
                replacement: expected,
            })?)
        })
        .unwrap();
    assert_eq!(stale_cas, 0);
    assert_eq!(
        prepare_user_totp(context, &user_totp_config(KEY_C, Some(KEY_B))).state,
        ManagerTotpPreparationState::Rotated
    );
    let rotated = loaded_user_totp(context);
    let StoredSecretEnvelopeState::Complete(rotated_stored) = rotated.secret else {
        panic!("rotated complete");
    };
    assert_eq!(
        service_for_key(KEY_C)
            .decrypt_current(
                SecretDomain::UserTotp(rotated.user_id),
                &EncryptedSecret::from_stored_envelope(rotated_stored).unwrap()
            )
            .unwrap()
            .expose(),
        "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP"
    );
    assert_eq!(
        prepare_user_totp(context, &user_totp_config(KEY_C, None)).state,
        ManagerTotpPreparationState::Current
    );
    let current = loaded_user_totp(context);
    let StoredSecretEnvelopeState::Complete(expected) = current.secret else {
        panic!("current envelope");
    };
    let mut invalid_ciphertext = expected.ciphertext().to_vec();
    invalid_ciphertext[0] ^= 1;
    let corrupted = StoredSecretEnvelope::new(
        invalid_ciphertext,
        expected.nonce().to_vec(),
        expected.format_version(),
        expected.key_fingerprint().to_owned(),
    );
    let changed =
        with_startup_secret_transaction::<_, ()>(&mut user_totp_startup(context), |store| {
            Ok(store.rotate_user_totp_secret(UserTotpSecretRotation {
                user_id: current.user_id,
                expected_binding_version: current.binding_version.clone(),
                expected,
                expected_last_accepted_step: current.last_accepted_step,
                expected_enabled_at: current.enabled_at,
                replacement: corrupted,
            })?)
        })
        .unwrap();
    assert_eq!(changed, 1);
    let broken_snapshot = user_login_fixture::source_graph(context);
    let failure = prepare_user_totp(context, &user_totp_config(KEY_C, None));
    assert_eq!(
        failure.state,
        ManagerTotpPreparationState::UnavailablePreserved
    );
    assert_eq!(
        failure.failure,
        Some(ManagerTotpPreparationFailure::DecryptFailed)
    );
    assert_eq!(user_login_fixture::source_graph(context), broken_snapshot);
    assert_eq!(loaded_user_totp(context).binding_version, "USER_V1");
    context.runtime().close_and_drain().await;
}

async fn assert_formal_startup_prepares_user_totp_in_combined_transaction(context: &TestDatabase) {
    user_login_fixture::install(
        context,
        user_login_fixture::Case {
            with_users: false,
            initialized: true,
            totp: user_login_fixture::TotpCase::Enabled,
            admin_name_collision: false,
        },
    )
    .await;
    let mut startup = StartupDatabaseConnection::establish_with_id_generator_and_currency(
        context.database_url(),
        std::time::Duration::from_secs(5),
        context.runtime().id_generator().as_ref(),
        AccountCurrency::Usd,
    )
    .unwrap();
    assert_eq!(
        loaded_user_totp(context).binding_version,
        "LEGACY_MANAGER_V1"
    );
    let config = user_totp_config(KEY_B, Some(KEY_A));
    let prepared = prepare_secrets_before_startup(&config, &mut startup).unwrap();
    assert_eq!(
        prepared.manager_totp.state,
        ManagerTotpPreparationState::Rotated
    );
    assert!(config.previous_encryption_key().is_none());
    let rebound = loaded_user_totp(context);
    assert_eq!(rebound.binding_version, "USER_V1");
    assert_eq!(rebound.last_accepted_step, 123456);
    let after = user_login_fixture::source_graph(context);
    assert_eq!(
        prepare_secrets_before_startup(&config, &mut startup)
            .unwrap()
            .manager_totp
            .state,
        ManagerTotpPreparationState::Current
    );
    assert_eq!(user_login_fixture::source_graph(context), after);
    context.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_formal_startup_prepares_user_totp_in_combined_transaction() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-totp-formal-startup.sqlite").await;
    assert_formal_startup_prepares_user_totp_in_combined_transaction(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_formal_startup_prepares_user_totp_in_combined_transaction() {
    let url = user_login_fixture::foundation::accounting::dedicated_postgres_url(
        user_login_fixture::POSTGRES_DATABASE,
    );
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        user_login_fixture::POSTGRES_DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_formal_startup_prepares_user_totp_in_combined_transaction(&database).await;
}

#[tokio::test]
async fn sqlite_user_totp_rebinds_legacy_and_rotates_keys_without_losing_step() {
    let database = TestDatabase::new_sqlite_source16_default("user-totp-startup.sqlite").await;
    assert_user_totp_legacy_rebinding_and_key_rotation(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_user_totp_rebinds_legacy_and_rotates_keys_without_losing_step() {
    let url = user_login_fixture::foundation::accounting::dedicated_postgres_url(
        user_login_fixture::POSTGRES_DATABASE,
    );
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        user_login_fixture::POSTGRES_DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_user_totp_legacy_rebinding_and_key_rotation(&database).await;
}

fn prepare_with_context(
    context: &TestDatabase,
    config: &SecretEncryptionConfig,
) -> Result<SecretPreparationSummary, SecretPreparationError> {
    let mut startup = context.startup_connection();
    prepare_empty_provider_fixture(config, &mut startup)
}

fn downstream_cas_update_count(
    context: &TestDatabase,
    id: i64,
    expected: StoredSecretEnvelope,
    replacement: StoredSecretEnvelope,
) -> usize {
    let mut startup = context.startup_connection();
    match with_startup_secret_transaction::<usize, ()>(&mut startup, |store| {
        Ok(store.rotate_downstream_secret(DownstreamSecretRotation {
            id,
            expected,
            replacement,
        })?)
    }) {
        Ok(updated) => updated,
        Err(StartupSecretTransactionError::Persistence(error)) => {
            panic!("CAS fixture should execute: {error:?}")
        }
        Err(StartupSecretTransactionError::Operation(())) => unreachable!(),
    }
}

async fn create_test_api_key(database: &DatabaseRuntime, name: &str) -> i64 {
    let secret = format!(
        "cyder-startup-fixture-{}",
        crate::service::id_generator::generate_id()
    );
    let issuance = ApiKeyIssuance::new(crate::service::id_generator::generate_id(), &secret, None);
    cyder_database::api_key::ApiKeyRepository::create_issued(
        database,
        &CreateApiKeyPayload {
            name: name.to_string(),
            description: None,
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
        },
        &issuance,
        chrono_tz::UTC,
    )
    .await
    .expect("test api key should create")
    .id
}

async fn store_encrypted_secret(database: &DatabaseRuntime, id: i64, encrypted: &EncryptedSecret) {
    let issuance = ApiKeyIssuance::new(
        database.id_generator().generate_id(),
        &format!("cyder-startup-rotated-{id}"),
        Some(encrypted.to_stored_envelope()),
    );
    cyder_database::api_key::ApiKeyRepository::rotate_issued(database, id, &issuance)
        .await
        .expect("test encrypted secret should persist");
}

async fn load_encrypted_secret(database: &DatabaseRuntime, id: i64) -> EncryptedSecret {
    let envelope = cyder_database::test_support::load_key_cipher_envelope_for_fixture(database, id)
        .await
        .unwrap();
    EncryptedSecret::from_stored_envelope(envelope).unwrap()
}

fn encrypt_for(id: i64, service: &SecretEncryptionService, value: &str) -> EncryptedSecret {
    service
        .encrypt_current(
            SecretDomain::DownstreamApiKey(id),
            &SensitiveSecret::new(value.to_string()),
        )
        .expect("test secret should encrypt")
}

async fn create_manager_credential(database: &DatabaseRuntime) {
    ManagerCredential::insert_once(
        database,
        NewManagerCredential {
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture".to_string(),
            credential_epoch: "018fa7d8-6a00-7c9a-8f7e-999999999999".to_string(),
            now: 1,
        },
    )
    .await
    .expect("manager credential should insert");
}

async fn store_manager_totp_secret(
    database: &DatabaseRuntime,
    encrypted: &EncryptedSecret,
    last_accepted_step: i64,
    enabled_at: i64,
) {
    ManagerCredential::set_totp_secret_for_test(
        database,
        cyder_database::manager_auth::ManagerTotpSecret {
            secret_ciphertext: encrypted.ciphertext().to_vec(),
            secret_nonce: encrypted.nonce().to_vec(),
            secret_format_version: encrypted.format_version(),
            secret_key_fingerprint: encrypted.key_fingerprint().as_str().to_string(),
            last_accepted_step,
            enabled_at,
        },
    )
    .await
    .expect("manager TOTP fixture should persist");
}

async fn load_manager_totp_secret(database: &DatabaseRuntime) -> EncryptedSecret {
    let credential = ManagerCredential::load(database)
        .await
        .expect("manager credential should load")
        .expect("manager credential should exist");
    EncryptedSecret::from_parts(
        credential
            .totp_secret_ciphertext
            .expect("manager TOTP ciphertext"),
        credential.totp_secret_nonce.expect("manager TOTP nonce"),
        credential
            .totp_secret_format_version
            .expect("manager TOTP format"),
        credential
            .totp_secret_key_fingerprint
            .expect("manager TOTP fingerprint"),
    )
    .expect("manager TOTP tuple should be structurally valid")
}

async fn create_test_provider(database: &DatabaseRuntime, id: i64) -> Provider {
    cyder_database::provider::ProviderRepository::create(
        database,
        &NewProvider {
            id,
            provider_key: format!("secret-startup-provider-{id}"),
            name: format!("Secret Startup Provider {id}"),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::Openai,
                ),
                base_url_override: Some("https://api.example.com/v1".to_string()),
                use_proxy: false,
            }),
        },
    )
    .await
    .expect("test provider should create")
    .provider
}

async fn create_test_provider_secret(
    database: &DatabaseRuntime,
    id: i64,
    provider_id: i64,
    service: &SecretEncryptionService,
    value: &str,
) {
    let plaintext = SensitiveSecret::new(value.to_string());
    ProviderApiKeyRepository::insert(
        database,
        &NewProviderApiKey {
            id,
            provider_id,
            credential_form: ChannelCredentialForm::ApiKey,
            description: Some("startup rotation".to_string()),
            key_mask: cyder_domain::credential_mask::provider_credential_mask(value),
            encrypted_secret: service
                .encrypt_current(SecretDomain::ProviderApiKey(id), &plaintext)
                .expect("provider secret should encrypt")
                .to_stored_envelope(),
            secret_hmac: service
                .provider_secret_fingerprint(provider_id, &plaintext)
                .expect("provider secret should fingerprint")
                .as_str()
                .to_string(),
            is_enabled: true,
            created_at: id,
            updated_at: id,
        },
    )
    .await
    .expect("provider secret should insert");
}

async fn load_provider_secret(
    database: &DatabaseRuntime,
    provider_id: i64,
    id: i64,
) -> StoredProviderApiKey {
    ProviderApiKeyRepository::get_stored_by_id(database, provider_id, id)
        .await
        .expect("stored provider secret should load")
}

#[tokio::test]
async fn retired_notification_ciphertext_does_not_block_other_startup_secret_rotation() {
    let context = TestDatabase::new_sqlite_phase1_for_test(
        "retired-notification-secrets.sqlite",
        1_700_000_000_000,
    )
    .await;
    context.execute_batch("UPDATE operations_notification_settings SET secrets_payload='unreadable retired ciphertext' WHERE id=1;").await.unwrap();
    let provider = create_test_provider(&context.runtime(), 41).await;
    create_test_provider_secret(
        &context.runtime(),
        42,
        provider.id,
        &service_for_key(KEY_B),
        "retained-provider-secret",
    )
    .await;
    let config = rotation_config(DownstreamSecretMode::OneTime);
    let summary = prepare_secrets_before_startup(&config, &mut phase1_startup(&context)).unwrap();
    assert_eq!(summary.provider.rotated, 1);
    assert!(!config.has_previous_encryption_key());
    let rotated = load_provider_secret(&context.runtime(), provider.id, 42).await;
    let plaintext = service_for_key(KEY_A)
        .decrypt_current(
            SecretDomain::ProviderApiKey(42),
            &EncryptedSecret::from_stored_envelope(
                rotated.stored_secret().unwrap().secret().clone(),
            )
            .unwrap(),
        )
        .unwrap();
    assert_eq!(plaintext.expose(), "retained-provider-secret");
    assert_eq!(
        cyder_database::test_support::source29::rows(
            &context,
            "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_master WHERE name='operations_notification_settings'"
        ),
        ["0"]
    );
    context.runtime().close_and_drain().await;
}

#[tokio::test]
async fn startup_rotation_rotates_previous_and_preserves_unknown_or_corrupt_downstream_secrets() {
    let context = TestDatabase::new_sqlite_source16_default("secret-startup-rotation.sqlite").await;
    let database = context.runtime();
    let current_service = service_for_key(KEY_A);
    let previous_service = service_for_key(KEY_B);
    let unknown_service = service_for_key(KEY_C);
    let previous_id = create_test_api_key(&database, "previous").await;
    let current_id = create_test_api_key(&database, "current").await;
    let unknown_id = create_test_api_key(&database, "unknown").await;
    let corrupt_id = create_test_api_key(&database, "corrupt").await;
    store_encrypted_secret(
        &database,
        previous_id,
        &encrypt_for(previous_id, &previous_service, "previous-secret"),
    )
    .await;
    store_encrypted_secret(
        &database,
        current_id,
        &encrypt_for(current_id, &current_service, "current-secret"),
    )
    .await;
    let unknown_before = encrypt_for(unknown_id, &unknown_service, "unknown-secret");
    store_encrypted_secret(&database, unknown_id, &unknown_before).await;
    let mut corrupt = encrypt_for(corrupt_id, &previous_service, "corrupt-secret");
    corrupt.ciphertext[0] ^= 1;
    store_encrypted_secret(&database, corrupt_id, &corrupt).await;

    let config = rotation_config(DownstreamSecretMode::Recoverable);
    let startup_config = config.clone();
    let summary = prepare_with_context(&context, &startup_config)
        .expect("downstream startup rotation should continue past unavailable rows");
    assert_eq!(
        summary.downstream,
        SecretRotationSummary {
            current: 1,
            rotated: 1,
            unavailable_preserved: 2,
        }
    );
    assert_eq!(summary.downstream.total(), 4);
    assert_eq!(summary.provider.total(), 0);
    assert!(!config.has_previous_encryption_key());

    let rotated = load_encrypted_secret(&database, previous_id).await;
    let plaintext = current_service
        .decrypt_current(SecretDomain::DownstreamApiKey(previous_id), &rotated)
        .expect("rotated secret should decrypt with current key");
    assert_eq!(plaintext.expose(), "previous-secret");
    assert_eq!(
        load_encrypted_secret(&database, unknown_id).await,
        unknown_before
    );
    assert_eq!(load_encrypted_secret(&database, corrupt_id).await, corrupt);

    let second = prepare_with_context(&context, &config)
        .expect("rotation should be idempotent after previous key is consumed");
    assert_eq!(second.downstream.current, 2);
    assert_eq!(second.downstream.rotated, 0);
    assert_eq!(second.downstream.unavailable_preserved, 2);
}

#[tokio::test]
async fn startup_rotation_runs_in_one_time_mode() {
    let context = TestDatabase::new_sqlite_source16_default("secret-startup-one-time.sqlite").await;
    let database = context.runtime();
    let previous_service = service_for_key(KEY_B);
    let current_service = service_for_key(KEY_A);
    let id = create_test_api_key(&database, "one-time-previous").await;
    store_encrypted_secret(
        &database,
        id,
        &encrypt_for(id, &previous_service, "preserved-for-future"),
    )
    .await;

    let config = rotation_config(DownstreamSecretMode::OneTime);
    let summary = prepare_with_context(&context, &config)
        .expect("one-time mode should still rotate historical ciphertext");
    assert_eq!(summary.downstream.rotated, 1);
    let plaintext = current_service
        .decrypt_current(
            SecretDomain::DownstreamApiKey(id),
            &load_encrypted_secret(&database, id).await,
        )
        .expect("historical secret should use current key");
    assert_eq!(plaintext.expose(), "preserved-for-future");
}

#[tokio::test]
async fn sqlite_startup_store_reports_cas_conflict_without_overwrite() {
    let context =
        TestDatabase::new_sqlite_source16_default("secret-startup-cas-conflict.sqlite").await;
    let database = context.runtime();
    let service = service_for_key(KEY_A);
    let id = create_test_api_key(&database, "cas-conflict").await;
    let actual = encrypt_for(id, &service, "actual-secret");
    store_encrypted_secret(&database, id, &actual).await;

    let (mut ciphertext, nonce, format_version, fingerprint) =
        actual.to_stored_envelope().into_parts();
    ciphertext[0] ^= 1;
    let stale_expected = StoredSecretEnvelope::new(ciphertext, nonce, format_version, fingerprint);
    let replacement = encrypt_for(id, &service, "replacement-secret").to_stored_envelope();

    assert_eq!(
        downstream_cas_update_count(&context, id, stale_expected, replacement),
        0
    );
    assert_eq!(load_encrypted_secret(&database, id).await, actual);
}

#[tokio::test]
async fn startup_manager_totp_authenticates_current_and_rotates_previous_secret() {
    let context =
        TestDatabase::new_sqlite_source16_default("manager-totp-startup-rotation.sqlite").await;
    let database = context.runtime();
    create_manager_credential(&database).await;
    let current_service = service_for_key(KEY_A);
    let previous_service = service_for_key(KEY_B);
    let plaintext = SensitiveSecret::new("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".to_string());
    let previous = previous_service
        .encrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &plaintext)
        .expect("previous manager TOTP secret should encrypt");
    store_manager_totp_secret(&database, &previous, 123, 456).await;

    let config = rotation_config(DownstreamSecretMode::OneTime);
    let summary = prepare_with_context(&context, &config)
        .expect("previous manager TOTP should rotate without blocking startup");
    assert_eq!(
        summary.manager_totp.state,
        ManagerTotpPreparationState::Rotated
    );
    assert_eq!(summary.manager_totp.failure, None);
    assert_eq!(
        summary.manager_totp.key_fingerprint_short_str(),
        current_service
            .current_fingerprint()
            .map(KeyFingerprint::short)
    );

    let rotated = load_manager_totp_secret(&database).await;
    assert_eq!(
        current_service
            .decrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &rotated)
            .expect("rotated manager TOTP should use current key")
            .expose(),
        plaintext.expose()
    );
    let credential = ManagerCredential::load(&database).await.unwrap().unwrap();
    assert_eq!(credential.totp_last_accepted_step, Some(123));
    assert_eq!(credential.totp_enabled_at, Some(456));
    assert_eq!(
        credential.credential_epoch,
        "018fa7d8-6a00-7c9a-8f7e-999999999999"
    );

    let second = prepare_with_context(&context, &config)
        .expect("current manager TOTP should be authenticated");
    assert_eq!(
        second.manager_totp.state,
        ManagerTotpPreparationState::Current
    );
    assert_eq!(second.manager_totp.failure, None);
}

#[tokio::test]
async fn corrupt_manager_totp_is_preserved_while_other_secret_domains_prepare() {
    let context =
        TestDatabase::new_sqlite_source16_default("manager-totp-startup-degraded.sqlite").await;
    let database = context.runtime();
    user_login_fixture::install(
        &context,
        user_login_fixture::Case {
            with_users: false,
            initialized: true,
            totp: user_login_fixture::TotpCase::Disabled,
            admin_name_collision: false,
        },
    )
    .await;
    let mut startup = phase1_startup(&context);
    #[derive(diesel::QueryableByName)]
    struct AdminId {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        id: i64,
    }
    let mut inspection =
        cyder_database::test_support::SqliteFixtureConnection::connect(context.database_url())
            .unwrap();
    let admin_id = inspection
        .get_result::<AdminId>("SELECT id FROM users WHERE role='admin'")
        .unwrap()
        .id;
    let current_service = service_for_key(KEY_A);
    let previous_service = service_for_key(KEY_B);
    let plaintext = SensitiveSecret::new("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".to_string());
    let mut corrupt = current_service
        .encrypt_current(SecretDomain::UserTotp(admin_id), &plaintext)
        .expect("current manager TOTP should encrypt");
    corrupt.ciphertext[0] ^= 1;
    let envelope = corrupt.to_stored_envelope();
    let hex = |bytes: &[u8]| {
        bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    inspection.batch_execute(&format!("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,binding_version) VALUES({admin_id},X'{}',X'{}',{},'{}',100,200,'USER_V1')", hex(envelope.ciphertext()), hex(envelope.nonce()), envelope.format_version(), envelope.key_fingerprint())).unwrap();
    let corrupt_before = load_current_admin_totp(&context);

    let (_downstream_id, _) = create_current_downstream_secret(&database, &previous_service).await;
    let provider = create_test_provider(&database, 9_001).await;
    create_test_provider_secret(
        &database,
        9_101,
        provider.id,
        &current_service,
        "valid-provider-secret",
    )
    .await;

    let config = rotation_config(DownstreamSecretMode::Recoverable);
    let summary = prepare_secrets_before_startup(&config, &mut startup)
        .expect("corrupt manager TOTP must not block other secret domains");
    assert_eq!(summary.downstream.rotated, 1);
    assert_eq!(summary.provider.current, 1);
    assert_eq!(
        summary.manager_totp.state,
        ManagerTotpPreparationState::UnavailablePreserved
    );
    assert_eq!(
        summary.manager_totp.failure,
        Some(ManagerTotpPreparationFailure::DecryptFailed)
    );
    assert_eq!(load_current_admin_totp(&context), corrupt_before);
    assert!(!config.has_previous_encryption_key());
}

#[tokio::test]
async fn unknown_key_and_invalid_plaintext_manager_totp_are_preserved() {
    let unknown_context =
        TestDatabase::new_sqlite_source16_default("manager-totp-startup-unknown.sqlite").await;
    let unknown_database = unknown_context.runtime();
    create_manager_credential(&unknown_database).await;
    let unknown_service = service_for_key(KEY_C);
    let plaintext = SensitiveSecret::new("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".to_string());
    let unknown = unknown_service
        .encrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &plaintext)
        .expect("unknown manager TOTP should encrypt");
    store_manager_totp_secret(&unknown_database, &unknown, 10, 20).await;
    let before = load_manager_totp_secret(&unknown_database).await;

    let summary = prepare_with_context(
        &unknown_context,
        &rotation_config(DownstreamSecretMode::OneTime),
    )
    .expect("unknown manager TOTP key should degrade without failing startup");
    assert_eq!(
        summary.manager_totp.failure,
        Some(ManagerTotpPreparationFailure::UnknownKey)
    );
    assert_eq!(load_manager_totp_secret(&unknown_database).await, before);

    let invalid_context =
        TestDatabase::new_sqlite_source16_default("manager-totp-startup-invalid.sqlite").await;
    let invalid_database = invalid_context.runtime();
    create_manager_credential(&invalid_database).await;
    let previous_service = service_for_key(KEY_B);
    let invalid_plaintext = SensitiveSecret::new("NOT-VALID-BASE32".to_string());
    let invalid = previous_service
        .encrypt_current(SecretDomain::ManagerTotp(MANAGER_ID), &invalid_plaintext)
        .expect("invalid plaintext fixture should encrypt");
    store_manager_totp_secret(&invalid_database, &invalid, 10, 20).await;
    let before = load_manager_totp_secret(&invalid_database).await;

    let summary = prepare_with_context(
        &invalid_context,
        &rotation_config(DownstreamSecretMode::OneTime),
    )
    .expect("invalid manager TOTP plaintext should not fail startup");
    assert_eq!(
        summary.manager_totp.failure,
        Some(ManagerTotpPreparationFailure::InvalidSecret)
    );
    assert_eq!(load_manager_totp_secret(&invalid_database).await, before);
}

#[tokio::test]
async fn startup_preparation_authenticates_current_and_rotates_previous_provider_secrets() {
    let context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-secret-startup-success.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = context.runtime();
    let provider = create_test_provider(&database, 1_001).await;
    let current_service = service_for_key(KEY_A);
    let previous_service = service_for_key(KEY_B);
    create_test_provider_secret(
        &database,
        1_101,
        provider.id,
        &current_service,
        "current-provider-secret",
    )
    .await;
    create_test_provider_secret(
        &database,
        1_102,
        provider.id,
        &previous_service,
        "previous-provider-secret",
    )
    .await;
    let previous_before = load_provider_secret(&database, provider.id, 1_102)
        .await
        .secret_nonce
        .expect("previous nonce should exist");

    let config = rotation_config(DownstreamSecretMode::OneTime);
    let summary = prepare_secrets_before_startup(&config, &mut phase1_startup(&context))
        .expect("valid provider secrets should prepare");
    assert_eq!(summary.provider.current, 1);
    assert_eq!(summary.provider.rotated, 1);
    assert_eq!(summary.provider.unavailable_preserved, 0);
    assert!(!config.has_previous_encryption_key());

    let rotated = load_provider_secret(&database, provider.id, 1_102).await;
    assert_ne!(
        rotated.secret_nonce.as_deref(),
        Some(previous_before.as_slice())
    );
    let plaintext = current_service
        .decrypt_current(
            SecretDomain::ProviderApiKey(1_102),
            &EncryptedSecret::from_stored_envelope(
                rotated
                    .stored_secret()
                    .expect("rotated provider tuple should be complete")
                    .secret()
                    .clone(),
            )
            .expect("rotated provider tuple should be valid"),
        )
        .expect("rotated provider secret should use current key");
    assert_eq!(plaintext.expose(), "previous-provider-secret");
    assert_eq!(
        rotated.secret_hmac.as_deref(),
        Some(
            current_service
                .provider_secret_fingerprint(provider.id, &plaintext)
                .expect("rotated HMAC should compute")
                .as_str()
        )
    );
}

#[tokio::test]
async fn provider_failure_rolls_back_downstream_rotation_and_preserves_previous_key_for_retry() {
    let context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-secret-startup-rollback.sqlite",
        1_700_000_000_000,
    )
    .await;
    // Use the normal current boundary before creating the current User/Key tuple.
    drop(phase1_startup(&context));
    let database = context.runtime();
    let previous_service = service_for_key(KEY_B);
    let current_service = service_for_key(KEY_A);
    let (downstream_id, downstream_before) =
        create_current_downstream_secret(&database, &previous_service).await;
    let provider = create_test_provider(&database, 2_001).await;
    create_test_provider_secret(
        &database,
        2_101,
        provider.id,
        &current_service,
        "provider-value",
    )
    .await;
    let mut startup = phase1_startup(&context);
    context
        .execute_sqlite_batch("DROP TRIGGER trg_provider_credential_lifecycle;")
        .await
        .expect("corruption fixture should bypass the production lifecycle guard");
    ProviderApiKeyRepository::set_secret_hmac_for_test(
        &database,
        provider.id,
        2_101,
        "f".repeat(64),
    )
    .await
    .expect("provider HMAC should tamper");

    let config = rotation_config(DownstreamSecretMode::Recoverable);
    let error = prepare_secrets_before_startup(&config, &mut startup)
        .expect_err("provider HMAC mismatch must reject startup");
    assert!(format!("{error:?}").contains("reason=hmac_mismatch"));
    assert_eq!(
        load_encrypted_secret(&database, downstream_id).await,
        downstream_before
    );
    assert!(config.has_previous_encryption_key());

    let provider_plaintext = SensitiveSecret::new("provider-value".to_string());
    let correct_hmac = current_service
        .provider_secret_fingerprint(provider.id, &provider_plaintext)
        .expect("correct HMAC should compute");
    ProviderApiKeyRepository::set_secret_hmac_for_test(
        &database,
        provider.id,
        2_101,
        correct_hmac.as_str().to_string(),
    )
    .await
    .expect("provider HMAC should repair");

    let retry = prepare_secrets_before_startup(&config, &mut startup)
        .expect("same config should retry after provider repair");
    assert_eq!(retry.downstream.rotated, 1);
    assert_eq!(retry.provider.current, 1);
    assert!(!config.has_previous_encryption_key());
}

async fn assert_sqlite_provider_secret_failure(
    file_name: &str,
    stored_key: &str,
    mutation_sql: &str,
    expected_reason: &str,
) {
    let context = TestDatabase::new_sqlite_phase1_for_test(file_name, 1_700_000_000_000).await;
    let database = context.runtime();
    let provider = create_test_provider(&database, 3_001).await;
    let stored_service = service_for_key(stored_key);
    create_test_provider_secret(
        &database,
        3_101,
        provider.id,
        &stored_service,
        "strict-provider-secret",
    )
    .await;
    let mut startup = phase1_startup(&context);
    if !mutation_sql.is_empty() {
        context
            .execute_sqlite_batch(format!(
                "DROP TRIGGER trg_provider_credential_lifecycle; {mutation_sql}"
            ))
            .await
            .expect("provider corruption fixture should apply");
    }
    let config: SecretEncryptionConfig = serde_yaml::from_str(&format!(
        "downstream_mode: one_time\nencryption_key: '{KEY_A}'\n"
    ))
    .expect("current-only config should parse");
    let error = prepare_secrets_before_startup(&config, &mut startup)
        .expect_err("invalid provider secret must reject startup");
    let message = format!("{error:?}");
    assert!(
        message.contains(expected_reason),
        "unexpected error: {message}"
    );
    assert!(!message.contains("strict-provider-secret"));
    assert!(!message.contains(&"f".repeat(64)));
}

#[tokio::test]
async fn startup_preparation_rejects_provider_corruption_with_safe_reason_codes() {
    assert_sqlite_provider_secret_failure(
        "provider-secret-corrupt-ciphertext.sqlite",
        KEY_A,
        "UPDATE provider_credential SET secret_ciphertext = X'00' WHERE id = 3101;",
        "reason=decrypt_failed",
    )
    .await;
    assert_sqlite_provider_secret_failure(
        "provider-secret-wrong-hmac.sqlite",
        KEY_A,
        &format!(
            "UPDATE provider_credential SET secret_hmac = '{}' WHERE id = 3101;",
            "f".repeat(64)
        ),
        "reason=hmac_mismatch",
    )
    .await;
    assert_sqlite_provider_secret_failure(
        "provider-secret-incomplete.sqlite",
        KEY_A,
        "PRAGMA ignore_check_constraints = ON;
         UPDATE provider_credential SET secret_nonce = NULL WHERE id = 3101;
         PRAGMA ignore_check_constraints = OFF;",
        "reason=incomplete_fields",
    )
    .await;
    assert_sqlite_provider_secret_failure(
        "provider-secret-unknown-key.sqlite",
        KEY_C,
        "",
        "reason=unknown_key",
    )
    .await;
}

#[tokio::test]
async fn startup_rotation_database_error_rolls_back_all_prior_updates() {
    let context = TestDatabase::new_sqlite_source16_default("secret-startup-rollback.sqlite").await;
    let database = context.runtime();
    let previous_service = service_for_key(KEY_B);
    let first_id = create_test_api_key(&database, "rollback-first").await;
    let second_id = create_test_api_key(&database, "rollback-second").await;
    let first_before = encrypt_for(first_id, &previous_service, "first");
    let second_before = encrypt_for(second_id, &previous_service, "second");
    store_encrypted_secret(&database, first_id, &first_before).await;
    store_encrypted_secret(&database, second_id, &second_before).await;

    let mut startup = context.startup_connection();
    context
        .execute_sqlite_batch(format!(
            "CREATE TRIGGER reject_second_secret_rotation
                     BEFORE UPDATE OF secret_ciphertext ON api_key_credential
                     WHEN OLD.api_key_id = {second_id}
                     BEGIN
                       SELECT RAISE(ABORT, 'forced rotation failure');
                     END;"
        ))
        .await
        .expect("failure trigger should create");

    let config = rotation_config(DownstreamSecretMode::Recoverable);
    assert!(
        prepare_secrets_before_startup(&config, &mut startup).is_err(),
        "database failure should fail startup rotation"
    );
    assert_eq!(
        load_encrypted_secret(&database, first_id).await,
        first_before
    );
    assert_eq!(
        load_encrypted_secret(&database, second_id).await,
        second_before
    );

    context
        .execute_sqlite_batch("DROP TRIGGER reject_second_secret_rotation;")
        .await
        .expect("failure trigger should drop");

    let retry_config = rotation_config(DownstreamSecretMode::Recoverable);
    let retry_summary = prepare_with_context(&context, &retry_config)
        .expect("a fresh startup should retry the rolled-back rotation");
    assert_eq!(retry_summary.downstream.rotated, 2);
    let current_service = service_for_key(KEY_A);
    assert_eq!(
        current_service
            .decrypt_current(
                SecretDomain::DownstreamApiKey(first_id),
                &load_encrypted_secret(&database, first_id).await,
            )
            .expect("retried first secret should use current key")
            .expose(),
        "first"
    );
    assert_eq!(
        current_service
            .decrypt_current(
                SecretDomain::DownstreamApiKey(second_id),
                &load_encrypted_secret(&database, second_id).await,
            )
            .expect("retried second secret should use current key")
            .expose(),
        "second"
    );
}

#[test]
fn main_prepares_state_and_rotates_secrets_before_binding_or_serving() {
    let main_source = include_str!("../../main.rs");
    let startup_connection = main_source
        .find("let mut startup_database = StartupDatabaseConnection::establish")
        .expect("main must establish one explicit startup database connection");
    let rotation = main_source
        .find("prepare_secrets_before_startup(&CONFIG.secret_encryption, &mut startup_database)")
        .expect("main must run startup secret rotation");
    let startup_drop = main_source
        .find("drop(startup_database)")
        .expect("main must destroy the startup connection before app state");
    let id_generator = main_source
        .find("let id_generator = Arc::new(cyder_domain::id::IdGenerator::new")
        .expect("main must construct the shared ID generator once");
    let runtime = main_source
        .find("DatabaseRuntime::connect(")
        .expect("main must establish the production database runtime explicitly");
    let readiness = main_source
        .find(".readiness_probe()")
        .expect("main must verify the initial runtime connection");
    let app_state = main_source
        .find("create_app_state(database, id_generator).await")
        .expect("main must inject the verified runtime and shared ID generator into app state");
    let supervised_start = main_source
        .find("start_background_workers()")
        .expect("main must await the supervised task startup barrier");
    let bind = main_source
        .find("TcpListener::bind")
        .expect("main must bind a listener");
    let serve = main_source
        .find("let http_report = http_server::run(")
        .expect("main must serve the existing axum router through the owned HTTP runtime");

    assert!(id_generator < startup_connection);
    assert!(startup_connection < rotation);
    assert!(rotation < startup_drop);
    assert!(startup_drop < runtime);
    assert!(runtime < readiness);
    assert!(readiness < app_state);
    assert!(app_state < supervised_start);
    assert!(supervised_start < bind);
    assert!(bind < serve);
}

#[test]
fn main_drives_shutdown_events_and_drains_persistence_after_http_runtime() {
    let main_source = include_str!("../../main.rs");
    let signal_install = main_source
        .find("let shutdown_driver = tokio::spawn(drive_shutdown_events(")
        .expect("main must install the persistent shutdown event driver before startup");
    let server_started = main_source
        .find("\"startup.server_started\"")
        .expect("main must announce startup after installing shutdown handling");
    let http_runtime = main_source
        .find("let http_report = http_server::run(")
        .expect("main must await the owned HTTP runtime");
    let persistence_drain = http_runtime
        + main_source[http_runtime..]
            .find("app_state.shutdown_persistence().await")
            .expect("main must drain persistence after HTTP handlers");
    let shutdown_complete = main_source
        .find("\"startup.server_shutdown_complete\"")
        .expect("main must emit shutdown complete after drain");

    assert!(signal_install < server_started);
    assert!(server_started < http_runtime);
    assert!(http_runtime < persistence_drain);
    assert!(persistence_drain < shutdown_complete);
    assert!(main_source.contains(".select_shutdown_outcome(std::future::pending())"));
    assert!(!main_source.contains("axum::serve"));
    assert!(!main_source.contains("with_graceful_shutdown"));
    assert!(
        !main_source.contains("sleep(std::time::Duration::from_secs(1))"),
        "shutdown must not rely on a fixed sleep"
    );
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_startup_rotation_reencrypts_previous_and_preserves_unknown() {
    let database_url = env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
    });
    TestDatabase::reset_dedicated_postgres_schema(&database_url, POSTGRES_SMOKE_DATABASE);

    let context = TestDatabase::new_postgres_source16(&database_url).await;
    let database = context.runtime();
    let previous_service = service_for_key(KEY_B);
    let unknown_service = service_for_key(KEY_C);
    let current_service = service_for_key(KEY_A);
    create_manager_credential(&database).await;
    let manager_totp_plaintext =
        SensitiveSecret::new("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".to_string());
    let previous_manager_totp = previous_service
        .encrypt_current(
            SecretDomain::ManagerTotp(MANAGER_ID),
            &manager_totp_plaintext,
        )
        .expect("postgres previous manager TOTP should encrypt");
    store_manager_totp_secret(&database, &previous_manager_totp, 123, 456).await;
    let previous_id = create_test_api_key(&database, "postgres-previous").await;
    let unknown_id = create_test_api_key(&database, "postgres-unknown").await;
    let previous = encrypt_for(previous_id, &previous_service, "postgres-secret");
    let unknown = encrypt_for(unknown_id, &unknown_service, "postgres-unknown");
    store_encrypted_secret(&database, previous_id, &previous).await;
    store_encrypted_secret(&database, unknown_id, &unknown).await;
    let (mut stale_ciphertext, nonce, format_version, fingerprint) =
        previous.to_stored_envelope().into_parts();
    stale_ciphertext[0] ^= 1;
    assert_eq!(
        downstream_cas_update_count(
            &context,
            previous_id,
            StoredSecretEnvelope::new(stale_ciphertext, nonce, format_version, fingerprint,),
            current_service
                .encrypt_current(
                    SecretDomain::DownstreamApiKey(previous_id),
                    &SensitiveSecret::new("postgres-cas-replacement".to_string()),
                )
                .expect("postgres CAS replacement should encrypt")
                .to_stored_envelope(),
        ),
        0
    );
    assert_eq!(
        load_encrypted_secret(&database, previous_id).await,
        previous
    );
    let config = rotation_config(DownstreamSecretMode::Recoverable);
    let summary =
        prepare_with_context(&context, &config).expect("postgres startup rotation should succeed");
    assert_eq!(summary.downstream.rotated, 1);
    assert_eq!(summary.downstream.unavailable_preserved, 1);
    assert_eq!(summary.provider.rotated, 0);
    assert_eq!(
        summary.manager_totp.state,
        ManagerTotpPreparationState::Rotated
    );
    let plaintext = current_service
        .decrypt_current(
            SecretDomain::DownstreamApiKey(previous_id),
            &load_encrypted_secret(&database, previous_id).await,
        )
        .expect("postgres rotated secret should use current key");
    assert_eq!(plaintext.expose(), "postgres-secret");
    assert_eq!(load_encrypted_secret(&database, unknown_id).await, unknown);

    assert_eq!(
        current_service
            .decrypt_current(
                SecretDomain::ManagerTotp(MANAGER_ID),
                &load_manager_totp_secret(&database).await,
            )
            .expect("postgres manager TOTP should rotate to current")
            .expose(),
        manager_totp_plaintext.expose()
    );
    let current_summary = prepare_with_context(&context, &config)
        .expect("postgres current manager TOTP should authenticate");
    assert_eq!(
        current_summary.manager_totp.state,
        ManagerTotpPreparationState::Current
    );

    let unknown_manager_totp = unknown_service
        .encrypt_current(
            SecretDomain::ManagerTotp(MANAGER_ID),
            &manager_totp_plaintext,
        )
        .expect("postgres unknown manager TOTP should encrypt");
    store_manager_totp_secret(&database, &unknown_manager_totp, 124, 457).await;
    let unknown_before = load_manager_totp_secret(&database).await;
    let unknown_summary = prepare_with_context(&context, &config)
        .expect("postgres unknown manager TOTP must not block startup");
    assert_eq!(
        unknown_summary.manager_totp.state,
        ManagerTotpPreparationState::UnavailablePreserved
    );
    assert_eq!(
        unknown_summary.manager_totp.failure,
        Some(ManagerTotpPreparationFailure::UnknownKey)
    );
    assert_eq!(load_manager_totp_secret(&database).await, unknown_before);
    context.runtime().close_and_drain().await;
    drop(context);

    TestDatabase::reset_dedicated_postgres_schema(&database_url, POSTGRES_SMOKE_DATABASE);

    // The legacy Manager credential and current Provider catalog belong to
    // different schemas. Exercise each real boundary without mixing their rows.
    let context = TestDatabase::new_postgres(&database_url).await;
    let database = context.runtime();
    let provider = create_test_provider(&database, 4_001).await;
    create_test_provider_secret(
        &database,
        4_101,
        provider.id,
        &previous_service,
        "postgres-provider-secret",
    )
    .await;

    let mut startup = StartupDatabaseConnection::establish_with_id_generator(
        context.database_url(),
        std::time::Duration::from_secs(5),
        database.id_generator(),
    )
    .unwrap();
    let config = rotation_config(DownstreamSecretMode::Recoverable);
    let summary = prepare_secrets_before_startup(&config, &mut startup)
        .expect("current PostgreSQL Provider secret should rotate");
    assert_eq!(summary.provider.rotated, 1);
    let provider_plaintext = current_service
        .decrypt_current(
            SecretDomain::ProviderApiKey(4_101),
            &EncryptedSecret::from_stored_envelope(
                load_provider_secret(&database, provider.id, 4_101)
                    .await
                    .stored_secret()
                    .expect("postgres provider tuple should be complete")
                    .secret()
                    .clone(),
            )
            .expect("postgres provider tuple should load"),
        )
        .expect("postgres provider secret should rotate");
    assert_eq!(provider_plaintext.expose(), "postgres-provider-secret");
    drop(startup);
    context.runtime().close_and_drain().await;
    drop(context);
    TestDatabase::reset_dedicated_postgres_schema(&database_url, POSTGRES_SMOKE_DATABASE);
}

async fn seed_phase1_provider_credential(
    context: &TestDatabase,
    provider_id: i64,
    id: i64,
    service: &SecretEncryptionService,
    plaintext: &str,
    is_enabled: bool,
) -> cyder_domain::provider::ProviderCredentialMetadata {
    let secret = SensitiveSecret::new(plaintext.to_string());
    let encrypted = service
        .encrypt_current(SecretDomain::ProviderApiKey(id), &secret)
        .unwrap();
    cyder_database::provider::ProviderCredentialRepository::create(
        &context.runtime(),
        &cyder_database::provider::NewProviderCredential {
            id,
            provider_id,
            credential_form: ChannelCredentialForm::ApiKey,
            description: Some("synthetic startup credential".into()),
            key_mask: "migrated****display".into(),
            encrypted_secret: encrypted.to_stored_envelope(),
            secret_hmac: service
                .provider_secret_fingerprint(provider_id, &secret)
                .unwrap()
                .as_str()
                .into(),
            is_enabled,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        },
    )
    .await
    .unwrap()
}

fn phase1_startup(context: &TestDatabase) -> StartupDatabaseConnection {
    StartupDatabaseConnection::establish_with_id_generator_and_currency(
        context.database_url(),
        std::time::Duration::from_secs(5),
        context.runtime().id_generator().as_ref(),
        AccountCurrency::Usd,
    )
    .unwrap()
}

fn phase1_provider_envelope(context: &TestDatabase, id: i64) -> StoredProviderSecretEnvelope {
    with_startup_secret_transaction::<_, cyder_database::error::PersistenceError>(
        &mut phase1_startup(context),
        |store| {
            let row = store
                .load_provider_secrets()?
                .into_iter()
                .find(|row| row.id == id)
                .unwrap();
            let StoredProviderSecretEnvelopeState::Complete(secret) = row.secret else {
                panic!("complete synthetic provider secret expected")
            };
            Ok(secret)
        },
    )
    .unwrap()
}

async fn assert_phase1_provider_startup_preserves_business_state(context: TestDatabase) {
    use cyder_database::provider::ProviderCredentialRepository as Credentials;
    let runtime = context.runtime();
    let provider = create_test_provider(&runtime, 31_001).await;
    let current = service_for_key(KEY_A);
    let previous = service_for_key(KEY_B);
    let first = seed_phase1_provider_credential(
        &context,
        provider.id,
        31_101,
        &current,
        "current synthetic provider secret",
        true,
    )
    .await;
    let disabled = seed_phase1_provider_credential(
        &context,
        provider.id,
        31_102,
        &previous,
        "previous synthetic provider secret",
        false,
    )
    .await;
    seed_phase1_provider_credential(
        &context,
        provider.id,
        31_103,
        &previous,
        "deleted synthetic provider secret",
        true,
    )
    .await;
    let deleted = Credentials::delete(&runtime, provider.id, 31_103, 1)
        .await
        .unwrap();
    let previous_envelope = phase1_provider_envelope(&context, disabled.id);
    let config = rotation_config(DownstreamSecretMode::OneTime);
    let result = prepare_secrets_before_startup(&config, &mut phase1_startup(&context)).unwrap();
    assert_eq!(result.provider.current, 1);
    assert_eq!(result.provider.rotated, 1);
    assert!(!config.has_previous_encryption_key());
    assert_eq!(
        Credentials::get(&runtime, provider.id, first.id)
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        Credentials::get(&runtime, provider.id, disabled.id)
            .await
            .unwrap(),
        disabled
    );
    assert_eq!(
        Credentials::get_historical(&runtime, provider.id, deleted.id)
            .await
            .unwrap(),
        deleted
    );
    let rotated = phase1_provider_envelope(&context, disabled.id);
    assert_ne!(rotated.secret().nonce(), previous_envelope.secret().nonce());
    assert_ne!(rotated.hmac(), previous_envelope.hmac());
    let encrypted = EncryptedSecret::from_stored_envelope(rotated.secret().clone()).unwrap();
    let plaintext = current
        .decrypt_current(SecretDomain::ProviderApiKey(disabled.id), &encrypted)
        .unwrap();
    assert_eq!(plaintext.expose(), "previous synthetic provider secret");
    assert_eq!(
        rotated.hmac(),
        current
            .provider_secret_fingerprint(provider.id, &plaintext)
            .unwrap()
            .as_str()
    );
    assert!(
        current
            .decrypt_current(SecretDomain::ProviderApiKey(disabled.id + 1), &encrypted)
            .is_err()
    );
    let again = prepare_secrets_before_startup(&config, &mut phase1_startup(&context)).unwrap();
    assert_eq!(again.provider.current, 2);
    assert_eq!(again.provider.rotated, 0);
    assert_eq!(phase1_provider_envelope(&context, disabled.id), rotated);
    runtime.close_and_drain().await;
}

async fn assert_phase1_provider_startup_rolls_back_on_corrupt_secret(context: TestDatabase) {
    use cyder_database::provider::ProviderCredentialRepository as Credentials;
    let runtime = context.runtime();
    let provider = create_test_provider(&runtime, 32_001).await;
    let previous = service_for_key(KEY_B);
    let first = seed_phase1_provider_credential(
        &context,
        provider.id,
        32_101,
        &previous,
        "first synthetic provider secret",
        true,
    )
    .await;
    let second = seed_phase1_provider_credential(
        &context,
        provider.id,
        32_102,
        &previous,
        "second synthetic provider secret",
        true,
    )
    .await;
    ProviderApiKeyRepository::corrupt_secret_ciphertext_for_test(&runtime, provider.id, second.id)
        .await
        .unwrap();
    let original = phase1_provider_envelope(&context, first.id);
    let corrupt = phase1_provider_envelope(&context, second.id);
    let config = rotation_config(DownstreamSecretMode::OneTime);
    let error = prepare_secrets_before_startup(&config, &mut phase1_startup(&context)).unwrap_err();
    assert!(matches!(
        error,
        SecretPreparationError::Provider {
            id: 32_102,
            provider_id: 32_001,
            reason: "decrypt_failed"
        }
    ));
    assert!(config.has_previous_encryption_key());
    assert_eq!(phase1_provider_envelope(&context, first.id), original);
    assert_eq!(phase1_provider_envelope(&context, second.id), corrupt);
    assert_eq!(
        Credentials::get(&runtime, provider.id, first.id)
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        Credentials::get(&runtime, provider.id, second.id)
            .await
            .unwrap(),
        second
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn sqlite_phase1_provider_startup_preserves_business_state() {
    assert_phase1_provider_startup_preserves_business_state(
        TestDatabase::new_sqlite_phase1_for_test(
            "phase1-provider-startup.sqlite",
            1_700_000_000_000,
        )
        .await,
    )
    .await;
}
#[tokio::test]
async fn sqlite_phase1_provider_startup_rolls_back_on_corrupt_secret() {
    assert_phase1_provider_startup_rolls_back_on_corrupt_secret(
        TestDatabase::new_sqlite_phase1_for_test(
            "phase1-provider-startup-corrupt.sqlite",
            1_700_000_000_000,
        )
        .await,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_phase1_provider_startup_preserves_business_state() {
    let url = env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    assert_phase1_provider_startup_preserves_business_state(
        TestDatabase::new_postgres_phase1_for_test(&url, 1_700_000_000_000).await,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
async fn postgres17_phase1_provider_startup_rolls_back_on_corrupt_secret() {
    let url = env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    assert_phase1_provider_startup_rolls_back_on_corrupt_secret(
        TestDatabase::new_postgres_phase1_for_test(&url, 1_700_000_000_000).await,
    )
    .await;
}

async fn create_current_downstream_secret(
    database: &DatabaseRuntime,
    encryption: &SecretEncryptionService,
) -> (i64, EncryptedSecret) {
    use cyder_database::user::{
        CreateUserInput, CreateUserKeyInput, UserKeyRepository, UserRepository,
    };
    let now = 1_700_000_000_000;
    let user = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "startup_secret_owner".into(),
            nickname: "Secret Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: cyder_domain::credit::ManagerAmountMicros::try_new(0).unwrap(),
            created_at: now,
        },
    )
    .await
    .unwrap()
    .user
    .id();
    let id = database.id_generator().generate_id();
    let encrypted = encrypt_for(id, encryption, "downstream-value");
    UserKeyRepository::issue(
        database,
        CreateUserKeyInput {
            user_id: user,
            name: "rollback-with-provider".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: now,
        },
        &ApiKeyIssuance::new(id, "downstream-value", Some(encrypted.to_stored_envelope())),
    )
    .await
    .unwrap();
    (id, encrypted)
}

#[tokio::test]
async fn phase1_empty_provider_fixture_rejects_live_credentials_without_skipping_them() {
    let db = TestDatabase::new_sqlite_phase1_for_test(
        "phase1-empty-fixture-reject.sqlite",
        1_700_000_000_000,
    )
    .await;
    let provider = create_test_provider(&db.runtime(), 33_001).await;
    let previous = service_for_key(KEY_B);
    seed_phase1_provider_credential(
        &db,
        provider.id,
        33_101,
        &previous,
        "synthetic retained credential",
        true,
    )
    .await;
    let before = phase1_provider_envelope(&db, 33_101);
    let config = rotation_config(DownstreamSecretMode::OneTime);
    assert!(prepare_empty_provider_fixture(&config, &mut phase1_startup(&db)).is_err());
    assert_eq!(phase1_provider_envelope(&db, 33_101), before);
    assert!(config.has_previous_encryption_key());
    db.runtime().close_and_drain().await;
}

fn load_current_admin_totp(context: &TestDatabase) -> EncryptedSecret {
    let row = with_startup_secret_transaction::<_, ()>(&mut phase1_startup(context), |store| {
        Ok(store.load_user_totp_secret()?.unwrap())
    })
    .unwrap();
    let StoredSecretEnvelopeState::Complete(envelope) = row.secret else {
        panic!("complete admin TOTP fixture expected")
    };
    EncryptedSecret::from_stored_envelope(envelope).unwrap()
}

async fn assert_phase1_all_user_totp_rotate_before_previous_key_removal(
    db: TestDatabase,
    corrupt_manager: bool,
) {
    use crate::service::auth::{AuthService, PasswordLoginResult, password::PasswordEngine};
    use cyder_database::user_auth::{
        BootstrapAdminInput, CompleteTotpSetupInput, CreateAuthenticatedUserInput, NewRecoveryCode,
        NewUserSession, UserAuthRepository as Users, UserSecurityMutationInput,
        UserTotpRepository as Totp,
    };
    use cyder_domain::{
        credit::ManagerAmountMicros,
        user::{ExpectedUserRevisions, UserRole},
    };
    db.upgrade_to_current_boundary_for_test().unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let password = "Phase1 all identity rotation password 123";
    let verifier = PasswordEngine::new()
        .hash(zeroize::Zeroizing::new(password.into()))
        .await
        .unwrap();
    let session = || NewUserSession {
        refresh_jti: uuid::Uuid::new_v4().to_string(),
        signing_key_id: "phase1-totp-rotation".into(),
        idle_expires_at: now + 3_600_000,
        absolute_expires_at: now + 7_200_000,
    };
    let admin = Users::bootstrap_admin(
        &db,
        BootstrapAdminInput {
            nickname: "Rotation admin".into(),
            currency: AccountCurrency::Usd,
            password_verifier: verifier.to_string(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: now,
            session: session(),
        },
    )
    .await
    .unwrap();
    let mut actors = vec![(admin.user_id, "admin".to_string(), UserRole::Admin)];
    for (name, role) in [
        ("rotate_manager", UserRole::Manager),
        ("rotate_user", UserRole::User),
    ] {
        let user = Users::create_user(
            &db,
            CreateAuthenticatedUserInput {
                username: name.into(),
                nickname: name.into(),
                currency: AccountCurrency::Usd,
                opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
                password_verifier: verifier.to_string(),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now_ms: now,
            },
        )
        .await
        .unwrap();
        if role == UserRole::Manager {
            Users::change_user_role(
                &db,
                UserSecurityMutationInput {
                    user_id: user.user_id,
                    expected: ExpectedUserRevisions {
                        revision: 0,
                        credential_revision: 1,
                    },
                    new_epoch: uuid::Uuid::new_v4().to_string(),
                    now_ms: now,
                },
                role,
            )
            .await
            .unwrap();
        }
        actors.push((user.user_id, name.into(), role));
    }
    let old = service_for_key(KEY_B);
    let secrets = [
        "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ",
        "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
        "MFRGGZDFMZTWQ2LKNFZWY3DPEHPK3PXP",
    ]
    .map(|value| SensitiveSecret::new(value.into()));
    let mut corrupt_before = None;
    let mut before = Vec::new();
    for (index, (id, _, role)) in actors.iter().enumerate() {
        let secret = &secrets[index];
        let credential = Users::load(&db, *id).await.unwrap();
        let mut encrypted = old
            .encrypt_current(SecretDomain::UserTotp(*id), &secret)
            .unwrap();
        if corrupt_manager && *role == UserRole::Manager {
            encrypted.ciphertext[0] ^= 1;
        }
        Totp::complete_setup(
            &db,
            CompleteTotpSetupInput {
                user_id: *id,
                expected_epoch: credential.credential_epoch().into(),
                expected_step: None,
                current_session_id: None,
                new_epoch: uuid::Uuid::new_v4().to_string(),
                secret_ciphertext: encrypted.ciphertext().to_vec(),
                secret_nonce: encrypted.nonce().to_vec(),
                secret_format_version: encrypted.format_version(),
                secret_key_fingerprint: encrypted.key_fingerprint().as_str().into(),
                accepted_step: now / 30_000 - 2,
                recovery_codes: (0..10)
                    .map(|n| NewRecoveryCode {
                        code_id: format!("A{n:03}"),
                        code_verifier: verifier.to_string(),
                    })
                    .collect(),
                now_ms: now,
                session: session(),
            },
        )
        .await
        .unwrap();
        let stored = Totp::load_enabled(&db, *id).await.unwrap().unwrap();
        if corrupt_manager && *role == UserRole::Manager {
            corrupt_before = Some(stored.clone());
        }
        before.push((
            stored.user_id,
            stored.last_accepted_step,
            stored.enabled_at,
            stored.binding_version,
        ));
    }
    let mut expected_ids = actors.iter().map(|actor| actor.0).collect::<Vec<_>>();
    expected_ids.sort_unstable();
    let scanned = with_startup_secret_transaction::<_, ()>(&mut phase1_startup(&db), |store| {
        assert!(store.load_user_totp_secrets_after(0, 65).is_err());
        let mut after = 0;
        let mut ids = Vec::new();
        loop {
            let page = store.load_user_totp_secrets_after(after, 1)?;
            assert!(page.len() <= 1);
            let Some(row) = page.first() else { break };
            after = row.user_id;
            ids.push(after);
        }
        Ok(ids)
    })
    .unwrap();
    assert_eq!(
        scanned, expected_ids,
        "bounded cursor visits every identity exactly once"
    );
    let config = rotation_config(DownstreamSecretMode::OneTime);
    let mut startup = phase1_startup(&db);
    let result = prepare_secrets_before_startup(&config, &mut startup).unwrap();
    assert_eq!(
        result.manager_totp.state,
        if corrupt_manager {
            ManagerTotpPreparationState::UnavailablePreserved
        } else {
            ManagerTotpPreparationState::Rotated
        }
    );
    assert!(!config.has_previous_encryption_key());
    let current = Arc::new(SecretEncryptionService::from_config(&config));
    let auth = AuthService::new_candidate(
        db.runtime(),
        AccountCurrency::Usd,
        Arc::new(|_| Box::pin(async { Ok(()) })),
        b"phase1-test-jwt-secret-at-least-32-bytes",
        current.clone(),
    );
    let source = "127.0.0.1".parse().unwrap();
    for (index, ((id, name, role), metadata)) in actors.iter().zip(before).enumerate() {
        let secret = &secrets[index];
        let stored = Totp::load_enabled(&db, *id).await.unwrap().unwrap();
        assert_eq!(
            (
                stored.user_id,
                stored.last_accepted_step,
                stored.enabled_at,
                stored.binding_version.clone()
            ),
            metadata
        );
        if corrupt_manager && *role == UserRole::Manager {
            assert_eq!(
                &stored,
                corrupt_before.as_ref().unwrap(),
                "bad nonadmin ciphertext must be retained unchanged"
            );
            let PasswordLoginResult::SecondFactorRequired(challenge) = auth
                .login_user_password(source, name, password)
                .await
                .unwrap()
            else {
                panic!("stored TOTP remains bound")
            };
            let code = cyder_domain::auth::generate_manager_totp_code(
                secret.expose(),
                chrono::Utc::now().timestamp(),
            )
            .unwrap();
            assert!(matches!(
                auth.verify_user_totp_challenge(source, challenge.challenge, &code)
                    .await,
                Err(crate::service::auth::UserSessionError::Unavailable)
            ));
            continue;
        }
        assert_eq!(
            stored.secret_key_fingerprint,
            current.current_fingerprint().unwrap().as_str(),
            "every retained identity must rotate: {role:?}"
        );
        let encrypted = EncryptedSecret::from_parts(
            stored.secret_ciphertext,
            stored.secret_nonce,
            stored.secret_format_version,
            stored.secret_key_fingerprint,
        )
        .unwrap();
        assert_eq!(
            current
                .decrypt_current(SecretDomain::UserTotp(*id), &encrypted)
                .unwrap()
                .expose(),
            secret.expose()
        );
        let PasswordLoginResult::SecondFactorRequired(challenge) = auth
            .login_user_password(source, name, password)
            .await
            .unwrap()
        else {
            panic!("TOTP required for {role:?}")
        };
        let code = cyder_domain::auth::generate_manager_totp_code(
            secret.expose(),
            chrono::Utc::now().timestamp(),
        )
        .unwrap();
        let tokens = auth
            .verify_user_totp_challenge(source, challenge.challenge, &code)
            .await
            .unwrap();
        assert!(!tokens.access_token.is_empty());
    }
    assert_eq!(
        prepare_secrets_before_startup(&config, &mut startup)
            .unwrap()
            .manager_totp
            .state,
        if corrupt_manager {
            ManagerTotpPreparationState::UnavailablePreserved
        } else {
            ManagerTotpPreparationState::Current
        }
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn phase1_all_user_totp_rotate_before_previous_key_removal_sqlite() {
    let db = TestDatabase::new_sqlite_default("phase1-all-identity-totp-rotation.sqlite").await;
    assert_phase1_all_user_totp_rotate_before_previous_key_removal(db, false).await;
}

#[tokio::test]
#[ignore = "dedicated loopback PG17 cyder_database_refactor_phase1_test"]
async fn postgres17_phase1_all_user_totp_rotate_before_previous_key_removal() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    assert_phase1_all_user_totp_rotate_before_previous_key_removal(
        TestDatabase::new_postgres(&url).await,
        false,
    )
    .await;
}

#[tokio::test]
async fn phase1_corrupt_nonadmin_totp_preserves_failure_and_prepares_other_users() {
    let db = TestDatabase::new_sqlite_default("phase1-corrupt-nonadmin-totp.sqlite").await;
    assert_phase1_all_user_totp_rotate_before_previous_key_removal(db, true).await;
}
