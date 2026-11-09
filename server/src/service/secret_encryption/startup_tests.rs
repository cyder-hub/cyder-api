use super::*;
use cyder_database::{
    TestDatabase,
    runtime::DatabaseBackendKind,
    test_support::fresh::{OwnedPostgres, rows, snapshot},
};

const KEY_A: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const KEY_B: &str = "101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";
const KEY_C: &str = "202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f";
const TOTP: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

fn config(
    current: &str,
    previous: Option<&str>,
    mode: DownstreamSecretMode,
) -> SecretEncryptionConfig {
    serde_yaml::from_str(&format!(
        "encryption_key: '{current}'\nprevious_encryption_key: {}\ndownstream_mode: {}\n",
        previous
            .map(|key| format!("'{key}'"))
            .unwrap_or_else(|| "null".into()),
        if mode == DownstreamSecretMode::OneTime {
            "one_time"
        } else {
            "recoverable"
        }
    ))
    .unwrap()
}
fn service(key: &str) -> SecretEncryptionService {
    SecretEncryptionService::from_config(&config(key, None, DownstreamSecretMode::Recoverable))
}
fn seal(key: &str, domain: SecretDomain, value: &str) -> EncryptedSecret {
    service(key)
        .encrypt_current(domain, &SensitiveSecret::new(value.into()))
        .unwrap()
}
fn prepare(
    db: &TestDatabase,
    cfg: &SecretEncryptionConfig,
) -> Result<SecretPreparationSummary, SecretPreparationError> {
    prepare_secrets_before_startup(cfg, &mut db.startup_connection())
}
fn binary(db: &TestDatabase, value: &[u8]) -> String {
    let hex = hex_lower(value);
    if db.backend() == DatabaseBackendKind::Postgres {
        format!("decode('{hex}','hex')")
    } else {
        format!("X'{hex}'")
    }
}
async fn fixture(postgres: bool) -> (Option<OwnedPostgres>, TestDatabase) {
    if postgres {
        let owner = OwnedPostgres::new();
        let db = TestDatabase::new_postgres(owner.url()).await;
        (Some(owner), db)
    } else {
        (
            None,
            TestDatabase::new_sqlite_default("native-secret.sqlite").await,
        )
    }
}
async fn owners(db: &TestDatabase) {
    for (id, role) in [(7, "admin"), (8, "manager"), (9, "user")] {
        db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({id},'secret_{id}','Secret {id}',TRUE,0,10,10,'{role}','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','{}',1)",uuid::Uuid::new_v4())).await.unwrap();
    }
    use cyder_database::provider::{NewProvider, ProviderRepository};
    use cyder_domain::{
        channel::{ChannelConfig, ChannelType, KnownApiRootConfig},
        enums::ProviderApiKeyMode,
    };
    ProviderRepository::create(
        db,
        &NewProvider {
            id: 1,
            provider_key: "secret-provider".into(),
            name: "Secret Provider".into(),
            is_enabled: true,
            created_at: 10,
            updated_at: 10,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        },
    )
    .await
    .unwrap();
}
async fn downstream(db: &TestDatabase, id: i64, key: &str, corrupt: bool) -> EncryptedSecret {
    let mut secret = seal(
        key,
        SecretDomain::DownstreamApiKey(id),
        "downstream-synthetic-secret",
    );
    if corrupt {
        secret.ciphertext[0] ^= 1;
    }
    db.execute_batch(format!("INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES({id},9,'Key {id}',TRUE,0,10,10); INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,secret_ciphertext,secret_nonce,secret_key_fingerprint,created_at) VALUES({},{id},'{}','key****mask',{},{},'{}',10)",id+100,format!("{id:064x}"),binary(db,secret.ciphertext()),binary(db,secret.nonce()),secret.key_fingerprint().as_str())).await.unwrap();
    secret
}
async fn provider(db: &TestDatabase, id: i64, key: &str, fault: u8) {
    let mut secret = seal(
        key,
        SecretDomain::ProviderApiKey(if fault == 4 { id + 1 } else { id }),
        " provider-synthetic-secret ",
    );
    if fault == 1 {
        secret.ciphertext[0] ^= 1;
    }
    let hmac = if fault == 2 {
        "0".repeat(64)
    } else {
        service(key)
            .provider_secret_fingerprint(
                1,
                &SensitiveSecret::new(" provider-synthetic-secret ".into()),
            )
            .unwrap()
            .as_str()
            .into()
    };
    db.execute_batch(format!("INSERT INTO provider_credential(id,provider_id,description,key_mask,secret_ciphertext,secret_nonce,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form,revision) VALUES({id},1,'saved description','provider****mask',{},{},'{}','{hmac}',FALSE,10,20,'API_KEY',7)",binary(db,secret.ciphertext()),binary(db,secret.nonce()),secret.key_fingerprint().as_str())).await.unwrap();
}
async fn totp(db: &TestDatabase, user: i64, key: &str, fault: u8) -> EncryptedSecret {
    let mut secret = seal(
        key,
        SecretDomain::UserTotp(user),
        if fault == 2 {
            "invalid-synthetic-totp"
        } else {
            TOTP
        },
    );
    if fault == 1 {
        secret.ciphertext[0] ^= 1;
    }
    db.execute_batch(format!("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_key_fingerprint,last_accepted_step,enabled_at) VALUES({user},{},{},'{}',123456,10); INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier) VALUES({user},'ABCD','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture')",binary(db,secret.ciphertext()),binary(db,secret.nonce()),secret.key_fingerprint().as_str())).await.unwrap();
    secret
}
async fn policy(db: &TestDatabase, user: i64, key: &str, fault: u8) {
    use cyder_domain::sensitive_content::{
        ExactRuleDraft, PolicyDraft, Replacement, RuleAction, SensitivePolicy,
    };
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
    let value = if fault == 2 {
        "invalid-policy-synthetic-secret".into()
    } else {
        serde_json::to_string(&policy.stored_body()).unwrap()
    };
    let mut secret = seal(
        key,
        SecretDomain::UserSensitiveContentPolicy {
            user_id: user,
            policy_revision: 3,
        },
        &value,
    );
    if fault == 1 {
        secret.ciphertext[0] ^= 1;
    }
    db.execute_batch(format!("INSERT INTO user_sensitive_content_policy(user_id,policy_revision,ciphertext,nonce,key_fingerprint,created_at,updated_at) VALUES({user},3,{},{},'{}',10,20)",binary(db,secret.ciphertext()),binary(db,secret.nonce()),secret.key_fingerprint().as_str())).await.unwrap();
}
fn open(domain: SecretDomain, secret: StoredSecretEnvelope) -> SensitiveSecret {
    service(KEY_A)
        .decrypt_current(
            domain,
            &EncryptedSecret::from_stored_envelope(secret).unwrap(),
        )
        .unwrap()
}

