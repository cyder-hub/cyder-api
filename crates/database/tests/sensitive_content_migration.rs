#[path = "fixtures/sensitive_content/mod.rs"]
mod fixture;

use cyder_database::TestDatabase;

#[tokio::test]
async fn sqlite_sensitive_content_upgrade_preserves_history_and_is_idempotent() {
    let database = TestDatabase::new_sqlite_source16_default("sensitive-upgrade.sqlite").await;
    fixture::assert_upgrade(&database).await;
    database.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_sensitive_content_failed_tail_rolls_back_both_tables_and_registration() {
    let database = TestDatabase::new_sqlite_source16_default("sensitive-rollback.sqlite").await;
    fixture::assert_rollback(&database).await;
    database.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_sensitive_content_supported_16_17_18_origins_reach_current_schema() {
    for steps in 16..=18 {
        let database =
            TestDatabase::new_sqlite_source16_default(&format!("sensitive-origin-{steps}.sqlite"))
                .await;
        fixture::install(&database, steps).await;
        drop(fixture::start(&database).unwrap());
        assert_eq!(fixture::markers(&database).len(), 27);
        assert_eq!(
            fixture::table_count(&database, "user_sensitive_content_policy"),
            0
        );
        database.runtime().close_and_drain().await;
    }
}
#[tokio::test]
async fn sqlite_sensitive_content_unknown_and_broken_registrations_are_rejected() {
    for (name, sql) in [
        (
            "unknown",
            "INSERT INTO __diesel_schema_migrations(version,run_on) VALUES('99999999999999',CURRENT_TIMESTAMP)",
        ),
        (
            "broken",
            "DELETE FROM __diesel_schema_migrations WHERE version='20260929120000'",
        ),
    ] {
        let database =
            TestDatabase::new_sqlite_source16_default(&format!("sensitive-{name}.sqlite")).await;
        fixture::current(&database).await;
        database.execute_batch(sql).await.unwrap();
        let before = fixture::markers(&database);
        assert!(fixture::start(&database).is_err());
        assert_eq!(fixture::markers(&database), before);
        database.runtime().close_and_drain().await;
    }
}

#[test]
fn sqlite_sensitive_content_empty_startup_reaches_current_schema_without_enabling_rules() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty.sqlite");
    let generator = cyder_domain::id::IdGenerator::new(0);
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(path.to_str().unwrap(), std::time::Duration::from_secs(5), &generator, cyder_domain::credit::AccountCurrency::Usd).unwrap());
    use diesel::{Connection, RunQueryDsl, sql_types::BigInt};
    #[derive(diesel::QueryableByName)]
    struct Count {
        #[diesel(sql_type = BigInt)]
        count: i64,
    }
    let mut conn = diesel::SqliteConnection::establish(path.to_str().unwrap()).unwrap();
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS count FROM __diesel_schema_migrations")
            .get_result::<Count>(&mut conn)
            .unwrap()
            .count,
        30
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS count FROM user_sensitive_content_policy")
            .get_result::<Count>(&mut conn)
            .unwrap()
            .count,
        0
    );
}
