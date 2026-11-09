pub use cyder_database::test_support::fresh::Database;

pub use cyder_database::test_support::fresh::{rows, snapshot};
use cyder_database::{TestDatabase, test_support::fresh::isolated_postgres_url};

#[test]
fn sqlite_files_are_isolated_and_cleaned_after_failure() {
    use cyder_database::test_support::fresh::open_sqlite_file;
    use diesel::connection::SimpleConnection;
    let (first, mut connection) = open_sqlite_file();
    let (second, mut other) = open_sqlite_file();
    assert_ne!(first.path(), second.path());
    connection
        .batch_execute("CREATE TABLE owned(id INTEGER)")
        .unwrap();
    assert!(other.batch_execute("SELECT * FROM owned").is_err());
    let mut failed_path = None;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let (directory, _connection) = open_sqlite_file();
        failed_path = Some(directory.path().to_path_buf());
        panic!("synthetic fixture construction failure");
    }));
    assert!(result.is_err());
    assert!(!failed_path.unwrap().exists());
    assert!(first.path().exists() && second.path().exists());
    let first_path = first.path().to_path_buf();
    drop(connection);
    drop(first);
    assert!(!first_path.exists());
}

#[test]
fn postgres_resource_guard_rejects_non_test_targets() {
    assert!(isolated_postgres_url(
        "postgres://cyder_rebase_test:synthetic@127.0.0.1:5432/cyder_rebase_test_run"
    ));
    for url in [
        "postgres://cyder_rebase_test:synthetic@remote:5432/cyder_rebase_test",
        "postgres://cyder_rebase_test:synthetic@127.0.0.1:5432/production",
        "postgres://postgres:synthetic@127.0.0.1:5432/cyder_rebase_test",
        "postgres://cyder_rebase_test:synthetic@127.0.0.1:5432/cyder_rebase_test?options=unsafe",
        "postgres://cyder_rebase_test:synthetic@127.0.0.1:5432/cyder_rebase_test_",
    ] {
        assert!(!isolated_postgres_url(url));
    }
}

pub async fn bootstrap_admin(
    database: &TestDatabase,
    epoch: &str,
    verifier: &str,
    now_ms: i64,
) -> i64 {
    use cyder_database::user_auth::{
        BootstrapAdminInput, NewUserSession, UserAuthRepository, UserSessionRepository,
    };
    let admin = UserAuthRepository::bootstrap_admin(
        database,
        BootstrapAdminInput {
            nickname: "Administrator".into(),
            currency: cyder_domain::credit::AccountCurrency::Usd,
            password_verifier: verifier.into(),
            credential_epoch: epoch.into(),
            now_ms,
            session: NewUserSession {
                refresh_jti: "fixture-bootstrap".into(),
                signing_key_id: "fixture-bootstrap-key".into(),
                idle_expires_at: now_ms + 1000,
                absolute_expires_at: now_ms + 10000,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(
        UserSessionRepository::revoke_all(
            database,
            admin.user_id,
            now_ms,
            "fixture-bootstrap-complete"
        )
        .await
        .unwrap(),
        1
    );
    admin.user_id
}

/// A native User, Key and a minimal request root/data pair for adjunct tests.
/// Full typed terminal completeness and accounting are exercised by Writer tests.
pub async fn seed_request_owner(database: &TestDatabase, username: &str, now: i64) {
    use cyder_database::{
        api_key::ApiKeyIssuance,
        user::{CreateUserKeyInput, UserKeyRepository},
        user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
    };
    use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
    let user = UserAuthRepository::create_user(
        database,
        CreateAuthenticatedUserInput {
            username: username.into(),
            nickname: "Record owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: now,
        },
    )
    .await
    .unwrap();
    let key = UserKeyRepository::issue(
        database,
        CreateUserKeyInput {
            user_id: user.user_id,
            name: "Record key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: now,
        },
        &ApiKeyIssuance::new(10, "cyder-record-test-credential", None),
    )
    .await
    .unwrap();
    database.execute_batch(format!("BEGIN; INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_credential_id,operation,downstream_protocol,status,visibility,upstream_outcome,actual_response_mode,received_at,persisted_at,total_duration_ms,request_source) VALUES(1001,'11111111-1111-4111-8111-111111111111',{},{},{},'CONVERSATION','OPENAI','ERROR','not_visible','NOT_DISPATCHED','NOT_FORMED',{now},{now},0,'STANDARD'); INSERT INTO request_record_data(request_record_id,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,request_transform_status,response_transform_status,detail_json,billing_json) VALUES(1001,'NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','NOT_EXECUTED','NOT_EXECUTED','{{\"downstream_http_status\":502}}','{{}}'); COMMIT;", user.user_id, key.id, key.credential_id)).await.unwrap();
}
