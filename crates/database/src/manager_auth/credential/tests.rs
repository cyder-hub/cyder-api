use super::*;
use crate::TestDatabase;
use crate::manager_auth::{ManagerTotpRecoveryCode, NewManagerTotpRecoveryCode};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, connection::SimpleConnection,
    sql_types::Text,
};
use std::{env, sync::Arc};
use tokio::sync::Barrier;

const POSTGRES_SMOKE_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_SMOKE_DATABASE: &str = "cyder_schema_test";

#[derive(QueryableByName)]
struct DatabaseNameRow {
    #[diesel(sql_type = Text)]
    name: String,
}

fn new_credential(epoch: &str, now: i64) -> NewManagerCredential {
    NewManagerCredential {
        password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture".to_string(),
        credential_epoch: epoch.to_string(),
        now,
    }
}

fn new_session(jti: &str, epoch: &str, now: i64) -> NewManagerAuthInstance {
    NewManagerAuthInstance {
        id: crate::test_support::test_id_generator().generate_id(),
        manager_id: MANAGER_ID,
        manager_subject: MANAGER_SUBJECT.to_string(),
        current_refresh_jti: jti.to_string(),
        refresh_generation: super::super::INITIAL_REFRESH_GENERATION,
        session_version: super::super::INITIAL_SESSION_VERSION,
        signing_key_id: "a".repeat(64),
        credential_epoch: epoch.to_string(),
        created_at: now,
        last_rotated_at: now,
        idle_expires_at: now + 3_600,
        absolute_expires_at: now + 7_200,
        revoked_at: None,
        revoked_reason: None,
    }
}

fn totp_secret(step: i64, enabled_at: i64) -> ManagerTotpSecret {
    ManagerTotpSecret {
        secret_ciphertext: vec![1, 2, 3, 4],
        secret_nonce: vec![5; 24],
        secret_format_version: 1,
        secret_key_fingerprint: "b".repeat(64),
        last_accepted_step: step,
        enabled_at,
    }
}

fn recovery_codes(prefix: char, now: i64) -> Vec<NewManagerTotpRecoveryCode> {
    (0..RECOVERY_CODE_COUNT)
        .map(|index| NewManagerTotpRecoveryCode {
            code_id: format!("{prefix}{index:03}"),
            code_verifier: format!("$argon2id$v=19$m=8,t=1,p=1$fixture${prefix}{index:03}verifier"),
            created_at: now,
        })
        .collect()
}

async fn assert_lifecycle_state_unchanged(
    database: &DatabaseRuntime,
    expected_credential: &ManagerCredential,
    expected_recovery_codes: &[ManagerTotpRecoveryCode],
    expected_session: &ManagerAuthInstance,
    now: i64,
) {
    let credential = ManagerCredential::load(database)
        .await
        .expect("credential should load")
        .expect("credential should exist");
    assert!(
        credential == *expected_credential,
        "credential changes must roll back"
    );
    assert_eq!(
        ManagerTotpRecoveryCode::list(database)
            .await
            .expect("recovery codes should load"),
        expected_recovery_codes
    );
    let session = ManagerAuthInstance::get_instance(database, expected_session.id)
        .await
        .expect("session should load")
        .expect("session should remain");
    assert_eq!(
        session, *expected_session,
        "session mutation must roll back"
    );
    let active = ManagerAuthInstance::list_active_instances(database, now)
        .await
        .expect("active sessions should load");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, expected_session.id);
}

