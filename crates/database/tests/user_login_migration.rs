#[path = "fixtures/user_login_baseline/mod.rs"]
mod fixture;

use cyder_database::{CandidateFailure, TestDatabase};
use cyder_domain::credit::AccountCurrency;

use fixture::foundation::accounting::snapshot::rows;

const NOW_MS: i64 = 1_800_000_000_000;

fn original_user_rows(database: &TestDatabase) -> Vec<String> {
    rows(
        database,
        "SELECT CAST(id AS TEXT) || ':' || username || ':' || nickname || ':' || CASE WHEN is_enabled THEN '1' ELSE '0' END || ':' || COALESCE(CAST(rate_limit_rpm AS TEXT),'~') || ':' || COALESCE(CAST(max_concurrent_requests AS TEXT),'~') || ':' || CAST(revision AS TEXT) || ':' || CAST(created_at AS TEXT) || ':' || CAST(updated_at AS TEXT) AS value FROM users ORDER BY username",
    )
}

fn totp_envelope(database: &TestDatabase, migrated: bool) -> Vec<String> {
    let (cipher, nonce, version, fingerprint, step, enabled, table) = if migrated {
        (
            "secret_ciphertext",
            "secret_nonce",
            "secret_format_version",
            "secret_key_fingerprint",
            "last_accepted_step",
            "enabled_at",
            "user_totp",
        )
    } else {
        (
            "totp_secret_ciphertext",
            "totp_secret_nonce",
            "totp_secret_format_version",
            "totp_secret_key_fingerprint",
            "totp_last_accepted_step",
            "totp_enabled_at",
            "manager_credential",
        )
    };
    let hex = |column: &str| match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => format!("lower(hex({column}))"),
        cyder_database::runtime::DatabaseBackendKind::Postgres => format!("encode({column},'hex')"),
    };
    rows(
        database,
        &format!(
            "SELECT {} || ':' || {} || ':' || CAST({version} AS TEXT) || ':' || {fingerprint} || ':' || CAST({step} AS TEXT) || ':' || CAST({enabled} AS TEXT) AS value FROM {table} WHERE {cipher} IS NOT NULL",
            hex(cipher),
            hex(nonce)
        ),
    )
}

async fn assert_retained_upgrade(database: &TestDatabase, currency: AccountCurrency) {
    fixture::install(database, fixture::Case::retained()).await;
    let source = fixture::source_graph(database);
    let original_users = original_user_rows(database);
    let original_auth = fixture::auth_snapshot(database);
    let original_totp = totp_envelope(database, false);
    let original_wallets = fixture::user_wallets(database);
    assert!(
        database
            .apply_candidate_user_login(currency, NOW_MS, CandidateFailure::None)
            .unwrap()
    );
    let markers = fixture::foundation::markers(database);
    assert_eq!(markers.len(), 18);
    assert_eq!(markers.last().unwrap(), "20260928120000");
    assert!(
        !database
            .apply_candidate_user_login(currency, NOW_MS, CandidateFailure::None)
            .unwrap()
    );

    let candidate = fixture::source_graph(database);
    for (table, original) in &source {
        if [
            "users",
            "credit_account",
            "credit_balance_projection",
            "manager_credential",
            "manager_auth_instance",
            "manager_totp_recovery_code",
        ]
        .contains(&table.as_str())
        {
            continue;
        }
        assert_eq!(
            candidate.get(table),
            Some(original),
            "original {table} changed"
        );
    }
    for table in ["credit_account", "credit_balance_projection"] {
        let before = &source[table].1;
        let after = &candidate[table].1;
        assert_eq!(
            after.len(),
            before.len() + 1,
            "only the admin {table} row may be added"
        );
        for row in before {
            assert!(after.contains(row), "original {table} row changed: {row}");
        }
    }
    let users_after = original_user_rows(database);
    assert_eq!(users_after.len(), original_users.len() + 1);
    for user in &original_users {
        assert!(
            users_after.contains(user),
            "historical User identity changed: {user}"
        );
    }
    assert_eq!(
        fixture::user_wallets(database).len(),
        original_wallets.len() + 1
    );
    for wallet in &original_wallets {
        assert!(
            fixture::user_wallets(database).contains(wallet),
            "historical wallet changed: {wallet}"
        );
    }
    assert!(fixture::user_wallets(database).contains(&format!("admin:{}:0", currency.as_str())));
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users WHERE role='admin' AND is_enabled AND credential_revision=1 AND password_verifier IS NOT NULL"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users WHERE role='user' AND password_verifier IS NULL AND credential_revision=0 AND credential_created_at IS NULL AND credential_updated_at IS NULL"
        ),
        [original_users.len().to_string()]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session"
        ),
        ["0"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp WHERE binding_version='LEGACY_MANAGER_V1' AND last_accepted_step=123456 AND enabled_at=1600000000"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT code_id AS value FROM user_totp_recovery_code"
        ),
        ["AB10"]
    );
    assert_eq!(totp_envelope(database, true), original_totp);
    let verifier = rows(
        database,
        "SELECT password_verifier || ':' || credential_epoch || ':' || CAST(credential_created_at AS TEXT) || ':' || CAST(credential_updated_at AS TEXT) AS value FROM users WHERE role='admin'",
    );
    assert!(verifier[0].starts_with(original_auth["credential"][0].split(':').next().unwrap()));
    assert!(verifier[0].ends_with(":1500000000:1700000000"));
    let totp_hex = match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            "SELECT lower(hex(secret_ciphertext)) AS value FROM user_totp"
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            "SELECT encode(secret_ciphertext,'hex') AS value FROM user_totp"
        }
    };
    assert!(original_auth["credential"][0].contains(&rows(database, totp_hex)[0]));
    let retired = match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            "SELECT name AS value FROM sqlite_master WHERE type='table' AND name LIKE 'manager_%'"
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            "SELECT table_name AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_name LIKE 'manager_%'"
        }
    };
    assert!(rows(database, retired).is_empty());
    assert_candidate_constraints(database).await;
    database.runtime().close_and_drain().await;
}

