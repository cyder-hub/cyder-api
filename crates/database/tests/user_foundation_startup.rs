use std::{env, fs, path::PathBuf, process::Command, time::Duration};

use cyder_database::{DatabaseIoConfig, TestDatabase, startup::StartupDatabaseConnection};
use cyder_domain::id::IdGenerator;
use diesel::{Connection, QueryableByName, RunQueryDsl, SqliteConnection, sql_types::BigInt};

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[path = "fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
mod baseline;
#[path = "fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

fn run_frozen_user_foundation_transition(database: &TestDatabase) -> Result<(), String> {
    transition::apply(database, false).map(|_| ())
}

async fn assert_upgrade(database: &TestDatabase) {
    baseline::seed(database).await;
    let before = baseline::snapshot(database);
    run_frozen_user_foundation_transition(database)
        .expect("the frozen User migration should apply");
    assert_eq!(baseline::snapshot_migrated(database), before);
    let source_only_error = StartupDatabaseConnection::establish_source_for_test(
        database.database_url(),
        Duration::from_secs(5),
    )
    .err()
    .expect("the old source-only migration chain must reject the User marker")
    .to_string();
    assert!(
        source_only_error.contains("source-only migration runner refuses User Schema"),
        "{source_only_error}"
    );
    let markers = baseline::markers(database);
    assert_eq!(markers.len(), 17);
    assert_eq!(markers.last().unwrap(), "20260926120000");
    run_frozen_user_foundation_transition(database)
        .expect("the frozen User migration should be idempotent");
    assert_eq!(baseline::snapshot_migrated(database), before);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_frozen_user_foundation_transition_migrates_latest_source_once() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-foundation-production-startup.sqlite")
            .await;
    assert_upgrade(&database).await;
}

#[tokio::test]
#[ignore = "requires the native sqlite3 backup utility"]
async fn sqlite_native_backup_restore_replays_the_same_user_upgrade() {
    let source =
        TestDatabase::new_sqlite_source16_default("user-foundation-native-backup.sqlite").await;
    baseline::seed(&source).await;
    let before = baseline::snapshot(&source);
    let backup_dir = tempfile::tempdir().unwrap();
    let backup_path = backup_dir.path().join("pre-upgrade.sqlite");
    let backed_up = Command::new("sqlite3")
        .arg(source.database_url())
        .arg(format!(".backup '{}'", backup_path.display()))
        .output()
        .expect("sqlite3 native backup utility should be installed");
    assert!(
        backed_up.status.success(),
        "SQLite backup failed: {}",
        String::from_utf8_lossy(&backed_up.stderr)
    );
    run_frozen_user_foundation_transition(&source).unwrap();
    assert_eq!(baseline::snapshot_migrated(&source), before);

    let restored_dir = tempfile::tempdir().unwrap();
    let restored_path = restored_dir.path().join("restored-source.sqlite");
    let restored = Command::new("sqlite3")
        .arg(&restored_path)
        .arg(format!(".restore '{}'", backup_path.display()))
        .output()
        .expect("sqlite3 native restore utility should be installed");
    assert!(
        restored.status.success(),
        "SQLite restore failed: {}",
        String::from_utf8_lossy(&restored.stderr)
    );
    let restored = TestDatabase::from_existing_sqlite(
        restored_dir,
        restored_path.to_string_lossy().into_owned(),
        5,
        DatabaseIoConfig::default(),
    )
    .await;
    assert_eq!(baseline::snapshot(&restored), before);
    run_frozen_user_foundation_transition(&restored).unwrap();
    assert_eq!(baseline::snapshot_migrated(&restored), before);
    assert_eq!(
        baseline::accounting::snapshot::rows(
            &restored,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_check"
        ),
        ["0"]
    );
    source.runtime().close_and_drain().await;
    restored.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "writes only the named temporary SQLite fixture for an old-binary rejection drill"]
async fn sqlite_prepare_old_binary_rejection_fixture() {
    let output_path = PathBuf::from(
        env::var("CYDER_RECOVERY_SQLITE_PATH").expect("isolated SQLite fixture path is required"),
    );
    assert!(
        output_path
            .to_str()
            .is_some_and(|path| path.starts_with("/tmp/cyder-user-foundation-"))
    );
    assert!(!output_path.exists());
    let database =
        TestDatabase::new_sqlite_source16_default("user-foundation-old-binary-source.sqlite").await;
    baseline::seed(&database).await;
    run_frozen_user_foundation_transition(&database).unwrap();
    let backed_up = Command::new("sqlite3")
        .arg(database.database_url())
        .arg(format!(".backup '{}'", output_path.display()))
        .output()
        .expect("sqlite3 native backup utility should be installed");
    assert!(
        backed_up.status.success(),
        "SQLite upgraded fixture backup failed: {}",
        String::from_utf8_lossy(&backed_up.stderr)
    );
    database.runtime().close_and_drain().await;
}

#[test]
fn sqlite_production_startup_bootstraps_empty_database() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("empty-user-startup.sqlite");
    let path = path.to_str().unwrap();
    StartupDatabaseConnection::establish_with_id_generator(
        path,
        Duration::from_secs(5),
        &IdGenerator::new(0),
    )
    .unwrap();
    let mut connection = SqliteConnection::establish(path).unwrap();
    let markers = diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
        .get_result::<CountRow>(&mut connection)
        .unwrap()
        .value;
    let users = diesel::sql_query("SELECT COUNT(*) AS value FROM users")
        .get_result::<CountRow>(&mut connection)
        .unwrap()
        .value;
    assert_eq!(markers, 32);
    assert_eq!(users, 0);
}

