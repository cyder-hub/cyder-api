#[path = "fixtures/user_login_baseline/mod.rs"]
mod fixture;

use std::time::Duration;

use cyder_database::{CandidateFailure, TestDatabase, startup::StartupDatabaseConnection};
use cyder_domain::credit::AccountCurrency;

use fixture::foundation::accounting::snapshot::rows;

const NOW_MS: i64 = 1_800_000_000_000;

fn start(database: &TestDatabase) -> Result<StartupDatabaseConnection, String> {
    StartupDatabaseConnection::establish_with_id_generator_and_currency(
        database.database_url(),
        Duration::from_secs(5),
        database.runtime().id_generator().as_ref(),
        AccountCurrency::Usd,
    )
    .map_err(|error| error.to_string())
}

async fn install_eighteen_steps(database: &TestDatabase) {
    fixture::install(database, fixture::Case::retained()).await;
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW_MS, CandidateFailure::None)
            .unwrap()
    );
    assert_eq!(fixture::foundation::markers(database).len(), 18);
}

async fn assert_upgrade(database: &TestDatabase) {
    install_eighteen_steps(database).await;
    let old_graph = fixture::source_graph(database);
    drop(start(database).expect("18-to-22 migration should succeed"));
    let markers = fixture::foundation::markers(database);
    assert_eq!(markers.len(), 25);
    assert_eq!(markers.last().unwrap(), "20261004090000");
    database.refresh_statistics_schema_boundary();
    assert_eq!(database.statistics_schema_epoch(), 3);
    let graph = fixture::source_graph(database);
    for (table, snapshot) in &old_graph {
        if table.starts_with("statistics_") {
            continue;
        }
        assert_eq!(graph.get(table), Some(snapshot), "retained {table} changed");
    }
    for table in [
        "statistics_request_minute",
        "statistics_request_day",
        "statistics_usage_minute",
        "statistics_usage_day",
        "statistics_money_minute",
        "statistics_money_day",
        "statistics_ingest_state",
        "statistics_self_minute",
        "statistics_self_day",
    ] {
        assert_eq!(
            rows(
                database,
                &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table}")
            ),
            ["0"],
            "migration 22 deliberately resets only derived {table}"
        );
    }
    for table in ["user_group", "user_group_model_rule", "user_group_member"] {
        assert_eq!(
            rows(
                database,
                &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table}")
            ),
            ["0"],
            "migration must not auto-grant existing users"
        );
    }
    assert_eq!(
        rows(
            database,
            "SELECT CAST(id AS TEXT) || ':' || COALESCE(CAST(default_group_id AS TEXT),'~') || ':' || CAST(access_revision AS TEXT) AS value FROM user_model_access_policy"
        ),
        ["1:~:0"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(id AS TEXT) || ':' || CAST(max_keys_per_user AS TEXT) || ':' || CAST(revision AS TEXT) AS value FROM user_key_policy"
        ),
        ["1:5:0"]
    );
    drop(start(database).expect("22-step restart should be idempotent"));
    assert_eq!(fixture::foundation::markers(database), markers);
    assert_eq!(fixture::source_graph(database), graph);

    assert!(database.execute_batch("INSERT INTO user_group(id,name,description,default_action,is_enabled,revision,created_at,updated_at,deleted_at) VALUES(777,'operators',NULL,'DENY',TRUE,0,1,1,NULL)").await.is_ok());
    assert!(database.execute_batch("INSERT INTO user_group_member(user_id,group_id,created_at) SELECT id,777,2 FROM users WHERE username='chen'").await.is_ok());
    for invalid in [
        "INSERT INTO user_group(id,name,default_action,is_enabled,revision,created_at,updated_at) VALUES(778,'operators','DENY',TRUE,0,1,1)",
        "INSERT INTO user_group_model_rule(id,group_id,effect,target_kind) VALUES(1,777,'ALLOW','PROVIDER')",
        "INSERT INTO user_group_model_rule(id,group_id,effect,target_kind,model_id) VALUES(1,777,'ALLOW','PROVIDER',22)",
        "INSERT INTO user_group_model_rule(id,group_id,effect,target_kind,provider_id) VALUES(1,777,'ALLOW','PROVIDER',999999999)",
        "INSERT INTO user_group_member(user_id,group_id,created_at) SELECT id,777,2 FROM users WHERE username='chen'",
        "UPDATE user_key_policy SET max_keys_per_user=0 WHERE id=1",
        "INSERT INTO user_key_policy(id,max_keys_per_user,revision,updated_at) VALUES(2,5,0,0)",
    ] {
        assert!(
            database.execute_batch(invalid).await.is_err(),
            "accepted {invalid}"
        );
    }
    database.runtime().close_and_drain().await;
}

async fn assert_failed_tail_rolls_back(database: &TestDatabase) {
    install_eighteen_steps(database).await;
    let old_graph = fixture::source_graph(database);
    database
        .execute_batch("CREATE TABLE user_group (id INTEGER PRIMARY KEY)")
        .await
        .unwrap();
    let before = fixture::source_graph(database);
    assert!(start(database).is_err());
    assert_eq!(fixture::foundation::markers(database).len(), 18);
    assert_eq!(fixture::source_graph(database), before);
    database
        .execute_batch("DROP TABLE user_group")
        .await
        .unwrap();
    assert_eq!(fixture::source_graph(database), old_graph);
    drop(start(database).expect("tail should recover after the conflicting object is removed"));
    assert_eq!(fixture::foundation::markers(database).len(), 25);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_upgrade_preserves_eighteen_step_data_and_enforces_policy_shape() {
    let database = TestDatabase::new_sqlite_default("user-console-migration.sqlite").await;
    assert_upgrade(&database).await;
}

#[tokio::test]
async fn sqlite_failed_tail_rolls_back_and_can_retry() {
    let database = TestDatabase::new_sqlite_default("user-console-tail-rollback.sqlite").await;
    assert_failed_tail_rolls_back(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL 17 cyder_user_console_test"]
async fn postgres17_upgrade_preserves_eighteen_step_data_and_enforces_policy_shape() {
    let url = fixture::foundation::accounting::dedicated_postgres_url("cyder_user_console_test");
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_user_console_test", "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_upgrade(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL 17 cyder_user_console_test"]
async fn postgres17_failed_tail_rolls_back_and_can_retry() {
    let url = fixture::foundation::accounting::dedicated_postgres_url("cyder_user_console_test");
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_user_console_test", "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_failed_tail_rolls_back(&database).await;
}