#[tokio::test]
async fn manager_credential_repository_covers_singleton_insert_load_and_epoch_cas() {
    let database =
        TestDatabase::new_sqlite_source16_default("manager-credential-repository.sqlite").await;
    let runtime = database.runtime();
    assert!(
        ManagerCredential::load(&runtime)
            .await
            .expect("load should succeed")
            .is_none()
    );

    let inserted = ManagerCredential::insert_once(
        &runtime,
        new_credential("018fa7d8-6a00-7c9a-8f7e-111111111111", 1_000),
    )
    .await
    .expect("first insert should succeed");
    assert_eq!(inserted.manager_id, MANAGER_ID);
    assert_eq!(inserted.manager_subject, MANAGER_SUBJECT);
    assert_ne!(inserted.password_verifier, "fixture-password");

    let duplicate = ManagerCredential::insert_once(
        &runtime,
        new_credential("018fa7d8-6a00-7c9a-8f7e-222222222222", 1_001),
    )
    .await;
    assert!(matches!(
        duplicate,
        Err(ManagerCredentialRepositoryError::AlreadyInitialized)
    ));

    let stale = ManagerCredential::rotate_if_epoch(
        &runtime,
        "018fa7d8-6a00-7c9a-8f7e-000000000000",
        RotatedManagerCredential {
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$rotated".to_string(),
            credential_epoch: "018fa7d8-6a00-7c9a-8f7e-333333333333".to_string(),
            now: 1_002,
        },
    )
    .await;
    assert!(matches!(
        stale,
        Err(ManagerCredentialRepositoryError::EpochConflict)
    ));

    let rotated = ManagerCredential::rotate_if_epoch(
        &runtime,
        &inserted.credential_epoch,
        RotatedManagerCredential {
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$rotated".to_string(),
            credential_epoch: "018fa7d8-6a00-7c9a-8f7e-333333333333".to_string(),
            now: 1_003,
        },
    )
    .await
    .expect("matching epoch should rotate");
    assert_eq!(rotated.created_at, 1_000);
    assert_eq!(rotated.updated_at, 1_003);
}

#[tokio::test]
async fn manager_credential_transaction_rolls_back_credential_and_revocation_on_session_failure() {
    let database =
        TestDatabase::new_sqlite_source16_default("manager-credential-transaction.sqlite").await;
    let runtime = database.runtime();
    let existing = ManagerAuthInstance::create_instance(
        &runtime,
        "duplicate-session-jti".to_string(),
        "a".repeat(64),
        "018fa7d8-6a00-7c9a-8f7e-444444444444".to_string(),
        1_000,
        4_600,
        8_200,
    )
    .await
    .expect("existing session should create");

    let result = ManagerCredential::bootstrap_with_session(
        &runtime,
        new_credential("018fa7d8-6a00-7c9a-8f7e-444444444444", 1_100),
        new_session(
            "duplicate-session-jti",
            "018fa7d8-6a00-7c9a-8f7e-444444444444",
            1_100,
        ),
        "credential_bootstrap",
    )
    .await;
    assert!(matches!(
        result,
        Err(ManagerCredentialRepositoryError::Storage(_))
    ));
    assert!(
        ManagerCredential::load(&runtime)
            .await
            .expect("load should succeed")
            .is_none()
    );

    let existing = ManagerAuthInstance::get_instance(&runtime, existing.id)
        .await
        .expect("session lookup should succeed")
        .expect("existing session should remain");
    assert_eq!(existing.revoked_at, None);
    assert_eq!(existing.revoked_reason, None);
}

