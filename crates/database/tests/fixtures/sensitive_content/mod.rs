//! Reuses the frozen 16/17/18-step fixture and explicitly installs migration 19.
#![allow(dead_code)]
#[path = "../user_login_baseline/mod.rs"]
#[allow(dead_code)]
pub mod previous;
pub mod repository;
pub mod terminal;

use std::time::Duration;

use cyder_database::{
    CandidateFailure, TestDatabase, runtime::DatabaseBackendKind,
    startup::StartupDatabaseConnection,
};
use cyder_domain::credit::AccountCurrency;

pub use previous::foundation::accounting::snapshot::rows;
pub const POSTGRES_DATABASE: &str = "cyder_sensitive_content_test";
pub const NOW: i64 = 1_800_000_000_000;

pub fn start(database: &TestDatabase) -> Result<StartupDatabaseConnection, String> {
    StartupDatabaseConnection::establish_facts_only27_for_test(
        database.database_url(),
        Duration::from_secs(5),
        database.runtime().id_generator().as_ref(),
    )
    .map(|connection| {
        database.refresh_statistics_schema_boundary();
        connection
    })
    .map_err(|e| e.to_string())
}
pub async fn install(database: &TestDatabase, steps: usize) {
    install_inner(database, steps, false).await
}
pub async fn install_current_upgrade_source(database: &TestDatabase, steps: usize) {
    install_inner(database, steps, true).await
}
async fn install_inner(database: &TestDatabase, steps: usize, valid_provider: bool) {
    assert!((16..=19).contains(&steps));
    if steps == 16 {
        if valid_provider {
            previous::foundation::seed_current_upgrade_source(database).await;
        } else {
            previous::foundation::seed(database).await;
        }
        // The older finance fixture uses a placeholder verifier. A supported
        // startup origin requires a real bounded PHC-shaped Manager credential.
        database.execute_batch("UPDATE manager_credential SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00',credential_epoch='00000000-0000-4000-8000-000000000102'").await.unwrap();
        return;
    }
    if valid_provider {
        previous::install_current_upgrade_source(database, previous::Case::retained()).await;
    } else {
        previous::install(database, previous::Case::retained()).await;
    }
    if steps >= 18 {
        assert!(
            database
                .apply_candidate_user_login(AccountCurrency::Usd, NOW, CandidateFailure::None)
                .unwrap()
        );
    }
    if steps == 19 {
        let sql = match database.backend() {
            DatabaseBackendKind::Sqlite => include_str!(
                "../../../migrations/sqlite_r102/2026-09-29-120000_user_console_phase2/up.sql"
            ),
            DatabaseBackendKind::Postgres => include_str!(
                "../../../migrations/postgres_r102/2026-09-29-120000_user_console_phase2/up.sql"
            ),
        };
        database.execute_batch(format!("BEGIN; {sql} INSERT INTO __diesel_schema_migrations(version,run_on) VALUES('20260929120000',CURRENT_TIMESTAMP); COMMIT;")).await.unwrap();
    }
    assert_eq!(markers(database).len(), steps);
}
pub fn markers(database: &TestDatabase) -> Vec<String> {
    previous::foundation::markers(database)
}
pub fn table_count(database: &TestDatabase, table: &str) -> i64 {
    rows(
        database,
        &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table}"),
    )[0]
    .parse()
    .unwrap()
}
pub fn user_id(database: &TestDatabase) -> i64 {
    rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE username='chen'",
    )[0]
    .parse()
    .unwrap()
}
pub async fn current(database: &TestDatabase) {
    install(database, 19).await;
    drop(start(database).unwrap());
    assert_eq!(markers(database).len(), 27);
}

pub async fn assert_upgrade(database: &TestDatabase) {
    install(database, 19).await;
    let before = previous::source_graph(database);
    drop(start(database).unwrap());
    let markers = markers(database);
    assert_eq!(markers.len(), 27);
    assert_eq!(markers.last().unwrap(), "20261012090000");
    let after = previous::source_graph(database);
    for (table, snapshot) in &before {
        if cyder_database::TestDatabase::is_retired_derived_table_for_test(table) {
            continue;
        }
        assert_eq!(after.get(table), Some(snapshot), "retained {table} changed");
    }
    assert_eq!(table_count(database, "user_sensitive_content_policy"), 0);
    assert_eq!(
        table_count(database, "request_sensitive_content_summary"),
        0
    );
    drop(start(database).unwrap());
    assert_eq!(self::markers(database), markers);
    assert_eq!(previous::source_graph(database), after);
}

pub async fn assert_rollback(database: &TestDatabase) {
    install(database, 19).await;
    database
        .execute_batch("CREATE TABLE request_sensitive_content_summary (blocked INTEGER)")
        .await
        .unwrap();
    let before = previous::source_graph(database);
    assert!(start(database).is_err());
    assert_eq!(markers(database).len(), 19);
    assert_eq!(previous::source_graph(database), before);
    let table_sql = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM sqlite_master WHERE name='user_sensitive_content_policy'"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM information_schema.tables WHERE table_schema='public' AND table_name='user_sensitive_content_policy'"
        }
    };
    assert_eq!(rows(database, table_sql), ["0"]);
    database
        .execute_batch("DROP TABLE request_sensitive_content_summary")
        .await
        .unwrap();
    drop(start(database).unwrap());
    assert_eq!(markers(database).len(), 27);
}
