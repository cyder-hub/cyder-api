//! Frozen Current31 entry and historical boundary separation, on real schemas.
use super::preparation;
use cyder_database::{
    TestDatabase, current_rows,
    startup::StartupDatabaseConnection,
    test_support::{
        phase2_preparation as prep, phase2_source28_postgres as pg, phase3_preparation as phase3,
        source29, v24_migration as v24,
    },
};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection, sql_types::Text,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Duration};
const AT: i64 = 1_900_000_000_000;
const VERSION: &str = "20261030120000";

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type=Text)]
    value: String,
}
fn sqlite_text(c: &mut SqliteConnection, sql: &str) -> Vec<String> {
    diesel::sql_query(sql)
        .load::<TextRow>(c)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
fn pg_text(c: &mut PgConnection, sql: &str) -> Vec<String> {
    diesel::sql_query(sql)
        .load::<TextRow>(c)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
fn sqlite_snapshot(c: &mut SqliteConnection) -> (Vec<String>, BTreeMap<String, (usize, String)>) {
    let catalog = sqlite_text(
        c,
        "SELECT json_array(type,name,tbl_name,sql) AS value FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name",
    );
    let mut fingerprints = BTreeMap::new();
    for table in sqlite_text(
        c,
        "SELECT name AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    ) {
        let columns = sqlite_text(
            c,
            &format!("SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid"),
        );
        let cols = columns
            .iter()
            .map(|n| format!("quote(\"{n}\")"))
            .collect::<Vec<_>>()
            .join(",");
        let rows = sqlite_text(
            c,
            &format!("SELECT json_array({cols}) AS value FROM \"{table}\" ORDER BY value"),
        );
        fingerprints.insert(
            table,
            (
                rows.len(),
                format!("{:x}", Sha256::digest(serde_json::to_vec(&rows).unwrap())),
            ),
        );
    }
    (catalog, fingerprints)
}
fn pg_snapshot(c: &mut PgConnection) -> (Value, BTreeMap<String, (usize, String)>) {
    let catalog = pg::catalog(c);
    let mut fingerprints = BTreeMap::new();
    for table in pg_text(
        c,
        "SELECT table_name::text AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' ORDER BY table_name",
    ) {
        let rows = pg_text(
            c,
            &format!("SELECT row_to_json(t)::text AS value FROM \"{table}\" t ORDER BY value"),
        );
        fingerprints.insert(
            table,
            (
                rows.len(),
                format!("{:x}", Sha256::digest(serde_json::to_vec(&rows).unwrap())),
            ),
        );
    }
    (catalog, fingerprints)
}
fn sqlite_prefix(steps: usize) -> (tempfile::TempDir, String, SqliteConnection) {
    let dir = tempfile::tempdir().unwrap();
    let url = dir
        .path()
        .join("prefix.sqlite")
        .to_string_lossy()
        .into_owned();
    let mut c = SqliteConnection::establish(&url).unwrap();
    c.batch_execute(
        "PRAGMA foreign_keys=ON; PRAGMA legacy_alter_table=OFF; PRAGMA temp_store=MEMORY",
    )
    .unwrap();
    if steps != 0 {
        prep::historical_sqlite(&mut c, steps).unwrap();
    }
    (dir, url, c)
}
fn fresh_pg() -> (String, PgConnection) {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL17 fixture URL");
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    let c = PgConnection::establish(&url).unwrap();
    (url, c)
}
// Current32 product startup is covered by provider_go_command_migration.
fn frozen31_startup(url: &str, _timeout: Duration) -> Result<(), String> {
    if url.starts_with("postgres") {
        let mut c = PgConnection::establish(url).map_err(|e| e.to_string())?;
        v24::current_postgres(&mut c, AT, v24::FailurePoint::None)
    } else {
        let mut c = SqliteConnection::establish(url).map_err(|e| e.to_string())?;
        v24::current_sqlite(&mut c, AT, v24::FailurePoint::None)
    }
}
fn assert_sqlite31(c: &mut SqliteConnection) {
    let versions = sqlite_text(
        c,
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    );
    assert_eq!(versions.len(), 31);
    assert_eq!(versions.last().unwrap(), VERSION);
    v24::validate_sqlite(c).unwrap();
}
fn assert_pg31(c: &mut PgConnection) {
    let versions = pg_text(
        c,
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    );
    assert_eq!(versions.len(), 31);
    assert_eq!(versions.last().unwrap(), VERSION);
    v24::validate_postgres(c).unwrap();
}

#[test]
fn current31_diesel_schemas_match_all_manifest_columns_types_and_primary_keys() {
    for (backend, schema) in [
        ("sqlite", include_str!("../../src/schema/sqlite.rs")),
        ("postgres", include_str!("../../src/schema/postgres.rs")),
    ] {
        let mut actual = BTreeMap::new();
        for block in schema.split("diesel::table! {").skip(1) {
            let (head, body) = block.trim_start().split_once('{').unwrap();
            let (name, pk) = head.trim().split_once(" (").unwrap();
            let pk = pk
                .trim_end_matches(')')
                .split(',')
                .map(str::trim)
                .collect::<Vec<_>>();
            let columns = body
                .split('}')
                .next()
                .unwrap()
                .lines()
                .filter_map(|l| l.trim().trim_end_matches(',').split_once(" -> "))
                .map(|(n, t)| (n.to_owned(), t.to_owned()))
                .collect::<Vec<_>>();
            actual.insert(name, (columns, pk));
        }
        assert_eq!(actual.len(), 43);
        let source: Value = serde_json::from_str(source29::SCHEMA_MANIFEST).unwrap();
        let manifest: BTreeMap<String, Vec<String>> =
            serde_json::from_str(v24::TARGET_MANIFEST).unwrap();
        let target: Value = serde_json::from_str(include_str!(
            "../../src/bootstrap/request_evidence_v24/postgres-target-catalog.json"
        ))
        .unwrap();
        for (name, cols) in &manifest {
            let prior = source["tables"][name]["columns"].as_array().unwrap();
            let expected = cols
                .iter()
                .map(|column| {
                    if matches!(name.as_str(), "request_record_data" | "request_record_tool") {
                        let c = target["columns"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|c| {
                                c["table_name"] == name.as_str()
                                    && c["column_name"] == column.as_str()
                            })
                            .unwrap();
                        let base = match c["data_type"].as_str().unwrap() {
                            "bigint" => "BigInt",
                            "integer" => "Integer",
                            "smallint" => "SmallInt",
                            "text" => "Text",
                            "boolean" => "Bool",
                            "bytea" if backend == "sqlite" => "Binary",
                            "bytea" => "Bytea",
                            other => panic!("unreviewed V24 type {other}"),
                        };
                        return (
                            column.clone(),
                            if c["is_nullable"] == "YES" {
                                format!("Nullable<{base}>")
                            } else {
                                base.to_owned()
                            },
                        );
                    }
                    let name = column;
                    if let Some(c) = prior.iter().find(|c| c["name"] == name.as_str()) {
                        let base = match c["diesel_type"].as_str().unwrap() {
                            "Int8" => "BigInt",
                            "Int4" => "Integer",
                            "Int2" => "SmallInt",
                            "Bytea" if backend == "sqlite" => "Binary",
                            s => s,
                        };
                        (
                            name.clone(),
                            if c["nullable"] == true {
                                format!("Nullable<{base}>")
                            } else {
                                base.to_string()
                            },
                        )
                    } else {
                        (
                            name.clone(),
                            match name.as_str() {
                                "upstream_request_sent_after_ms" | "target_id" => {
                                    "Nullable<BigInt>"
                                }
                                "diagnostic_json" => "Nullable<Text>",
                                "request_source"
                                | "request_transform_status"
                                | "response_transform_status"
                                | "result"
                                | "detail_json" => "Text",
                                other => panic!("unreviewed new Current column {other}"),
                            }
                            .to_string(),
                        )
                    }
                })
                .collect::<Vec<_>>();
            assert_eq!(actual[name.as_str()].0, expected, "{backend}.{name}");
            let mut primary = prior
                .iter()
                .filter(|c| c["pk_position"].as_u64().unwrap() > 0)
                .collect::<Vec<_>>();
            primary.sort_by_key(|c| c["pk_position"].as_u64().unwrap());
            assert_eq!(
                actual[name.as_str()].1,
                if name == "request_record_tool" {
                    vec!["request_record_id", "tool_ordinal"]
                } else {
                    primary
                        .iter()
                        .map(|c| c["name"].as_str().unwrap())
                        .collect::<Vec<_>>()
                },
                "{backend}.{name} PK"
            );
        }
    }
}

#[tokio::test]
async fn current31_sqlite_default_fixture_and_real_empty_startup_use31_while_source16_is_pinned() {
    let db = cyder_database::test_support::provider_go_command::source31_sqlite(
        "current31-default.sqlite",
    )
    .await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    assert_sqlite31(&mut c);
    let before = sqlite_snapshot(&mut c);
    drop(frozen31_startup(db.database_url(), Duration::from_secs(5)).unwrap());
    assert_eq!(sqlite_snapshot(&mut c), before);
    db.runtime().close_and_drain().await;
    let old = TestDatabase::new_sqlite_source16_default("frozen16-default.sqlite").await;
    let mut c = SqliteConnection::establish(old.database_url()).unwrap();
    assert_eq!(
        sqlite_text(
            &mut c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM __diesel_schema_migrations"
        ),
        ["16"]
    );
    old.runtime().close_and_drain().await;
}

#[test]
fn current31_sqlite_all_fourteen_supported_prefixes_reach31_and_restart_without_writes() {
    for steps in 16..=29 {
        let (_dir, url, mut c) = sqlite_prefix(steps);
        assert_eq!(
            sqlite_text(
                &mut c,
                "SELECT CAST(count(*) AS TEXT) AS value FROM __diesel_schema_migrations"
            ),
            [steps.to_string()]
        );
        drop(frozen31_startup(&url, Duration::from_secs(5)).unwrap());
        assert_sqlite31(&mut c);
        let before = sqlite_snapshot(&mut c);
        drop(frozen31_startup(&url, Duration::from_secs(5)).unwrap());
        assert_eq!(sqlite_snapshot(&mut c), before, "prefix{steps}");
    }
}

#[test]
fn current31_sqlite_all_five_faults_roll_back_the_entire_original16_prefix_and_empty_database() {
    let faults = [
        prep::FailurePoint::AfterPreparation,
        prep::FailurePoint::AfterHistoryClear,
        prep::FailurePoint::AfterConfigCopy,
        prep::FailurePoint::BeforeConstraintsRestore,
        prep::FailurePoint::BeforeRegistration,
    ];
    for steps in [0, 16, 27] {
        let (_dir, _url, mut c) = sqlite_prefix(steps);
        let before = sqlite_snapshot(&mut c);
        let pragmas = sqlite_text(
            &mut c,
            "SELECT json_array(foreign_keys,legacy_alter_table,temp_store) AS value FROM pragma_foreign_keys,pragma_legacy_alter_table,pragma_temp_store",
        );
        for fault in faults {
            assert!(
                prep::current_sqlite(&mut c, AT, fault).is_err(),
                "prefix{steps} {fault:?}"
            );
            assert_eq!(sqlite_snapshot(&mut c), before, "prefix{steps} {fault:?}");
            assert_eq!(
                sqlite_text(
                    &mut c,
                    "SELECT json_array(foreign_keys,legacy_alter_table,temp_store) AS value FROM pragma_foreign_keys,pragma_legacy_alter_table,pragma_temp_store"
                ),
                pragmas
            );
            assert!(sqlite_text(&mut c, "SELECT name AS value FROM sqlite_temp_master").is_empty());
        }
        prep::current_sqlite(&mut c, AT, prep::FailurePoint::None).unwrap();
        assert_sqlite31(&mut c);
    }
}

#[tokio::test]
async fn current31_sqlite_nonempty_owner_equals_explicit31_and_typed_wallet_reads_are_native() {
    let expected = preparation::valid_source28("current31-oracle.sqlite").await;
    let mut a = super::sqlite::connect(&expected);
    prep::migrate_sqlite(&mut a, AT, prep::FailurePoint::None).unwrap();
    phase3::migrate_sqlite(&mut a, AT, phase3::FailurePoint::None).unwrap();
    v24::migrate_sqlite(&mut a, AT, v24::FailurePoint::None).unwrap();
    let expected_rows = sqlite_snapshot(&mut a)
        .1
        .into_iter()
        .filter(|(t, _)| t != "__diesel_schema_migrations")
        .collect::<BTreeMap<_, _>>();
    let db = preparation::valid_source28("current31-nonempty.sqlite").await;
    let mut c = super::sqlite::connect(&db);
    prep::current_sqlite(&mut c, AT, prep::FailurePoint::None).unwrap();
    assert_eq!(
        sqlite_snapshot(&mut c)
            .1
            .into_iter()
            .filter(|(t, _)| t != "__diesel_schema_migrations")
            .collect::<BTreeMap<_, _>>(),
        expected_rows
    );
    let wallets = diesel::sql_query("SELECT * FROM credit_account ORDER BY user_id")
        .load::<current_rows::sqlite::CreditAccountRow>(&mut c)
        .unwrap();
    assert_eq!(wallets.len(), 4);
    assert!(
        wallets
            .iter()
            .all(|w| w.available_amount_picos == 0 && w.consumed_amount_picos == 0)
    );
    c.batch_execute("UPDATE credit_account SET available_amount_picos=71 WHERE user_id=156124233170944; UPDATE system_setting SET value_json='false' WHERE setting_key='fx.automatic_enabled'").unwrap();
    let after = sqlite_snapshot(&mut c);
    drop(frozen31_startup(db.database_url(), Duration::from_secs(5)).unwrap());
    assert_eq!(sqlite_snapshot(&mut c), after);
    expected.runtime().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[test]
fn current31_sqlite_invalid_markers_caller_state_and_drift_are_rejected_atomically() {
    let (_dir, url, mut c) = sqlite_prefix(16);
    c.batch_execute(
        "CREATE TEMP TABLE caller_owned(value INTEGER); INSERT INTO caller_owned VALUES(73)",
    )
    .unwrap();
    let before = sqlite_snapshot(&mut c);
    assert!(
        prep::current_sqlite(&mut c, AT, prep::FailurePoint::None)
            .unwrap_err()
            .contains("temporary")
    );
    assert_eq!(
        sqlite_text(
            &mut c,
            "SELECT CAST(value AS TEXT) AS value FROM caller_owned"
        ),
        ["73"]
    );
    assert_eq!(sqlite_snapshot(&mut c), before);
    c.batch_execute("DROP TABLE caller_owned").unwrap();
    c.transaction::<_, diesel::result::Error, _>(|c| {
        assert!(
            prep::current_sqlite(c, AT, prep::FailurePoint::None)
                .unwrap_err()
                .contains("outer transaction")
        );
        Ok(())
    })
    .unwrap();
    c.batch_execute("DELETE FROM __diesel_schema_migrations WHERE version='20260918090000'")
        .unwrap();
    let before = sqlite_snapshot(&mut c);
    assert!(
        frozen31_startup(&url, Duration::from_secs(5))
            .err()
            .unwrap()
            .to_string()
            .contains("non-contiguous")
    );
    assert_eq!(sqlite_snapshot(&mut c), before);
    c.batch_execute("INSERT INTO __diesel_schema_migrations(version) VALUES('20260918090000'),('99999999999999')").unwrap();
    let before = sqlite_snapshot(&mut c);
    assert!(
        prep::current_sqlite(&mut c, AT, prep::FailurePoint::None)
            .unwrap_err()
            .contains("unknown")
    );
    assert_eq!(sqlite_snapshot(&mut c), before);
    c.batch_execute(
        "INSERT INTO __diesel_schema_migrations(version) VALUES('operator-secret-sentinel')",
    )
    .unwrap();
    let error = prep::current_sqlite(&mut c, AT, prep::FailurePoint::None).unwrap_err();
    assert!(error.contains("unknown") && !error.contains("operator-secret-sentinel"));
    c.batch_execute(
        "DELETE FROM __diesel_schema_migrations WHERE version='operator-secret-sentinel'",
    )
    .unwrap();
    c.batch_execute("DELETE FROM __diesel_schema_migrations WHERE version='99999999999999'")
        .unwrap();
    prep::current_sqlite(&mut c, AT, prep::FailurePoint::None).unwrap();
    c.batch_execute("CREATE INDEX unreviewed_drift ON request_record(received_at)")
        .unwrap();
    let before = sqlite_snapshot(&mut c);
    assert!(prep::current_sqlite(&mut c, AT, prep::FailurePoint::None).is_err());
    assert_eq!(sqlite_snapshot(&mut c), before);
}

#[test]
fn current31_sqlite_frozen28_startup_adapter_preserves_its_boundary_and_refuses_current31() {
    use cyder_domain::{credit::AccountCurrency, id::IdGenerator};
    let (_dir, url, mut c) = sqlite_prefix(16);
    let generator = IdGenerator::new(0);
    let start = || {
        StartupDatabaseConnection::establish_phase1_with_currency_for_test(
            &url,
            Duration::from_secs(5),
            &generator,
            AccountCurrency::Usd,
        )
    };
    drop(start().unwrap());
    assert_eq!(
        sqlite_text(
            &mut c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM __diesel_schema_migrations"
        ),
        ["28"]
    );
    assert_eq!(
        sqlite_text(
            &mut c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'__diesel_schema_migrations'"
        ),
        ["73"]
    );
    let before = sqlite_snapshot(&mut c);
    drop(start().unwrap());
    assert_eq!(sqlite_snapshot(&mut c), before);
    drop(frozen31_startup(&url, Duration::from_secs(5)).unwrap());
    assert_sqlite31(&mut c);
    let before = sqlite_snapshot(&mut c);
    assert!(start().is_err());
    assert_eq!(sqlite_snapshot(&mut c), before);
}

#[test]
#[ignore = "requires dedicated loopback PostgreSQL17 fixture"]
fn postgres17_current31_frozen28_startup_adapter_preserves_its_boundary_and_refuses_current31() {
    use cyder_domain::{credit::AccountCurrency, id::IdGenerator};
    let (url, mut c) = fresh_pg();
    prep::historical_postgres(&mut c, 16).unwrap();
    let generator = IdGenerator::new(0);
    let start = || {
        StartupDatabaseConnection::establish_phase1_with_currency_for_test(
            &url,
            Duration::from_secs(5),
            &generator,
            AccountCurrency::Usd,
        )
    };
    drop(start().unwrap());
    assert_eq!(
        pg_text(
            &mut c,
            "SELECT count(*)::text AS value FROM __diesel_schema_migrations"
        ),
        ["28"]
    );
    assert_eq!(
        pg_text(
            &mut c,
            "SELECT count(*)::text AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' AND table_name<>'__diesel_schema_migrations'"
        ),
        ["73"]
    );
    let before = pg_snapshot(&mut c);
    drop(start().unwrap());
    assert_eq!(pg_snapshot(&mut c), before);
    drop(frozen31_startup(&url, Duration::from_secs(5)).unwrap());
    assert_pg31(&mut c);
    let before = pg_snapshot(&mut c);
    assert!(start().is_err());
    assert_eq!(pg_snapshot(&mut c), before);
}

#[test]
#[ignore = "requires dedicated loopback PostgreSQL17 fixture"]
fn postgres17_current31_real_empty_startup_all_prefixes_and_read_only_restart() {
    for steps in std::iter::once(0).chain(16..=29) {
        let (url, mut c) = fresh_pg();
        if steps != 0 {
            prep::historical_postgres(&mut c, steps).unwrap();
        }
        drop(frozen31_startup(&url, Duration::from_secs(5)).unwrap());
        assert_pg31(&mut c);
        let before = pg_snapshot(&mut c);
        drop(frozen31_startup(&url, Duration::from_secs(5)).unwrap());
        assert_eq!(pg_snapshot(&mut c), before, "prefix{steps}");
    }
}

#[test]
#[ignore = "requires dedicated loopback PostgreSQL17 fixture"]
fn postgres17_current31_five_faults_restore_the_complete_original16_and_empty_prefix() {
    let faults = [
        prep::FailurePoint::AfterPreparation,
        prep::FailurePoint::AfterHistoryClear,
        prep::FailurePoint::AfterConfigCopy,
        prep::FailurePoint::BeforeConstraintsRestore,
        prep::FailurePoint::BeforeRegistration,
    ];
    for steps in [0, 16, 27] {
        let (_url, mut c) = fresh_pg();
        if steps != 0 {
            prep::historical_postgres(&mut c, steps).unwrap();
        }
        let before = pg_snapshot(&mut c);
        for fault in faults {
            assert!(prep::current_postgres(&mut c, AT, fault).is_err());
            assert_eq!(pg_snapshot(&mut c), before, "prefix{steps} {fault:?}");
        }
        prep::current_postgres(&mut c, AT, prep::FailurePoint::None).unwrap();
        assert_pg31(&mut c);
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 fixture"]
async fn postgres17_current31_nonempty_native_rows_and_normal_fixture_survive_restart() {
    let db = super::postgres::valid_source().await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    prep::current_postgres(&mut c, AT, prep::FailurePoint::None).unwrap();
    assert_pg31(&mut c);
    let wallets = diesel::sql_query("SELECT * FROM credit_account ORDER BY user_id")
        .load::<current_rows::postgres::CreditAccountRow>(&mut c)
        .unwrap();
    assert_eq!(wallets.len(), 4);
    assert!(
        wallets
            .iter()
            .all(|w| w.available_amount_picos == 0 && w.consumed_amount_picos == 0)
    );
    c.batch_execute(
        "UPDATE credit_account SET available_amount_picos=79 WHERE user_id=156124233170944",
    )
    .unwrap();
    let before = pg_snapshot(&mut c);
    let normal = TestDatabase::new_postgres(db.database_url()).await;
    assert_eq!(pg_snapshot(&mut c), before);
    normal.runtime().close_and_drain().await;
    db.runtime().close_and_drain().await;
}

#[test]
#[ignore = "requires dedicated loopback PostgreSQL17 fixture"]
fn postgres17_current31_rejects_invalid_markers_caller_state_and_catalog_drift() {
    let (url, mut c) = fresh_pg();
    prep::historical_postgres(&mut c, 16).unwrap();
    c.batch_execute(
        "CREATE TEMP TABLE caller_owned(value INTEGER); INSERT INTO caller_owned VALUES(73)",
    )
    .unwrap();
    let before = pg_snapshot(&mut c);
    assert!(
        prep::current_postgres(&mut c, AT, prep::FailurePoint::None)
            .unwrap_err()
            .contains("temporary")
    );
    assert_eq!(
        pg_text(&mut c, "SELECT value::text AS value FROM caller_owned"),
        ["73"]
    );
    assert_eq!(pg_snapshot(&mut c), before);
    c.batch_execute("DROP TABLE caller_owned").unwrap();
    c.transaction::<_, diesel::result::Error, _>(|c| {
        assert!(
            prep::current_postgres(c, AT, prep::FailurePoint::None)
                .unwrap_err()
                .contains("outer transaction")
        );
        Ok(())
    })
    .unwrap();
    c.batch_execute("DELETE FROM __diesel_schema_migrations WHERE version='20260918090000'")
        .unwrap();
    let before = pg_snapshot(&mut c);
    assert!(frozen31_startup(&url, Duration::from_secs(5)).is_err());
    assert_eq!(pg_snapshot(&mut c), before);
    c.batch_execute("INSERT INTO __diesel_schema_migrations(version) VALUES('20260918090000'),('99999999999999')").unwrap();
    let before = pg_snapshot(&mut c);
    assert!(
        prep::current_postgres(&mut c, AT, prep::FailurePoint::None)
            .unwrap_err()
            .contains("unknown")
    );
    assert_eq!(pg_snapshot(&mut c), before);
    c.batch_execute(
        "INSERT INTO __diesel_schema_migrations(version) VALUES('operator-secret-sentinel')",
    )
    .unwrap();
    let error = prep::current_postgres(&mut c, AT, prep::FailurePoint::None).unwrap_err();
    assert!(error.contains("unknown") && !error.contains("operator-secret-sentinel"));
    c.batch_execute(
        "DELETE FROM __diesel_schema_migrations WHERE version='operator-secret-sentinel'",
    )
    .unwrap();
    c.batch_execute("DELETE FROM __diesel_schema_migrations WHERE version='99999999999999'")
        .unwrap();
    prep::current_postgres(&mut c, AT, prep::FailurePoint::None).unwrap();
    c.batch_execute("CREATE INDEX unreviewed_drift ON request_record(received_at)")
        .unwrap();
    let before = pg_snapshot(&mut c);
    assert!(prep::current_postgres(&mut c, AT, prep::FailurePoint::None).is_err());
    assert_eq!(pg_snapshot(&mut c), before);
}

#[test]
#[ignore = "requires dedicated loopback PostgreSQL17 fixture"]
fn postgres17_current31_competing_empty_and16_startups_wait_before_any_registration_and_reset_once()
{
    use diesel::connection::InstrumentationEvent;
    use std::sync::{
        Arc, Barrier,
        atomic::{AtomicUsize, Ordering},
    };
    for steps in [0, 16] {
        let (url, mut owner) = fresh_pg();
        if steps != 0 {
            prep::historical_postgres(&mut owner, steps).unwrap();
        }
        let pid = pg_text(&mut owner, "SELECT pg_backend_pid()::text AS value")[0]
            .parse::<i64>()
            .unwrap();
        owner
            .batch_execute("BEGIN; SELECT pg_advisory_xact_lock(731702201,30)")
            .unwrap();
        let barrier = Arc::new(Barrier::new(3));
        let mut jobs = vec![];
        for label in ["cyder_current31_a", "cyder_current31_b"] {
            let url = url.clone();
            let barrier = barrier.clone();
            jobs.push(std::thread::spawn(move || {
                let mut c = PgConnection::establish(&url).unwrap();
                c.batch_execute(&format!("SET application_name='{label}'"))
                    .unwrap();
                let deletes = Arc::new(AtomicUsize::new(0));
                let count = deletes.clone();
                c.set_instrumentation(move |event: InstrumentationEvent<'_>| {
                    if let InstrumentationEvent::StartQuery { query, .. } = event {
                        let sql = query.to_string();
                        if sql
                            .trim_start()
                            .strip_prefix("DELETE FROM request_record")
                            .is_some_and(|tail| tail.starts_with(';') || tail.trim().is_empty())
                        {
                            count.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                });
                barrier.wait();
                prep::current_postgres(&mut c, AT, prep::FailurePoint::None).unwrap();
                deletes.load(Ordering::Relaxed)
            }));
        }
        barrier.wait();
        let mut observer = PgConnection::establish(&url).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let observed = loop {
            let count=pg_text(&mut observer,&format!("SELECT count(*)::text AS value FROM pg_stat_activity a WHERE a.datname=current_database() AND a.application_name IN ('cyder_current31_a','cyder_current31_b') AND a.wait_event_type='Lock' AND {pid}=ANY(pg_blocking_pids(a.pid))"))[0].parse::<usize>().unwrap();
            if count == 2 {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
            std::thread::yield_now();
        };
        owner.batch_execute("COMMIT").unwrap();
        let mut deletes = jobs
            .into_iter()
            .map(|j| j.join().unwrap())
            .collect::<Vec<_>>();
        deletes.sort();
        assert!(
            observed,
            "both Current owners must actually wait on the native transaction lock"
        );
        assert_eq!(
            deletes,
            [0, 2],
            "one startup performs the frozen28 and new29 resets; the other only validates"
        );
        assert_pg31(&mut owner);
    }
}