#[tokio::test]
async fn sqlite_frozen_user_foundation_transition_rejects_invalid_source_before_writing() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-foundation-production-preflight.sqlite")
            .await;
    baseline::seed(&database).await;
    database
        .execute_batch("UPDATE api_key SET current_name='Invalid Name' WHERE id=50")
        .await
        .unwrap();
    let error = run_frozen_user_foundation_transition(&database).unwrap_err();
    assert!(
        error.contains("Key 50") && error.contains("invalid username"),
        "{error}"
    );
    assert_eq!(baseline::markers(&database).len(), 16);
    assert!(
        baseline::accounting::snapshot::rows(
            &database,
            "SELECT name AS value FROM sqlite_master WHERE type='table' AND name='users'"
        )
        .is_empty()
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_production_startup_rejects_old_migration_prefix() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-foundation-production-old-prefix.sqlite")
            .await;
    database
        .execute_batch("DELETE FROM __diesel_schema_migrations WHERE version='20260924140000'")
        .await
        .unwrap();
    let error = StartupDatabaseConnection::establish_with_id_generator(
        database.database_url(),
        Duration::from_secs(5),
        &IdGenerator::new(0),
    )
    .err()
    .expect("old prefix must be rejected")
    .to_string();
    assert!(
        error.contains(
            "16-, 17-, 18-, 19-, 20-, 21-, 22-, 23-, 24-, 25-, 26-, 27-, 28-, 29-, 30-, 31-, or 32-step registration"
        ),
        "{error}"
    );
    assert_eq!(baseline::markers(&database).len(), 15);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres17_frozen_user_foundation_transition_migrates_latest_source_once() {
    let Some(url) = std::env::var("CYDER_TEST_POSTGRES_URL").ok() else {
        return;
    };
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_user_foundation_test", "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_upgrade(&database).await;
}

fn recovery_snapshot_path() -> PathBuf {
    PathBuf::from(
        env::var("CYDER_RECOVERY_SNAPSHOT_PATH")
            .expect("isolated recovery snapshot output path is required"),
    )
}

fn recovery_expected_snapshot() -> serde_json::Value {
    serde_json::from_slice(&fs::read(recovery_snapshot_path()).unwrap()).unwrap()
}

#[tokio::test]
#[ignore = "destructively prepares only the dedicated PostgreSQL 17 recovery test database"]
async fn postgres17_prepare_native_recovery_source() {
    let url = env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL 17 URL");
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_user_foundation_test", "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    baseline::seed(&database).await;
    fs::write(
        recovery_snapshot_path(),
        serde_json::to_vec_pretty(&baseline::snapshot(&database)).unwrap(),
    )
    .unwrap();
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "upgrades only the prepared dedicated PostgreSQL 17 recovery test database"]
async fn postgres17_upgrade_native_recovery_source() {
    let url = env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL 17 URL");
    assert!(url.ends_with("/cyder_user_foundation_test"));
    let database = TestDatabase::new_postgres_source16(&url).await;
    let expected = recovery_expected_snapshot();
    assert_eq!(baseline::snapshot(&database), expected);
    run_frozen_user_foundation_transition(&database).unwrap();
    assert_eq!(baseline::snapshot_migrated(&database), expected);
    let source_only_error =
        StartupDatabaseConnection::establish_source_for_test(&url, Duration::from_secs(5))
            .err()
            .expect("source-only migration chain must reject the User marker")
            .to_string();
    assert!(source_only_error.contains("source-only migration runner refuses User Schema"));
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires native pg_restore into the dedicated restore-only PostgreSQL 17 database"]
async fn postgres17_verify_native_recovery_restore() {
    let url =
        env::var("CYDER_RECOVERY_POSTGRES_URL").expect("dedicated restored PostgreSQL 17 URL");
    assert!(url.ends_with("/cyder_user_foundation_restore_test"));
    let database = TestDatabase::new_postgres_source16(&url).await;
    let expected = recovery_expected_snapshot();
    assert_eq!(baseline::snapshot(&database), expected);
    run_frozen_user_foundation_transition(&database).unwrap();
    assert_eq!(baseline::snapshot_migrated(&database), expected);
    assert_eq!(
        baseline::accounting::snapshot::rows(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pg_constraint WHERE connamespace='public'::regnamespace AND NOT convalidated"
        ),
        ["0"]
    );
    database.runtime().close_and_drain().await;
}
