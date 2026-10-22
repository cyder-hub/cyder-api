#[path = "fixtures/user_login_baseline/mod.rs"]
mod fixture;

use std::time::Duration;

use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
use cyder_domain::credit::AccountCurrency;

use fixture::foundation::accounting::snapshot::rows;

async fn assert_formal_upgrade(database: &TestDatabase) {
    fixture::install(database, fixture::Case::retained()).await;
    let source = fixture::source_graph(database);
    assert_eq!(fixture::foundation::markers(database).len(), 17);
    drop(
        StartupDatabaseConnection::establish_facts_only27_with_currency_for_test(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Cny,
        )
        .expect("formal 17-to-27 startup migration should succeed"),
    );
    let markers = fixture::foundation::markers(database);
    assert_eq!(markers.len(), 27);
    assert_eq!(markers.last().unwrap(), "20261012090000");
    assert_eq!(
        rows(
            database,
            "SELECT currency_code AS value FROM credit_account WHERE user_id=(SELECT id FROM users WHERE role='admin')"
        ),
        ["CNY"]
    );
    assert_eq!(
        rows(database, "SELECT binding_version AS value FROM user_totp"),
        ["LEGACY_MANAGER_V1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session"
        ),
        ["0"]
    );
    assert!(
        !fixture::source_graph(database).contains_key("manager_credential"),
        "old credential table must be removed"
    );
    assert_eq!(
        fixture::source_graph(database).get("api_key"),
        source.get("api_key"),
        "business Key rows must remain byte-for-byte"
    );
    let after = fixture::source_graph(database);
    drop(
        StartupDatabaseConnection::establish_facts_only27_with_currency_for_test(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .expect("27-step restart should be idempotent"),
    );
    assert_eq!(fixture::source_graph(database), after);
    database.runtime().close_and_drain().await;
}

async fn assert_formal_sixteen_step_upgrade(database: &TestDatabase) {
    fixture::foundation::seed(database).await;
    let source = fixture::source_graph(database);
    assert_eq!(fixture::foundation::markers(database).len(), 16);
    let invalid = StartupDatabaseConnection::establish_facts_only27_with_currency_for_test(
        database.database_url(),
        Duration::from_secs(5),
        database.runtime().id_generator().as_ref(),
        AccountCurrency::Usd,
    )
    .err()
    .expect("invalid source Manager verifier must block the 18-step upgrade");
    assert!(
        invalid
            .to_string()
            .contains("invalid source Manager credential")
    );
    assert_eq!(fixture::source_graph(database), source);
    database
        .execute_batch("UPDATE manager_credential SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00',credential_epoch='00000000-0000-4000-8000-000000000102'")
        .await
        .unwrap();
    let old_keys = rows(
        database,
        "SELECT CAST(id AS TEXT) || ':' || current_name AS value FROM api_key ORDER BY id",
    );
    drop(
        StartupDatabaseConnection::establish_facts_only27_with_currency_for_test(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator().as_ref(),
            AccountCurrency::Usd,
        )
        .expect("formal 16-to-27 upgrade must succeed"),
    );
    let markers = fixture::foundation::markers(database);
    assert_eq!(markers.len(), 27);
    assert_eq!(markers.last().unwrap(), "20261012090000");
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
            "SELECT CAST(id AS TEXT) || ':' || current_name AS value FROM api_key ORDER BY id"
        ),
        old_keys
    );
    assert_eq!(
        rows(
            database,
            "SELECT currency_code AS value FROM credit_account WHERE user_id=(SELECT id FROM users WHERE role='admin')"
        ),
        ["USD"]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_formal_user_login_upgrade_preserves_graph_and_currency() {
    let database = TestDatabase::new_sqlite_source16_default("user-login-formal.sqlite").await;
    assert_formal_upgrade(&database).await;
}

#[tokio::test]
async fn sqlite_formal_sixteen_step_upgrade_is_atomic() {
    let database = TestDatabase::new_sqlite_source16_default("user-login-16-to-18.sqlite").await;
    assert_formal_sixteen_step_upgrade(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_formal_user_login_upgrade_preserves_graph_and_currency() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_formal_upgrade(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_formal_sixteen_step_upgrade_is_atomic() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_formal_sixteen_step_upgrade(&database).await;
}
