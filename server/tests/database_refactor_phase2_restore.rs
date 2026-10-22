//! Sources for the isolated matched-program restore exercise; never operator data.
#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

use cyder_database::{
    TestDatabase,
    fx_rate::{FxManualObservationInput, FxRateRepository},
};
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    fx::{FxRatePair, FxRatio},
};
use diesel::{Connection, RunQueryDsl, SqliteConnection, sql_types::Text};

async fn prepare_source_fx(database: &TestDatabase) {
    let now = chrono::Utc::now();
    let source = FxRateRepository::load_source_state(database).await.unwrap();
    FxRateRepository::configure_automatic_source(
        database,
        source.revision,
        false,
        now.timestamp_millis(),
    )
    .await
    .unwrap();
    FxRateRepository::append_manual(
        database,
        FxManualObservationInput::try_new(
            uuid::Uuid::new_v4(),
            FxRatePair::try_new(
                CurrencyCode::parse("USD").unwrap(),
                CurrencyCode::parse("CNY").unwrap(),
            )
            .unwrap(),
            FxRatio::try_new(7, 1).unwrap(),
            "Synthetic matched restore source",
            now.timestamp_millis(),
            now.date_naive(),
        )
        .unwrap(),
    )
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "explicit private Source28 output for the matched old-program restore exercise"]
async fn write_source28_sqlite_for_matched_restore() {
    let output = PathBuf::from(std::env::var("CYDER_PHASE2_RESTORE_SOURCE_PATH").unwrap());
    assert!(output.is_absolute() && output.starts_with(std::env::temp_dir()));
    assert!(output.ancestors().any(|p| {
        p.file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("cyder-phase2-restore-"))
    }));
    assert!(
        !output.exists(),
        "restore source must not overwrite a database"
    );
    let database = TestDatabase::new_sqlite_phase1_for_test(
        "matched-restore-source28.sqlite",
        chrono::Utc::now().timestamp_millis(),
    )
    .await;
    prepare_source_fx(&database).await;
    cyder_database::test_support::source28::assert_boundary(&database);
    assert!(database.runtime().close_and_drain().await.completed);
    // A consistent SQLite backup includes committed WAL contents.
    let url = database.database_url().to_owned();
    let target = output.clone();
    tokio::task::spawn_blocking(move || {
        let mut connection = SqliteConnection::establish(&url).unwrap();
        diesel::sql_query("VACUUM INTO $1")
            .bind::<Text, _>(target.to_str().unwrap())
            .execute(&mut connection)
            .unwrap();
        fs::set_permissions(target, fs::Permissions::from_mode(0o600)).unwrap();
    })
    .await
    .unwrap();
    assert!(fs::metadata(output).unwrap().len() > 0);
}

#[tokio::test]
#[ignore = "resets only the explicitly named loopback PostgreSQL17 phase1 fixture"]
async fn write_source28_postgres_for_matched_restore() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::validate_phase1_postgres_url(&url).unwrap();
    let database =
        TestDatabase::new_postgres_phase1_for_test(&url, chrono::Utc::now().timestamp_millis())
            .await;
    prepare_source_fx(&database).await;
    assert!(database.runtime().close_and_drain().await.completed);
}
