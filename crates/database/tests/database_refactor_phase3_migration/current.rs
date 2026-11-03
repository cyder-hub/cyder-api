use super::*;
use cyder_database::{
    startup::StartupDatabaseConnection,
    test_support::{phase3_preparation as phase3, v24_migration as v24},
};
use diesel::{QueryableByName, RunQueryDsl, sql_types::Text};
use std::{collections::BTreeMap, time::Duration};
const NOW: i64 = 1_800_000_000_100;

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn rows(c: &mut SqliteConnection, sql: &str) -> Vec<String> {
    diesel::sql_query(sql)
        .load::<Row>(c)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
fn snapshot(c: &mut SqliteConnection) -> (Vec<String>, BTreeMap<String, (usize, String)>) {
    let catalog = rows(
        c,
        "SELECT json_array(type,name,tbl_name,sql) AS value FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name",
    );
    let mut facts = BTreeMap::new();
    for table in rows(
        c,
        "SELECT name AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    ) {
        let cols = rows(
            c,
            &format!("SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid"),
        )
        .iter()
        .map(|v| format!("quote(\"{v}\")"))
        .collect::<Vec<_>>()
        .join(",");
        let values = rows(
            c,
            &format!("SELECT json_array({cols}) AS value FROM \"{table}\" ORDER BY value"),
        );
        facts.insert(
            table,
            (
                values.len(),
                format!("{:x}", Sha256::digest(serde_json::to_vec(&values).unwrap())),
            ),
        );
    }
    (catalog, facts)
}

fn current_postgres_fingerprints(c: &mut PgConnection) -> BTreeMap<String, String> {
    let tables: BTreeMap<String, Vec<String>> = serde_json::from_str(v24::TARGET_MANIFEST).unwrap();
    tables
        .keys()
        .chain(std::iter::once(&"__diesel_schema_migrations".to_owned()))
        .map(|table| {
            let values = source29::postgres::rows(
                c,
                &format!("SELECT to_jsonb(t)::text AS value FROM \"{table}\" t ORDER BY value"),
            );
            (
                table.clone(),
                format!("{:x}", Sha256::digest(serde_json::to_vec(&values).unwrap())),
            )
        })
        .collect()
}

#[tokio::test]
async fn sqlite_source29_tool_history_survives30_and_blocks31_and_current32_atomically() {
    let db = source29::nonempty_sqlite("source29-tools-preserved.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    phase3::current_sqlite(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    super::sqlite::assert_preserved(&mut c);
    assert_eq!(
        rows(
            &mut c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM request_record_tool"
        ),
        ["1"]
    );
    let before = snapshot(&mut c);
    let error = v24::migrate_sqlite(&mut c, NOW, v24::FailurePoint::None).unwrap_err();
    assert_eq!(error.code, v24::MigrationCode::SourceBoundary);
    assert!(
        error
            .to_string()
            .contains("requires empty Source30 request_record_tool")
    );
    assert_eq!(snapshot(&mut c), before);
    let error = StartupDatabaseConnection::establish(db.database_url(), Duration::from_secs(5))
        .err()
        .expect("normal Current32 startup must reject historical tools too");
    assert!(
        error
            .to_string()
            .contains("requires empty Source30 request_record_tool")
    );
    assert_eq!(snapshot(&mut c), before);
    phase3::validate_target_sqlite(&mut c).unwrap();
    db.runtime().close_and_drain().await;
}

#[test]
fn sqlite_current30_new_step_failure_rolls_back_the_entire_empty_and_historical_prefix() {
    use phase3::FailurePoint as F;
    for steps in [0, 16, 28, 29] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current30-fault.sqlite");
        let mut c = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
        c.batch_execute(
            "PRAGMA foreign_keys=ON; PRAGMA legacy_alter_table=OFF; PRAGMA temp_store=MEMORY",
        )
        .unwrap();
        if steps > 0 {
            phase2::historical_sqlite(&mut c, steps).unwrap();
        }
        let before = snapshot(&mut c);
        let modes = rows(
            &mut c,
            "SELECT json_array(foreign_keys,legacy_alter_table,temp_store) AS value FROM pragma_foreign_keys,pragma_legacy_alter_table,pragma_temp_store",
        );
        for fault in [
            F::AfterSnapshot,
            F::AfterCopy,
            F::AfterRetirement,
            F::BeforeConstraintsRestore,
            F::BeforeRegistration,
        ] {
            assert!(
                phase3::current_sqlite(&mut c, NOW, fault)
                    .unwrap_err()
                    .contains("InjectedFailure"),
                "prefix{steps} {fault:?}"
            );
            assert_eq!(snapshot(&mut c), before, "prefix{steps} {fault:?}");
            assert_eq!(
                rows(
                    &mut c,
                    "SELECT json_array(foreign_keys,legacy_alter_table,temp_store) AS value FROM pragma_foreign_keys,pragma_legacy_alter_table,pragma_temp_store"
                ),
                modes
            );
            assert_eq!(
                rows(
                    &mut c,
                    "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_temp_master"
                ),
                ["0"]
            );
        }
        phase3::current_sqlite(&mut c, NOW, F::None).unwrap();
        phase3::validate_target_sqlite(&mut c).unwrap();
    }
}

#[tokio::test]
async fn sqlite_current30_nonempty_failure_keeps_all55_source_tables_and_rejects_unsafe_checks() {
    let db = source29::nonempty_sqlite("current30-nonempty-fault.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    let before = snapshot(&mut c);
    assert!(
        phase3::current_sqlite(&mut c, NOW, phase3::FailurePoint::BeforeRegistration)
            .unwrap_err()
            .contains("InjectedFailure")
    );
    assert_eq!(snapshot(&mut c), before);
    source29::assert_boundary(&db);
    c.batch_execute("PRAGMA ignore_check_constraints=ON")
        .unwrap();
    assert!(
        phase3::current_sqlite(&mut c, NOW, phase3::FailurePoint::None)
            .unwrap_err()
            .contains("CHECK")
    );
    c.batch_execute("PRAGMA ignore_check_constraints=OFF")
        .unwrap();
    assert_eq!(snapshot(&mut c), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_source29_tool_history_survives30_and_blocks31_and_current32_atomically() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated phase3 PG17 URL");
    use source29::postgres as pg;
    pg::validate_url(&url).unwrap();
    let db = pg::nonempty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    phase3::current_postgres(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    super::postgres::assert_preserved(&mut c);
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT count(*)::text AS value FROM request_record_tool"
        ),
        [serde_json::json!(1)]
    );
    let before = pg::catalog(&mut c);
    let facts = current_postgres_fingerprints(&mut c);
    let error = v24::migrate_postgres(&mut c, NOW, v24::FailurePoint::None).unwrap_err();
    assert_eq!(error.code, v24::MigrationCode::SourceBoundary);
    assert!(
        error
            .to_string()
            .contains("requires empty Source30 request_record_tool")
    );
    assert_eq!(pg::catalog(&mut c), before);
    assert_eq!(current_postgres_fingerprints(&mut c), facts);
    let error = StartupDatabaseConnection::establish(&url, Duration::from_secs(5))
        .err()
        .expect("normal Current32 startup must reject historical tools too");
    assert!(
        error
            .to_string()
            .contains("requires empty Source30 request_record_tool")
    );
    assert_eq!(pg::catalog(&mut c), before);
    assert_eq!(current_postgres_fingerprints(&mut c), facts);
    phase3::validate_target_postgres(&mut c).unwrap();
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_current30_new_step_failures_keep_complete_older_prefix_and_source29() {
    use phase3::FailurePoint as F;
    use source29::postgres as pg;
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated phase3 PG17 URL");
    pg::validate_url(&url).unwrap();
    for steps in [0, 16, 28] {
        cyder_database::TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            pg::DATABASE,
            "postgres",
        );
        let mut c = PgConnection::establish(&url).unwrap();
        if steps > 0 {
            phase2::historical_postgres(&mut c, steps).unwrap();
        }
        let before = pg::catalog(&mut c);
        let marker = pg::rows(
            &mut c,
            "SELECT json_build_array(count(*))::text AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_name='__diesel_schema_migrations'",
        );
        for fault in [
            F::AfterSnapshot,
            F::AfterCopy,
            F::AfterRetirement,
            F::BeforeConstraintsRestore,
            F::BeforeRegistration,
        ] {
            assert!(
                phase3::current_postgres(&mut c, NOW, fault)
                    .unwrap_err()
                    .contains("InjectedFailure"),
                "prefix{steps} {fault:?}"
            );
            assert_eq!(pg::catalog(&mut c), before, "prefix{steps} {fault:?}");
            assert_eq!(
                pg::rows(
                    &mut c,
                    "SELECT json_build_array(count(*))::text AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_name='__diesel_schema_migrations'"
                ),
                marker
            );
        }
        phase3::current_postgres(&mut c, NOW, F::None).unwrap();
        phase3::validate_target_postgres(&mut c).unwrap();
    }
    let db = pg::nonempty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    let before = pg::catalog(&mut c);
    let facts = pg::fingerprints(&mut c);
    assert!(
        phase3::current_postgres(&mut c, NOW, F::BeforeRegistration)
            .unwrap_err()
            .contains("InjectedFailure")
    );
    assert_eq!(pg::catalog(&mut c), before);
    assert_eq!(pg::fingerprints(&mut c), facts);
    db.runtime().close_and_drain().await;
}