#[tokio::test]
async fn manager_totp_step_cas_allows_only_one_concurrent_acceptance() {
    let database = TestDatabase::new_sqlite_source16_default("manager-totp-step-cas.sqlite").await;
    let runtime = database.runtime();
    let initial_epoch = "018fa7d8-6a00-7c9a-8f7e-111111111111";
    let enabled_epoch = "018fa7d8-6a00-7c9a-8f7e-222222222222";
    ManagerCredential::insert_once(&runtime, new_credential(initial_epoch, 1_000))
        .await
        .expect("credential should insert");
    ManagerCredential::install_totp_with_session(
        &runtime,
        initial_epoch,
        ExpectedManagerTotpState::Disabled,
        enabled_epoch,
        totp_secret(100, 1_010),
        recovery_codes('A', 1_010),
        new_session("enabled-session", enabled_epoch, 1_010),
        1_010,
        "totp_enrolled",
    )
    .await
    .expect("TOTP enrollment should succeed");

    let barrier = Arc::new(Barrier::new(3));
    let mut workers = Vec::new();
    for now in [1_020, 1_021] {
        let runtime = Arc::clone(&runtime);
        let barrier = Arc::clone(&barrier);
        workers.push(tokio::spawn(async move {
            barrier.wait().await;
            ManagerCredential::advance_totp_step_if_newer(&runtime, enabled_epoch, 101, now).await
        }));
    }
    barrier.wait().await;
    let mut results = Vec::new();
    for worker in workers {
        results.push(worker.await.expect("CAS worker should not panic"));
    }
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| {
                matches!(
                    result,
                    Err(ManagerCredentialRepositoryError::TotpStepConflict)
                )
            })
            .count(),
        1
    );

    let credential = ManagerCredential::load(&runtime)
        .await
        .expect("credential should load")
        .expect("credential should exist");
    assert_eq!(credential.totp_last_accepted_step, Some(101));
    for rejected_step in [100, 101] {
        assert!(matches!(
            ManagerCredential::advance_totp_step_if_newer(
                &runtime,
                enabled_epoch,
                rejected_step,
                1_030
            )
            .await,
            Err(ManagerCredentialRepositoryError::TotpStepConflict)
        ));
    }
}

#[tokio::test]
async fn manager_totp_lifecycle_transactions_replace_codes_epochs_and_sessions_atomically() {
    let database = TestDatabase::new_sqlite_source16_default("manager-totp-lifecycle.sqlite").await;
    let runtime = database.runtime();
    let initial_epoch = "018fa7d8-6a00-7c9a-8f7e-100000000000";
    let enabled_epoch = "018fa7d8-6a00-7c9a-8f7e-200000000000";
    let replaced_epoch = "018fa7d8-6a00-7c9a-8f7e-300000000000";
    let recovered_epoch = "018fa7d8-6a00-7c9a-8f7e-400000000000";
    let disabled_epoch = "018fa7d8-6a00-7c9a-8f7e-500000000000";

    ManagerCredential::insert_once(&runtime, new_credential(initial_epoch, 1_000))
        .await
        .expect("credential should insert");
    let old_session = ManagerAuthInstance::create_instance(
        &runtime,
        "pre-enrollment-session".to_string(),
        "a".repeat(64),
        initial_epoch.to_string(),
        1_001,
        4_601,
        8_201,
    )
    .await
    .expect("pre-enrollment session should create");

    let enrolled = ManagerCredential::install_totp_with_session(
        &runtime,
        initial_epoch,
        ExpectedManagerTotpState::Disabled,
        enabled_epoch,
        totp_secret(10, 1_010),
        recovery_codes('A', 1_010),
        new_session("enrolled-session", enabled_epoch, 1_010),
        1_010,
        "totp_enrolled",
    )
    .await
    .expect("enrollment transaction should succeed");
    assert_eq!(enrolled.revoked_sessions, 1);
    let enrolled_codes = ManagerTotpRecoveryCode::list(&runtime).await.unwrap();
    assert_eq!(enrolled_codes.len(), 10);
    assert_eq!(
        ManagerAuthInstance::get_instance(&runtime, old_session.id)
            .await
            .unwrap()
            .unwrap()
            .revoked_reason
            .as_deref(),
        Some("totp_enrolled")
    );

    let replaced = ManagerCredential::install_totp_with_session(
        &runtime,
        enabled_epoch,
        ExpectedManagerTotpState::Enabled,
        replaced_epoch,
        totp_secret(20, 1_020),
        recovery_codes('B', 1_020),
        new_session("replaced-session", replaced_epoch, 1_020),
        1_020,
        "totp_replaced",
    )
    .await
    .expect("replacement transaction should succeed");
    assert_eq!(replaced.revoked_sessions, 1);
    let replacement_codes = ManagerTotpRecoveryCode::list(&runtime).await.unwrap();
    assert_eq!(replacement_codes.len(), 10);
    assert!(
        replacement_codes
            .iter()
            .all(|code| code.code_id.starts_with('B'))
    );

    let consumed = ManagerCredential::consume_recovery_code_and_revoke_sessions(
        &runtime,
        replaced_epoch,
        "B000",
        &replacement_codes[0].code_verifier,
        1_030,
        "totp_recovery_started",
    )
    .await
    .expect("recovery start should consume exactly one verifier");
    assert_eq!(consumed.revoked_sessions, 1);
    assert_eq!(
        ManagerTotpRecoveryCode::list(&runtime).await.unwrap().len(),
        9
    );
    assert!(matches!(
        ManagerCredential::consume_recovery_code_and_revoke_sessions(
            &runtime,
            replaced_epoch,
            "B000",
            &replacement_codes[0].code_verifier,
            1_031,
            "totp_recovery_started",
        )
        .await,
        Err(ManagerCredentialRepositoryError::RecoveryCodeConflict)
    ));

    let recovered = ManagerCredential::install_totp_with_session(
        &runtime,
        replaced_epoch,
        ExpectedManagerTotpState::Enabled,
        recovered_epoch,
        totp_secret(30, 1_040),
        recovery_codes('C', 1_040),
        new_session("recovered-session", recovered_epoch, 1_040),
        1_040,
        "totp_recovery_completed",
    )
    .await
    .expect("recovery confirmation should succeed");
    assert_eq!(recovered.revoked_sessions, 0);
    assert_eq!(
        ManagerTotpRecoveryCode::list(&runtime).await.unwrap().len(),
        10
    );

    let disabled = ManagerCredential::disable_totp_with_session(
        &runtime,
        recovered_epoch,
        disabled_epoch,
        new_session("disabled-session", disabled_epoch, 1_050),
        1_050,
        "totp_disabled",
    )
    .await
    .expect("disable transaction should succeed");
    assert_eq!(disabled.revoked_sessions, 1);
    assert!(disabled.credential.totp_secret().is_none());
    assert!(
        ManagerTotpRecoveryCode::list(&runtime)
            .await
            .unwrap()
            .is_empty()
    );
    let active = ManagerAuthInstance::list_active_instances(&runtime, 1_050)
        .await
        .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].credential_epoch, disabled_epoch);
}