async fn assert_candidate_constraints(database: &TestDatabase) {
    let ordinary_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE username='chen'",
    )[0]
    .parse::<i64>()
    .unwrap();
    for statement in [
        "UPDATE users SET is_enabled=FALSE WHERE role='admin'".to_string(),
        "UPDATE users SET is_enabled=FALSE WHERE username='chen'".to_string(),
        "UPDATE users SET password_verifier=NULL WHERE role='admin'".to_string(),
        "UPDATE users SET role='admin' WHERE username='chen'".to_string(),
        "UPDATE users SET credential_revision=-1 WHERE username='chen'".to_string(),
        "UPDATE users SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture' WHERE username='chen'".to_string(),
        "UPDATE users SET credential_epoch=NULL WHERE username='chen'".to_string(),
        "UPDATE user_totp SET binding_version='LEGACY_MANAGER_V1' WHERE binding_version='LEGACY_MANAGER_V1'".to_string(),
        "INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision,credential_created_at,credential_updated_at) SELECT (SELECT MAX(id)+1 FROM users),'second_admin','Second Admin',TRUE,0,1800000000000,1800000000000,'admin',password_verifier,credential_epoch,1,credential_created_at,credential_updated_at FROM users WHERE role='admin'".to_string(),
        "INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,credential_epoch,credential_revision) SELECT (SELECT MAX(id)+1 FROM users),'bad_role','Bad Role',TRUE,0,1800000000000,1800000000000,'owner','018fa7d8-6a00-7c9a-8f7e-111111111111',0".to_string(),
        "INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at) VALUES(900001,1,'orphan-refresh',0,1,'key','018fa7d8-6a00-7c9a-8f7e-111111111111',1,1,2,3)".to_string(),
        format!("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,binding_version) SELECT {ordinary_id},secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,'USER_V1' FROM user_totp"),
        format!("INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier,created_at) SELECT {ordinary_id},'ZZ10',code_verifier,created_at FROM user_totp_recovery_code"),
    ] {
        assert!(database.execute_batch(&statement).await.is_err(), "constraint accepted: {statement}");
    }
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users WHERE role='admin'"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session"
        ),
        ["0"]
    );
}

async fn assert_totp_state_copy(database: &TestDatabase, totp: fixture::TotpCase) {
    fixture::install(
        database,
        fixture::Case {
            totp,
            ..fixture::Case::retained()
        },
    )
    .await;
    let before = fixture::auth_snapshot(database);
    let source_envelope = totp_envelope(database, false);
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW_MS, CandidateFailure::None)
            .unwrap()
    );
    let totp_count = rows(
        database,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp",
    );
    let recovery_count = rows(
        database,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp_recovery_code",
    );
    match totp {
        fixture::TotpCase::Disabled => {
            assert_eq!(totp_count, ["0"]);
            assert_eq!(recovery_count, ["0"]);
            assert!(source_envelope.is_empty());
        }
        fixture::TotpCase::Undecryptable => {
            assert_eq!(totp_count, ["1"]);
            assert_eq!(recovery_count, ["1"]);
            let query = match database.backend() {
                cyder_database::runtime::DatabaseBackendKind::Sqlite => {
                    "SELECT lower(hex(secret_ciphertext)) AS value FROM user_totp"
                }
                cyder_database::runtime::DatabaseBackendKind::Postgres => {
                    "SELECT encode(secret_ciphertext,'hex') AS value FROM user_totp"
                }
            };
            assert!(rows(database, query)[0].starts_with("004eaa"));
            assert!(before["credential"][0].contains(&rows(database, query)[0]));
            assert_eq!(totp_envelope(database, true), source_envelope);
            assert_eq!(
                rows(database, "SELECT binding_version AS value FROM user_totp"),
                ["LEGACY_MANAGER_V1"]
            );
        }
        fixture::TotpCase::Enabled => unreachable!(),
    }
    database.runtime().close_and_drain().await;
}

