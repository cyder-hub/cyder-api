//! Guarded Source29 preparation for the isolated matched-program restore exercise.
#![cfg(unix)]

use cyder_database::{TestDatabase, test_support::source29};
use diesel::{Connection, RunQueryDsl, SqliteConnection, sql_types::Text};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

async fn disable_external_fx(database: &TestDatabase) {
    let now = chrono::Utc::now().timestamp_millis();
    database.execute_batch(format!("UPDATE system_setting SET value_json='false',updated_at={now} WHERE setting_key='fx.automatic_enabled'")).await.unwrap();
}

#[tokio::test]
#[ignore = "explicit private Source29 output; never an operator database"]
async fn write_source29_sqlite_for_matched_restore() {
    let output = PathBuf::from(std::env::var("CYDER_PHASE3_RESTORE_SOURCE_PATH").unwrap());
    assert!(output.is_absolute() && output.starts_with(std::env::temp_dir()) && !output.exists());
    assert!(output.ancestors().any(|p| {
        p.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("cyder-phase3-restore-"))
    }));
    let database = source29::empty_sqlite("matched-restore-source29.sqlite").await;
    disable_external_fx(&database).await;
    source29::assert_boundary(&database);
    assert!(database.runtime().close_and_drain().await.completed);
    let mut connection = SqliteConnection::establish(database.database_url()).unwrap();
    diesel::sql_query("VACUUM INTO $1")
        .bind::<Text, _>(output.to_str().unwrap())
        .execute(&mut connection)
        .unwrap();
    fs::set_permissions(output, fs::Permissions::from_mode(0o600)).unwrap();
}

#[tokio::test]
#[ignore = "resets only the exact dedicated loopback PostgreSQL17 phase3 fixture"]
async fn write_source29_postgres_for_matched_restore() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    source29::postgres::validate_url(&url).unwrap();
    let database = source29::postgres::empty(&url).await;
    disable_external_fx(&database).await;
    assert!(database.runtime().close_and_drain().await.completed);
}