#[tokio::test]
async fn manager_totp_lifecycle_rolls_back_all_state_when_session_insert_fails() {
    let database = TestDatabase::new_sqlite_source16_default("manager-totp-rollback.sqlite").await;
    let runtime = database.runtime();
    let initial_epoch = "018fa7d8-6a00-7c9a-8f7e-600000000000";
    let enabled_epoch = "018fa7d8-6a00-7c9a-8f7e-700000000000";
    let failed_epoch = "018fa7d8-6a00-7c9a-8f7e-800000000000";
    ManagerCredential::insert_once(&runtime, new_credential(initial_epoch, 1_000))
        .await
        .expect("credential should insert");
    ManagerCredential::install_totp_with_session(
        &runtime,
        initial_epoch,
        ExpectedManagerTotpState::Disabled,
        enabled_epoch,
        totp_secret(40, 1_010),
        recovery_codes('D', 1_010),
        new_session("duplicate-jti", enabled_epoch, 1_010),
        1_010,
        "totp_enrolled",
    )
    .await
    .expect("initial enrollment should succeed");

    let failed = ManagerCredential::install_totp_with_session(
        &runtime,
        enabled_epoch,
        ExpectedManagerTotpState::Enabled,
        failed_epoch,
        totp_secret(50, 1_020),
        recovery_codes('E', 1_020),
        new_session("duplicate-jti", failed_epoch, 1_020),
        1_020,
        "totp_replaced",
    )
    .await;
    assert!(matches!(
        failed,
        Err(ManagerCredentialRepositoryError::Storage(_))
    ));

    let credential = ManagerCredential::load(&runtime).await.unwrap().unwrap();
    assert_eq!(credential.credential_epoch, enabled_epoch);
    assert_eq!(credential.totp_last_accepted_step, Some(40));
    let codes = ManagerTotpRecoveryCode::list(&runtime).await.unwrap();
    assert_eq!(codes.len(), 10);
    assert!(codes.iter().all(|code| code.code_id.starts_with('D')));
    let active = ManagerAuthInstance::list_active_instances(&runtime, 1_020)
        .await
        .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].current_refresh_jti, "duplicate-jti");
    assert_eq!(active[0].revoked_at, None);
}

