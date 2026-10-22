#[path = "fixtures/database_refactor_phase1/mod.rs"]
mod fixture;
use cyder_database::{
    TestDatabase,
    api_key::{ApiKeyIssuance, ApiKeyRepository as AuthKeys},
    user::{
        CreateUserInput, CreateUserKeyInput, UpdateUserKeyInput, UserKeyRepository as Keys,
        UserRepository,
    },
};
use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
const NOW: i64 = 1_800_000_000_000;
async fn owner(db: &TestDatabase) -> i64 {
    UserRepository::create_source28_with_account(
        &db.runtime(),
        CreateUserInput {
            username: "key_owner".into(),
            nickname: "Key Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: NOW,
        },
    )
    .await
    .unwrap()
    .user
    .id()
}
fn input(user: i64) -> CreateUserKeyInput {
    CreateUserKeyInput {
        user_id: user,
        name: "Same name".into(),
        description: None,
        is_enabled: true,
        expires_at: None,
        created_at: NOW,
    }
}
fn change(revision: i64, enabled: bool, time: i64) -> UpdateUserKeyInput {
    UpdateUserKeyInput {
        expected_revision: revision,
        name: "Same name".into(),
        description: None,
        is_enabled: enabled,
        expires_at: None,
        updated_at: time,
    }
}
async fn rotation_clears_secret_and_keeps_identity(db: TestDatabase) {
    let runtime = db.runtime();
    let user = owner(&db).await;
    let key_id = runtime.id_generator().generate_id();
    let secret = "synthetic-initial-key";
    let encrypted = cyder_database::StoredSecretEnvelope::try_from_optional_parts(
        Some(vec![1; 32]),
        Some(vec![2; 24]),
        Some(1),
        Some("a".repeat(64)),
    )
    .unwrap()
    .unwrap();
    let key = Keys::issue(
        &runtime,
        input(user),
        &ApiKeyIssuance::new(key_id, secret, Some(encrypted)),
    )
    .await
    .unwrap();
    let stored = cyder_database::api_key::ApiKeyRepository::get_stored_secret(&runtime, key.id)
        .await
        .unwrap();
    assert_eq!(stored.credential_id, key.credential_id);
    assert_eq!(stored.key_mask, key.key_mask);
    let metadata = AuthKeys::get_reveal_metadata(&runtime, key.id)
        .await
        .unwrap();
    assert!(metadata.secret_tuple_complete);
    let auth = AuthKeys::get_by_id(&runtime, key.id).await.unwrap();
    assert_eq!(auth.user_id, user);
    assert_eq!(auth.credential_id, key.credential_id);
    assert_eq!(auth.key_mask, key.key_mask);
    assert_eq!(auth.name, "Same name");
    assert_eq!(AuthKeys::list_all_active(&runtime).await.unwrap().len(), 1);

    let same = Keys::issue(
        &runtime,
        input(user),
        &ApiKeyIssuance::new(
            runtime.id_generator().generate_id(),
            "synthetic-duplicate-name",
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(key.name, same.name);
    assert_ne!(key.id, same.id);
    let old_hash = cyder_domain::api_key::hash_api_key(secret);
    assert_eq!(
        Keys::get_by_hash(&runtime, &old_hash)
            .await
            .unwrap()
            .unwrap()
            .credential_id,
        key.credential_id
    );
    let first = ApiKeyIssuance::new(
        runtime.id_generator().generate_id(),
        "synthetic-rotation-a",
        None,
    );
    let second = ApiKeyIssuance::new(
        runtime.id_generator().generate_id(),
        "synthetic-rotation-b",
        None,
    );
    let (a, b) = tokio::join!(
        Keys::rotate_credential_for_user(&runtime, user, key.id, 0, &first, NOW + 1),
        Keys::rotate_credential_for_user(&runtime, user, key.id, 0, &second, NOW + 1)
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let rotated = a.ok().or(b.ok()).unwrap();
    assert_eq!(rotated.id, key.id);
    assert_ne!(rotated.credential_id, key.credential_id);
    assert_eq!(rotated.revision, 1);
    assert!(
        AuthKeys::get_by_hash(&runtime, &old_hash)
            .await
            .unwrap()
            .is_none()
    );
    let new_secret = if rotated.credential_id == first.id() {
        "synthetic-rotation-a"
    } else {
        "synthetic-rotation-b"
    };
    let new_hash = cyder_domain::api_key::hash_api_key(new_secret);
    let auth = AuthKeys::get_active_by_hash(&runtime, &new_hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(auth.id, key.id);
    assert_eq!(auth.user_id, user);
    assert_eq!(auth.credential_id, rotated.credential_id);
    assert_eq!(auth.revision, rotated.revision);
    assert_eq!(auth.key_mask, rotated.key_mask);

    assert!(
        Keys::get_by_hash(&runtime, &old_hash)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key_credential WHERE id={} AND api_key_id={} AND api_key_hash IS NULL AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_format_version IS NULL AND secret_key_fingerprint IS NULL AND revoked_at={}",
                key.credential_id,
                key.id,
                NOW + 1
            )
        ),
        ["1"]
    );
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT key_mask AS value FROM api_key_credential WHERE id={}",
                key.credential_id
            )
        ),
        [key.key_mask]
    );
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key_credential WHERE api_key_id={} AND revoked_at IS NULL",
                key.id
            )
        ),
        ["1"]
    );
    Keys::revoke(&runtime, key.id, 1, NOW + 2).await.unwrap();
    assert!(
        AuthKeys::get_by_hash(&runtime, &new_hash)
            .await
            .unwrap()
            .is_none()
    );
    assert!(AuthKeys::get_by_id(&runtime, key.id).await.is_err());

    assert!(Keys::get_for_user(&runtime, user, key.id).await.is_err());
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key WHERE id={} AND revoked_at={}",
                key.id,
                NOW + 2
            )
        ),
        ["1"]
    );
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key_credential WHERE api_key_id={} AND revoked_at IS NULL",
                key.id
            )
        ),
        ["0"]
    );
    runtime.close_and_drain().await;
}
async fn enablement_noop_overflow_and_masks(db: TestDatabase) {
    let runtime = db.runtime();
    let user = owner(&db).await;
    let id = runtime.id_generator().generate_id();
    let issuance = ApiKeyIssuance::new(id, "xy", None);
    let debug = format!("{issuance:?}");
    assert!(!debug.contains("xy"));
    let key = Keys::issue(&runtime, input(user), &issuance).await.unwrap();
    assert_eq!(key.key_mask, "x****");
    let disabled =
        Keys::update_metadata_for_user(&runtime, user, key.id, change(0, false, NOW + 1))
            .await
            .unwrap();
    assert!(!disabled.is_enabled);
    assert_eq!(disabled.credential_id, key.credential_id);
    assert_eq!(disabled.key_mask, key.key_mask);
    let hash = cyder_domain::api_key::hash_api_key("xy");
    let auth = AuthKeys::get_by_hash(&runtime, &hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(auth.credential_id, key.credential_id);
    assert!(matches!(
        cyder_domain::api_key::classify_api_key_authentication(&auth, NOW),
        cyder_domain::api_key::ApiKeyAuthenticationState::Disabled { .. }
    ));
    assert!(
        AuthKeys::get_active_by_hash(&runtime, &hash)
            .await
            .unwrap()
            .is_none()
    );

    assert!(
        Keys::get_by_hash(&runtime, &cyder_domain::api_key::hash_api_key("xy"))
            .await
            .unwrap()
            .is_some()
    );
    let enabled = Keys::update_metadata_for_user(&runtime, user, key.id, change(1, true, NOW + 2))
        .await
        .unwrap();
    assert!(enabled.is_enabled);
    assert_eq!(enabled.credential_id, key.credential_id);
    db.execute_batch(format!(
        "UPDATE api_key SET revision={} WHERE id={}",
        i64::MAX,
        key.id
    ))
    .await
    .unwrap();
    let before = fixture::rows(
        &db,
        &format!(
            "SELECT CAST(updated_at AS TEXT) AS value FROM api_key WHERE id={}",
            key.id
        ),
    );
    assert_eq!(
        Keys::update_metadata_for_user(&runtime, user, key.id, change(i64::MAX, true, NOW + 3))
            .await
            .unwrap()
            .revision,
        i64::MAX
    );
    assert_eq!(
        fixture::rows(
            &db,
            &format!(
                "SELECT CAST(updated_at AS TEXT) AS value FROM api_key WHERE id={}",
                key.id
            )
        ),
        before
    );
    assert!(
        Keys::update_metadata_for_user(&runtime, user, key.id, change(i64::MAX, false, NOW + 3))
            .await
            .is_err()
    );
    runtime.close_and_drain().await;
}
async fn reencrypt_compare_and_swap_preserves_key_identity(db: TestDatabase) {
    use cyder_database::startup::{
        DownstreamSecretRotation, StartupDatabaseConnection, with_startup_secret_transaction,
    };
    fn reencrypt(
        connection: &mut StartupDatabaseConnection,
        rotation: DownstreamSecretRotation,
    ) -> usize {
        with_startup_secret_transaction::<_, ()>(connection, |store| {
            Ok(store.rotate_downstream_secret(rotation)?)
        })
        .unwrap()
    }
    let runtime = db.runtime();
    let user = owner(&db).await;
    let envelope = |byte: u8| {
        cyder_database::StoredSecretEnvelope::try_from_optional_parts(
            Some(vec![byte; 32]),
            Some(vec![byte; 24]),
            Some(1),
            Some(format!("{byte:064x}")),
        )
        .unwrap()
        .unwrap()
    };
    let initial = envelope(1);
    let replacement = envelope(2);
    let secret = "synthetic-reencrypted-key";
    let key = Keys::issue(
        &runtime,
        input(user),
        &ApiKeyIssuance::new(
            runtime.id_generator().generate_id(),
            secret,
            Some(initial.clone()),
        ),
    )
    .await
    .unwrap();
    let hash = cyder_domain::api_key::hash_api_key(secret);
    let before = AuthKeys::get_by_hash(&runtime, &hash)
        .await
        .unwrap()
        .unwrap();
    let mut startup = cyder_database::startup::StartupDatabaseConnection::establish_phase1_with_currency_for_test(
        db.database_url(), std::time::Duration::from_secs(5), runtime.id_generator().as_ref(), AccountCurrency::Usd,
    ).unwrap();
    assert_eq!(
        reencrypt(
            &mut startup,
            DownstreamSecretRotation {
                id: key.id,
                expected: initial.clone(),
                replacement: replacement.clone(),
            }
        ),
        1
    );
    let after = AuthKeys::get_by_hash(&runtime, &hash)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            after.id,
            after.credential_id,
            after.revision,
            after.updated_at,
            after.key_mask
        ),
        (
            before.id,
            before.credential_id,
            before.revision,
            before.updated_at,
            before.key_mask
        )
    );
    assert_eq!(
        AuthKeys::get_stored_secret(&runtime, key.id)
            .await
            .unwrap()
            .envelope
            .key_fingerprint(),
        replacement.key_fingerprint()
    );
    assert_eq!(
        reencrypt(
            &mut startup,
            DownstreamSecretRotation {
                id: key.id,
                expected: initial,
                replacement: envelope(3),
            }
        ),
        0,
        "stale ciphertext cannot overwrite a completed reencryption"
    );
    let fresh = envelope(4);
    let rotated = Keys::rotate_credential_for_user(
        &runtime,
        user,
        key.id,
        0,
        &ApiKeyIssuance::new(
            runtime.id_generator().generate_id(),
            "synthetic-new-credential",
            Some(fresh.clone()),
        ),
        NOW + 1,
    )
    .await
    .unwrap();
    assert_eq!(
        reencrypt(
            &mut startup,
            DownstreamSecretRotation {
                id: key.id,
                expected: replacement,
                replacement: envelope(5),
            }
        ),
        0,
        "old observed ciphertext cannot overwrite a rotated credential"
    );
    let stored = AuthKeys::get_stored_secret(&runtime, key.id).await.unwrap();
    assert_eq!(stored.credential_id, rotated.credential_id);
    assert_eq!(stored.key_mask, rotated.key_mask);
    assert_eq!(stored.envelope.key_fingerprint(), fresh.key_fingerprint());
    drop(startup);
    runtime.close_and_drain().await;
}
async fn personal_key_writes_validate_millisecond_session_expiry(db: TestDatabase) {
    use cyder_database::operation_audit::UserKeyAudit;
    let runtime = db.runtime();
    let user = owner(&db).await;
    let epoch = fixture::rows(
        &db,
        &format!("SELECT credential_epoch AS value FROM users WHERE id={user}"),
    )[0]
    .clone();
    let session = runtime.id_generator().generate_id();
    db.execute_batch(format!("INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at,revoked_reason) VALUES({session},{user},'synthetic-session-{session}',0,'fixture-signing-key','{epoch}',{NOW},{NOW},{},{},NULL,NULL)", NOW + 10, NOW + 100)).await.unwrap();
    let source = || UserKeyAudit::Personal {
        user_id: user,
        session_id: session,
        credential_epoch: epoch.clone(),
    };
    let key = Keys::issue_with_audit_source(
        &runtime,
        input(user),
        &ApiKeyIssuance::new(
            runtime.id_generator().generate_id(),
            "synthetic-personal-key",
            None,
        ),
        source(),
    )
    .await
    .unwrap();
    let fresh_id = runtime.id_generator().generate_id();
    let mut expired_input = input(user);
    expired_input.created_at = NOW + 10;
    assert!(
        Keys::issue_with_audit_source(
            &runtime,
            expired_input,
            &ApiKeyIssuance::new(fresh_id, "synthetic-expired-session-key", None),
            source()
        )
        .await
        .is_err(),
        "session expiry equality is rejected in milliseconds"
    );
    assert!(AuthKeys::get_by_id(&runtime, fresh_id).await.is_err());
    assert!(
        Keys::rotate_credential_for_user_with_audit_source(
            &runtime,
            user,
            key.id,
            0,
            &ApiKeyIssuance::new(
                runtime.id_generator().generate_id(),
                "synthetic-expired-rotation",
                None
            ),
            NOW + 10,
            source()
        )
        .await
        .is_err()
    );
    assert!(
        Keys::revoke_with_audit_source(&runtime, key.id, 0, NOW + 10, source())
            .await
            .is_err()
    );
    let unchanged = AuthKeys::get_by_id(&runtime, key.id).await.unwrap();
    assert_eq!(unchanged.revision, 0);
    assert_eq!(unchanged.credential_id, key.credential_id);
    assert!(
        AuthKeys::get_by_hash(
            &runtime,
            &cyder_domain::api_key::hash_api_key("synthetic-personal-key")
        )
        .await
        .unwrap()
        .is_some()
    );
    runtime.close_and_drain().await;
}
macro_rules! paired {
    ($s:ident,$p:ident,$f:ident) => {
        #[tokio::test]
        async fn $s() {
            $f(
                TestDatabase::new_sqlite_phase1_for_test(concat!(stringify!($s), ".sqlite"), NOW)
                    .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $p() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            $f(TestDatabase::new_postgres_phase1_for_test(&url, NOW).await).await;
        }
    };
}
paired!(
    sqlite_key_rotation,
    postgres17_key_rotation,
    rotation_clears_secret_and_keeps_identity
);
paired!(
    sqlite_key_noop_mask,
    postgres17_key_noop_mask,
    enablement_noop_overflow_and_masks
);

paired!(
    sqlite_key_reencrypt_cas,
    postgres17_key_reencrypt_cas,
    reencrypt_compare_and_swap_preserves_key_identity
);

paired!(
    sqlite_personal_key_session_ms,
    postgres17_personal_key_session_ms,
    personal_key_writes_validate_millisecond_session_expiry
);