async fn assert_failures_rollback(database: &TestDatabase, failure: CandidateFailure) {
    fixture::install(database, fixture::Case::retained()).await;
    let original = fixture::source_graph(database);
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW_MS, failure)
            .is_err()
    );
    assert_eq!(fixture::foundation::markers(database).len(), 17);
    assert_eq!(fixture::source_graph(database), original);
    database.runtime().close_and_drain().await;
}

async fn assert_no_manager_case(database: &TestDatabase, with_users: bool) {
    fixture::install(
        database,
        fixture::Case {
            with_users,
            initialized: false,
            totp: fixture::TotpCase::Disabled,
            admin_name_collision: false,
        },
    )
    .await;
    let existing = original_user_rows(database);
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Cny, NOW_MS, CandidateFailure::None)
            .unwrap()
    );
    assert_eq!(original_user_rows(database), existing);
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users WHERE role='admin'"
        ),
        ["0"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp"
        ),
        ["0"]
    );
    assert_eq!(fixture::foundation::markers(database).len(), 18);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_candidate_retains_source_and_uses_selected_admin_currency() {
    for (name, currency) in [("usd", AccountCurrency::Usd), ("cny", AccountCurrency::Cny)] {
        let database =
            TestDatabase::new_sqlite_source16_default(&format!("candidate-{name}.sqlite")).await;
        assert_retained_upgrade(&database, currency).await;
    }
}

#[tokio::test]
async fn sqlite_candidate_rolls_back_faults_and_admin_name_collision() {
    for failure in [
        CandidateFailure::AfterDdl,
        CandidateFailure::DuplicateAdminUserId,
        CandidateFailure::DuplicateAdminAccountId,
    ] {
        let database = TestDatabase::new_sqlite_source16_default(&format!(
            "candidate-fault-{failure:?}.sqlite"
        ))
        .await;
        assert_failures_rollback(&database, failure).await;
    }
    let database =
        TestDatabase::new_sqlite_source16_default("candidate-admin-collision.sqlite").await;
    fixture::install(
        &database,
        fixture::Case {
            admin_name_collision: true,
            ..fixture::Case::retained()
        },
    )
    .await;
    let graph = fixture::source_graph(&database);
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW_MS, CandidateFailure::None)
            .unwrap_err()
            .contains("admin username")
    );
    assert_eq!(fixture::source_graph(&database), graph);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_candidate_keeps_empty_and_uninitialized_user_sources_bootstrappable() {
    for with_users in [false, true] {
        let database = TestDatabase::new_sqlite_source16_default(&format!(
            "candidate-no-manager-{with_users}.sqlite"
        ))
        .await;
        assert_no_manager_case(&database, with_users).await;
    }
}

#[tokio::test]
async fn sqlite_candidate_preserves_disabled_and_unavailable_totp_states() {
    for totp in [
        fixture::TotpCase::Disabled,
        fixture::TotpCase::Undecryptable,
    ] {
        let database =
            TestDatabase::new_sqlite_source16_default(&format!("candidate-totp-{totp:?}.sqlite"))
                .await;
        assert_totp_state_copy(&database, totp).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_candidate_retains_source_and_uses_selected_admin_currency() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    for currency in [AccountCurrency::Usd, AccountCurrency::Cny] {
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            fixture::POSTGRES_DATABASE,
            "postgres",
        );
        let database = TestDatabase::new_postgres_source16(&url).await;
        assert_retained_upgrade(&database, currency).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_candidate_rolls_back_faults_and_admin_name_collision() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    for failure in [
        CandidateFailure::AfterDdl,
        CandidateFailure::DuplicateAdminUserId,
        CandidateFailure::DuplicateAdminAccountId,
    ] {
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            fixture::POSTGRES_DATABASE,
            "postgres",
        );
        let database = TestDatabase::new_postgres_source16(&url).await;
        assert_failures_rollback(&database, failure).await;
    }
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    fixture::install(
        &database,
        fixture::Case {
            admin_name_collision: true,
            ..fixture::Case::retained()
        },
    )
    .await;
    let graph = fixture::source_graph(&database);
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW_MS, CandidateFailure::None)
            .unwrap_err()
            .contains("admin username")
    );
    assert_eq!(fixture::source_graph(&database), graph);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_candidate_keeps_empty_and_uninitialized_user_sources_bootstrappable() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    for with_users in [false, true] {
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            fixture::POSTGRES_DATABASE,
            "postgres",
        );
        let database = TestDatabase::new_postgres_source16(&url).await;
        assert_no_manager_case(&database, with_users).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_candidate_preserves_disabled_and_unavailable_totp_states() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    for totp in [
        fixture::TotpCase::Disabled,
        fixture::TotpCase::Undecryptable,
    ] {
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            fixture::POSTGRES_DATABASE,
            "postgres",
        );
        let database = TestDatabase::new_postgres_source16(&url).await;
        assert_totp_state_copy(&database, totp).await;
    }
}