#[tokio::test]
async fn manager_totp_lifecycle_rolls_back_at_every_sqlite_write_boundary() {
    let database =
        TestDatabase::new_sqlite_source16_default("manager-totp-write-boundary-rollback.sqlite")
            .await;
    let runtime = database.runtime();
    let initial_epoch = "018fa7d8-6a00-7c9a-8f7e-900000000000";
    let enabled_epoch = "018fa7d8-6a00-7c9a-8f7e-910000000000";
    ManagerCredential::insert_once(&runtime, new_credential(initial_epoch, 1_000))
        .await
        .expect("credential should insert");
    let installed = ManagerCredential::install_totp_with_session(
        &runtime,
        initial_epoch,
        ExpectedManagerTotpState::Disabled,
        enabled_epoch,
        totp_secret(60, 1_010),
        recovery_codes('F', 1_010),
        new_session("write-boundary-baseline", enabled_epoch, 1_010),
        1_010,
        "totp_enrolled",
    )
    .await
    .expect("baseline enrollment should succeed");
    let baseline_credential = installed.credential;
    let baseline_session = installed.session;
    let baseline_codes = ManagerTotpRecoveryCode::list(&runtime)
        .await
        .expect("baseline recovery codes should load");

    let install_failures = [
        (
            "fail_totp_credential_update",
            "CREATE TRIGGER fail_totp_credential_update
                     BEFORE UPDATE ON manager_credential
                     BEGIN SELECT RAISE(ABORT, 'blocked credential update'); END;",
        ),
        (
            "fail_old_recovery_delete",
            "CREATE TRIGGER fail_old_recovery_delete
                     BEFORE DELETE ON manager_totp_recovery_code
                     BEGIN SELECT RAISE(ABORT, 'blocked recovery delete'); END;",
        ),
        (
            "fail_new_recovery_insert",
            "CREATE TRIGGER fail_new_recovery_insert
                     BEFORE INSERT ON manager_totp_recovery_code
                     BEGIN SELECT RAISE(ABORT, 'blocked recovery insert'); END;",
        ),
        (
            "fail_session_revoke",
            "CREATE TRIGGER fail_session_revoke
                     BEFORE UPDATE OF revoked_at ON manager_auth_instance
                     BEGIN SELECT RAISE(ABORT, 'blocked session revoke'); END;",
        ),
        (
            "fail_new_session_insert",
            "CREATE TRIGGER fail_new_session_insert
                     BEFORE INSERT ON manager_auth_instance
                     BEGIN SELECT RAISE(ABORT, 'blocked session insert'); END;",
        ),
    ];
    for (index, (trigger, sql)) in install_failures.iter().enumerate() {
        database
            .execute_sqlite_batch(*sql)
            .await
            .expect("failure trigger should create");
        let new_epoch = format!("018fa7d8-6a00-7c9a-8f7e-92{index:010}");
        let result = ManagerCredential::install_totp_with_session(
            &runtime,
            enabled_epoch,
            ExpectedManagerTotpState::Enabled,
            &new_epoch,
            totp_secret(70 + index as i64, 1_020 + index as i64),
            recovery_codes('G', 1_020 + index as i64),
            new_session(
                &format!("failed-install-{index}"),
                &new_epoch,
                1_020 + index as i64,
            ),
            1_020 + index as i64,
            "totp_replaced",
        )
        .await;
        assert!(
            matches!(result, Err(ManagerCredentialRepositoryError::Storage(_))),
            "{trigger} must abort the complete install transaction"
        );
        database
            .execute_sqlite_batch(format!("DROP TRIGGER {trigger};"))
            .await
            .expect("failure trigger should drop");
        assert_lifecycle_state_unchanged(
            &runtime,
            &baseline_credential,
            &baseline_codes,
            &baseline_session,
            1_100,
        )
        .await;
    }

    let disable_failures = [
        (
            "fail_disable_credential",
            "CREATE TRIGGER fail_disable_credential
                     BEFORE UPDATE ON manager_credential
                     BEGIN SELECT RAISE(ABORT, 'blocked disable credential'); END;",
        ),
        (
            "fail_disable_recovery_delete",
            "CREATE TRIGGER fail_disable_recovery_delete
                     BEFORE DELETE ON manager_totp_recovery_code
                     BEGIN SELECT RAISE(ABORT, 'blocked disable recovery delete'); END;",
        ),
        (
            "fail_disable_session_revoke",
            "CREATE TRIGGER fail_disable_session_revoke
                     BEFORE UPDATE OF revoked_at ON manager_auth_instance
                     BEGIN SELECT RAISE(ABORT, 'blocked disable revoke'); END;",
        ),
        (
            "fail_disable_session_insert",
            "CREATE TRIGGER fail_disable_session_insert
                     BEFORE INSERT ON manager_auth_instance
                     BEGIN SELECT RAISE(ABORT, 'blocked disable session insert'); END;",
        ),
    ];
    for (index, (trigger, sql)) in disable_failures.iter().enumerate() {
        database
            .execute_sqlite_batch(*sql)
            .await
            .expect("failure trigger should create");
        let new_epoch = format!("018fa7d8-6a00-7c9a-8f7e-93{index:010}");
        let result = ManagerCredential::disable_totp_with_session(
            &runtime,
            enabled_epoch,
            &new_epoch,
            new_session(
                &format!("failed-disable-{index}"),
                &new_epoch,
                1_100 + index as i64,
            ),
            1_100 + index as i64,
            "totp_disabled",
        )
        .await;
        assert!(
            matches!(result, Err(ManagerCredentialRepositoryError::Storage(_))),
            "{trigger} must abort the complete disable transaction"
        );
        database
            .execute_sqlite_batch(format!("DROP TRIGGER {trigger};"))
            .await
            .expect("failure trigger should drop");
        assert_lifecycle_state_unchanged(
            &runtime,
            &baseline_credential,
            &baseline_codes,
            &baseline_session,
            1_200,
        )
        .await;
    }

    database
        .execute_sqlite_batch(
            "CREATE TRIGGER fail_recovery_session_revoke
                 BEFORE UPDATE OF revoked_at ON manager_auth_instance
                 BEGIN SELECT RAISE(ABORT, 'blocked recovery revoke'); END;",
        )
        .await
        .expect("failure trigger should create");
    let recovery_result = ManagerCredential::consume_recovery_code_and_revoke_sessions(
        &runtime,
        enabled_epoch,
        "F000",
        &baseline_codes[0].code_verifier,
        1_200,
        "totp_recovery_started",
    )
    .await;
    assert!(matches!(
        recovery_result,
        Err(ManagerCredentialRepositoryError::Storage(_))
    ));
    database
        .execute_sqlite_batch("DROP TRIGGER fail_recovery_session_revoke;")
        .await
        .expect("failure trigger should drop");
    assert_lifecycle_state_unchanged(
        &runtime,
        &baseline_credential,
        &baseline_codes,
        &baseline_session,
        1_300,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_manager_totp_repository_matches_sqlite_contract() {
    let database_url = env::var(POSTGRES_SMOKE_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_SMOKE_URL_ENV} must point to the dedicated PostgreSQL smoke database")
    });
    let mut setup = PgConnection::establish(&database_url)
        .expect("dedicated postgres smoke database should be reachable");
    let database_name = diesel::sql_query("SELECT current_database()::text AS name")
        .get_result::<DatabaseNameRow>(&mut setup)
        .expect("postgres database name should query")
        .name;
    assert_eq!(database_name, POSTGRES_SMOKE_DATABASE);
    setup
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("postgres smoke schema should reset");
    drop(setup);

    let database = TestDatabase::new_postgres_source16(&database_url).await;
    let runtime = database.runtime();
    let initial_epoch = "018fa7d8-6a00-7c9a-8f7e-a00000000000";
    let enabled_epoch = "018fa7d8-6a00-7c9a-8f7e-a10000000000";
    let replaced_epoch = "018fa7d8-6a00-7c9a-8f7e-a20000000000";
    let disabled_epoch = "018fa7d8-6a00-7c9a-8f7e-a30000000000";
    ManagerCredential::insert_once(&runtime, new_credential(initial_epoch, 2_000))
        .await
        .expect("postgres credential should insert");
    ManagerAuthInstance::create_instance(
        &runtime,
        "postgres-pre-enrollment".to_string(),
        "a".repeat(64),
        initial_epoch.to_string(),
        2_001,
        5_601,
        9_201,
    )
    .await
    .expect("postgres pre-enrollment session should create");

    let enrolled = ManagerCredential::install_totp_with_session(
        &runtime,
        initial_epoch,
        ExpectedManagerTotpState::Disabled,
        enabled_epoch,
        totp_secret(100, 2_010),
        recovery_codes('H', 2_010),
        new_session("postgres-enrolled", enabled_epoch, 2_010),
        2_010,
        "totp_enrolled",
    )
    .await
    .expect("postgres enrollment should succeed");
    assert_eq!(enrolled.revoked_sessions, 1);
    let postgres_enrolled_codes = ManagerTotpRecoveryCode::list(&runtime).await.unwrap();
    assert_eq!(postgres_enrolled_codes.len(), 10);
    ManagerCredential::advance_totp_step_if_newer(&runtime, enabled_epoch, 101, 2_020)
        .await
        .expect("postgres step CAS should advance");
    assert!(matches!(
        ManagerCredential::advance_totp_step_if_newer(&runtime, enabled_epoch, 101, 2_021,).await,
        Err(ManagerCredentialRepositoryError::TotpStepConflict)
    ));

    let recovery = ManagerCredential::consume_recovery_code_and_revoke_sessions(
        &runtime,
        enabled_epoch,
        "H000",
        &postgres_enrolled_codes[0].code_verifier,
        2_030,
        "totp_recovery_started",
    )
    .await
    .expect("postgres recovery start should consume and revoke");
    assert_eq!(recovery.revoked_sessions, 1);
    assert_eq!(
        ManagerTotpRecoveryCode::list(&runtime).await.unwrap().len(),
        9
    );

    let replaced = ManagerCredential::install_totp_with_session(
        &runtime,
        enabled_epoch,
        ExpectedManagerTotpState::Enabled,
        replaced_epoch,
        totp_secret(102, 2_040),
        recovery_codes('J', 2_040),
        new_session("postgres-replaced", replaced_epoch, 2_040),
        2_040,
        "totp_recovery_completed",
    )
    .await
    .expect("postgres replacement should succeed");
    assert_eq!(replaced.revoked_sessions, 0);
    assert_eq!(
        ManagerTotpRecoveryCode::list(&runtime).await.unwrap().len(),
        10
    );

    let disabled = ManagerCredential::disable_totp_with_session(
        &runtime,
        replaced_epoch,
        disabled_epoch,
        new_session("postgres-disabled", disabled_epoch, 2_050),
        2_050,
        "totp_disabled",
    )
    .await
    .expect("postgres disable should succeed");
    assert_eq!(disabled.revoked_sessions, 1);
    assert!(disabled.credential.totp_secret().is_none());
    assert!(
        ManagerTotpRecoveryCode::list(&runtime)
            .await
            .unwrap()
            .is_empty()
    );
    let active = ManagerAuthInstance::list_active_instances(&runtime, 2_050)
        .await
        .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].credential_epoch, disabled_epoch);
    drop(database);

    let mut cleanup = PgConnection::establish(&database_url)
        .expect("dedicated postgres smoke database should remain reachable");
    cleanup
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("postgres smoke schema should clean up");
}