async fn all_domains(db: &TestDatabase) {
    owners(db).await;
    downstream(db, 10, KEY_B, false).await;
    downstream(db, 20, KEY_A, false).await;
    let unknown = downstream(db, 30, KEY_C, false).await;
    let corrupt = downstream(db, 40, KEY_B, true).await;
    provider(db, 41, KEY_B, 0).await;
    provider(db, 42, KEY_A, 0).await;
    for (user, key) in [(7, KEY_A), (8, KEY_B), (9, KEY_B)] {
        totp(db, user, key, 0).await;
    }
    db.execute_batch(format!("UPDATE users SET is_enabled=FALSE,revision=1,credential_revision=2,credential_epoch='{}',updated_at=20 WHERE id=8",uuid::Uuid::new_v4())).await.unwrap();
    policy(db, 7, KEY_B, 0).await;
    policy(db, 9, KEY_A, 0).await;
    let before = snapshot(db);
    let cfg = config(KEY_A, Some(KEY_B), DownstreamSecretMode::Recoverable);
    let summary = prepare(db, &cfg).unwrap();
    assert_eq!(
        summary.downstream,
        SecretRotationSummary {
            current: 1,
            rotated: 1,
            unavailable_preserved: 2
        }
    );
    assert_eq!(
        summary.provider,
        SecretRotationSummary {
            current: 1,
            rotated: 1,
            unavailable_preserved: 0
        }
    );
    assert_eq!(summary.user_totp.state, UserTotpPreparationState::Rotated);
    assert_eq!(
        summary.sensitive_content,
        SecretRotationSummary {
            current: 1,
            rotated: 1,
            unavailable_preserved: 0
        }
    );
    assert!(!cfg.has_previous_encryption_key());
    let after = snapshot(db);
    for (table, old) in &before {
        if ![
            "api_key_credential",
            "provider_credential",
            "user_totp",
            "user_sensitive_content_policy",
        ]
        .contains(&table.as_str())
        {
            assert_eq!(&after[table], old, "{table}");
        }
    }
    assert_eq!(
        rows(
            db,
            "SELECT revision || ':' || created_at || ':' || updated_at || ':' || description || ':' || key_mask AS value FROM provider_credential WHERE id=41"
        ),
        ["7:10:20:saved description:provider****mask"]
    );
    assert_eq!(
        rows(
            db,
            "SELECT user_id || ':' || last_accepted_step || ':' || enabled_at AS value FROM user_totp ORDER BY user_id"
        ),
        ["7:123456:10", "8:123456:10", "9:123456:10"]
    );
    assert_eq!(
        rows(
            db,
            "SELECT user_id || ':' || policy_revision || ':' || created_at || ':' || updated_at AS value FROM user_sensitive_content_policy ORDER BY user_id"
        ),
        ["7:3:10:20", "9:3:10:20"]
    );
    with_startup_secret_transaction::<_, PersistenceError>(&mut db.startup_connection(), |store| {
        for row in store.load_downstream_secrets()? {
            let StoredSecretEnvelopeState::Complete(saved) = row.secret else {
                panic!("complete")
            };
            match row.id {
                30 => assert_eq!(saved, unknown.to_stored_envelope()),
                40 => assert_eq!(saved, corrupt.to_stored_envelope()),
                id => assert_eq!(
                    open(SecretDomain::DownstreamApiKey(id), saved).expose(),
                    "downstream-synthetic-secret"
                ),
            }
        }
        for row in store.load_provider_secrets()? {
            let StoredProviderSecretEnvelopeState::Complete(saved) = row.secret else {
                panic!("complete")
            };
            assert_eq!(row.revision, 7);
            let plain = open(SecretDomain::ProviderApiKey(row.id), saved.secret().clone());
            assert_eq!(plain.expose(), " provider-synthetic-secret ");
            assert_eq!(
                saved.hmac(),
                service(KEY_A)
                    .provider_secret_fingerprint(1, &plain)
                    .unwrap()
                    .as_str()
            );
        }
        for row in store.load_user_totp_secrets_after(0, 64)? {
            let StoredSecretEnvelopeState::Complete(saved) = row.secret else {
                panic!("complete")
            };
            assert_eq!(
                open(SecretDomain::UserTotp(row.user_id), saved).expose(),
                TOTP
            );
        }
        for row in store.load_sensitive_content_policies_after(0)? {
            let plain = open(
                SecretDomain::UserSensitiveContentPolicy {
                    user_id: row.user_id,
                    policy_revision: row.policy_revision,
                },
                row.secret,
            );
            assert!(
                !cyder_domain::sensitive_content::SensitivePolicy::decode(
                    plain.expose().as_bytes()
                )
                .unwrap()
                .is_enabled()
            );
        }
        Ok(())
    })
    .unwrap();
    let again = prepare(db, &cfg).unwrap();
    assert_eq!(
        again.downstream,
        SecretRotationSummary {
            current: 2,
            rotated: 0,
            unavailable_preserved: 2
        }
    );
    assert_eq!(again.provider.current, 2);
    assert_eq!(again.sensitive_content.current, 2);
    assert_eq!(again.user_totp.state, UserTotpPreparationState::Current);
    assert_eq!(snapshot(db), after);
}
async fn one_time(db: &TestDatabase) {
    owners(db).await;
    downstream(db, 10, KEY_B, false).await;
    let cfg = config(KEY_A, Some(KEY_B), DownstreamSecretMode::OneTime);
    assert_eq!(prepare(db, &cfg).unwrap().downstream.rotated, 1);
    assert!(!cfg.has_previous_encryption_key());
    let service = SecretEncryptionService::from_config(&cfg);
    assert!(!service.can_reveal(
        true,
        service.current_fingerprint().map(KeyFingerprint::as_str)
    ));
}
async fn provider_failures(db: &TestDatabase) {
    owners(db).await;
    downstream(db, 10, KEY_B, false).await;
    totp(db, 7, KEY_B, 0).await;
    for (index, (fault, key, reason)) in [
        (1, KEY_B, "decrypt_failed"),
        (2, KEY_B, "hmac_mismatch"),
        (3, KEY_C, "unknown_key"),
        (4, KEY_A, "decrypt_failed"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = 41 + index as i64;
        provider(db, id, key, fault).await;
        let before = snapshot(db);
        let cfg = config(KEY_A, Some(KEY_B), DownstreamSecretMode::Recoverable);
        let error = prepare(db, &cfg).unwrap_err();
        assert!(
            matches!(error,SecretPreparationError::Provider{id:actual,provider_id:1,reason:r} if r==reason && actual==id)
        );
        assert!(!format!("{error:?} {error}").contains("provider-synthetic-secret"));
        assert_eq!(snapshot(db), before);
        assert!(cfg.has_previous_encryption_key());
        cyder_database::provider::ProviderCredentialRepository::delete(db, 1, id, 7)
            .await
            .unwrap();
    }
    provider(db, 99, KEY_B, 0).await;
    let cfg = config(KEY_A, Some(KEY_B), DownstreamSecretMode::Recoverable);
    assert_eq!(prepare(db, &cfg).unwrap().provider.rotated, 1);
    assert!(!cfg.has_previous_encryption_key());
}
async fn sensitive_failures(db: &TestDatabase) {
    owners(db).await;
    downstream(db, 10, KEY_B, false).await;
    provider(db, 41, KEY_B, 0).await;
    totp(db, 8, KEY_B, 0).await;
    for (fault, key, reason) in [
        (1, KEY_B, "decrypt_failed"),
        (2, KEY_B, "invalid_policy"),
        (0, KEY_C, "unknown_key"),
    ] {
        policy(db, 7, key, fault).await;
        let before = snapshot(db);
        let cfg = config(KEY_A, Some(KEY_B), DownstreamSecretMode::Recoverable);
        let error = prepare(db, &cfg).unwrap_err();
        assert!(
            matches!(error,SecretPreparationError::SensitivePolicy{user_id:7,reason:r} if r==reason)
        );
        assert!(!format!("{error:?} {error}").contains("invalid-policy-synthetic-secret"));
        assert_eq!(snapshot(db), before);
        assert!(cfg.has_previous_encryption_key());
        db.execute_batch("DELETE FROM user_sensitive_content_policy WHERE user_id=7")
            .await
            .unwrap();
    }
}
async fn unavailable_totp(db: &TestDatabase) {
    owners(db).await;
    downstream(db, 10, KEY_B, false).await;
    for (fault, key, reason) in [
        (1, KEY_A, UserTotpPreparationFailure::DecryptFailed),
        (2, KEY_B, UserTotpPreparationFailure::InvalidSecret),
        (0, KEY_C, UserTotpPreparationFailure::UnknownKey),
    ] {
        let old = totp(db, 7, key, fault).await;
        totp(db, 8, KEY_B, 0).await;
        let before = snapshot(db);
        let cfg = config(KEY_A, Some(KEY_B), DownstreamSecretMode::Recoverable);
        let summary = prepare(db, &cfg).unwrap();
        assert_eq!(
            summary.user_totp.state,
            UserTotpPreparationState::UnavailablePreserved
        );
        assert_eq!(summary.user_totp.failure, Some(reason));
        assert_eq!(
            snapshot(db)["user_totp_recovery_code"],
            before["user_totp_recovery_code"]
        );
        with_startup_secret_transaction::<_, PersistenceError>(
            &mut db.startup_connection(),
            |store| {
                let saved = store.load_user_totp_secrets_after(0, 64)?;
                let row = saved.iter().find(|r| r.user_id == 7).unwrap();
                assert_eq!(
                    row.secret,
                    StoredSecretEnvelopeState::Complete(old.to_stored_envelope())
                );
                assert_eq!((row.last_accepted_step, row.enabled_at), (123456, 10));
                let other = saved.into_iter().find(|r| r.user_id == 8).unwrap();
                let StoredSecretEnvelopeState::Complete(secret) = other.secret else {
                    panic!("complete")
                };
                assert_eq!(open(SecretDomain::UserTotp(8), secret).expose(), TOTP);
                Ok(())
            },
        )
        .unwrap();
        assert!(!cfg.has_previous_encryption_key());
        db.execute_batch("DELETE FROM user_totp_recovery_code; DELETE FROM user_totp")
            .await
            .unwrap();
    }
}
async fn stale_cas(db: &TestDatabase) {
    owners(db).await;
    let old = downstream(db, 10, KEY_B, false).await;
    let old_totp = totp(db, 7, KEY_B, 0).await;
    let replacement = seal(KEY_A, SecretDomain::DownstreamApiKey(10), "replacement");
    let before = snapshot(db);
    with_startup_secret_transaction::<_, PersistenceError>(&mut db.startup_connection(), |store| {
        let mut stale = old.clone();
        stale.ciphertext[0] ^= 1;
        assert_eq!(
            store.rotate_downstream_secret(DownstreamSecretRotation {
                id: 10,
                expected: stale.to_stored_envelope(),
                replacement: replacement.to_stored_envelope()
            })?,
            0
        );
        assert_eq!(
            store.rotate_user_totp_secret(UserTotpSecretRotation {
                user_id: 7,
                expected: old_totp.to_stored_envelope(),
                expected_last_accepted_step: 123455,
                expected_enabled_at: 10,
                replacement: seal(KEY_A, SecretDomain::UserTotp(7), TOTP).to_stored_envelope()
            })?,
            0
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(snapshot(db), before);
}
async fn sql_failure(db: &TestDatabase) {
    owners(db).await;
    downstream(db, 10, KEY_B, false).await;
    totp(db, 7, KEY_B, 0).await;
    provider(db, 41, KEY_B, 0).await;
    let mut startup = db.startup_connection();
    if db.backend() == DatabaseBackendKind::Postgres {
        db.execute_batch("CREATE FUNCTION secret_rotation_fail() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic write failure'; END $$; CREATE TRIGGER secret_rotation_fail BEFORE UPDATE ON provider_credential FOR EACH ROW EXECUTE FUNCTION secret_rotation_fail()").await.unwrap();
    } else {
        db.execute_batch("CREATE TRIGGER secret_rotation_fail BEFORE UPDATE ON provider_credential BEGIN SELECT RAISE(ABORT,'synthetic write failure'); END").await.unwrap();
    }
    let before = snapshot(db);
    let cfg = config(KEY_A, Some(KEY_B), DownstreamSecretMode::Recoverable);
    assert!(prepare_secrets_before_startup(&cfg, &mut startup).is_err());
    assert_eq!(snapshot(db), before);
    assert!(cfg.has_previous_encryption_key());
}
macro_rules! both {
    ($sqlite:ident,$postgres:ident,$body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let (_owner, db) = fixture(false).await;
            $body(&db).await;
            db.runtime().close_and_drain().await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL resource; run serially"]
        async fn $postgres() {
            let (_owner, db) = fixture(true).await;
            $body(&db).await;
            db.runtime().close_and_drain().await;
        }
    };
}
both!(
    sqlite_all_domains_rotate,
    postgres_all_domains_rotate,
    all_domains
);
both!(
    sqlite_one_time_rotation,
    postgres_one_time_rotation,
    one_time
);
both!(
    sqlite_provider_failures_rollback,
    postgres_provider_failures_rollback,
    provider_failures
);
both!(
    sqlite_sensitive_failures_rollback,
    postgres_sensitive_failures_rollback,
    sensitive_failures
);
both!(
    sqlite_unavailable_totp_preserved,
    postgres_unavailable_totp_preserved,
    unavailable_totp
);
both!(sqlite_stale_cas, postgres_stale_cas, stale_cas);
both!(
    sqlite_sql_failure_rollback,
    postgres_sql_failure_rollback,
    sql_failure
);
