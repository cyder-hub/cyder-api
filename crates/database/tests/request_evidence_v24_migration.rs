use cyder_database::{
    TestDatabase,
    terminal_v23::TerminalStoreV23,
    terminal_v24::TerminalStoreV24,
    test_support::{phase3_terminal, source30, v24_migration as v24, v24_terminal},
};
use cyder_domain::cost::accounting::AccountingMode;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type=Text)]
    value: String,
}
fn number(c: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<Number>(c)
        .unwrap()
        .value
}
fn rows(c: &mut SqliteConnection, sql: &str) -> Vec<String> {
    diesel::sql_query(sql)
        .load::<TextRow>(c)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
fn catalog(c: &mut SqliteConnection) -> Vec<String> {
    rows(
        c,
        "SELECT json_array(type,name,tbl_name,sql) AS value FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY type,name",
    )
}
fn fingerprints(c: &mut SqliteConnection, skip_changed: bool) -> BTreeMap<String, Vec<String>> {
    let manifest: BTreeMap<String, Vec<String>> = serde_json::from_str(include_str!(
        "../src/bootstrap/database_refactor_phase3/target-manifest.json"
    ))
    .unwrap();
    manifest
        .into_iter()
        .filter(|(t, _)| {
            !skip_changed || !matches!(t.as_str(), "request_record_data" | "request_record_tool")
        })
        .map(|(t, columns)| {
            let columns = columns
                .iter()
                .map(|c| format!("quote(\"{c}\")"))
                .collect::<Vec<_>>()
                .join(",");
            let values = rows(
                c,
                &format!("SELECT json_array({columns}) AS value FROM \"{t}\" ORDER BY value"),
            );
            (t, values)
        })
        .collect()
}
fn edit(c: &mut SqliteConnection, sql: &str) {
    c.immediate_transaction::<_,diesel::result::Error,_>(|c| {
        c.batch_execute("DROP TRIGGER trg_phase2_request_record_data_immutable_update")?;
        c.batch_execute(sql)?;
        c.batch_execute("CREATE TRIGGER trg_phase2_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'phase2 fact is immutable'); END")
    }).unwrap();
}

async fn seed_source30_tool(db: &TestDatabase) {
    phase3_terminal::seed_tool(db).await;
    TerminalStoreV23::persist(db, phase3_terminal::input_with_tool(9003))
        .await
        .unwrap();
}

#[tokio::test]
async fn sqlite_source30_tool_history_is_rejected_before_snapshot_and_preserved() {
    let db = source30::nonempty_sqlite("v24-tool-history.db").await;
    seed_source30_tool(&db).await;
    db.runtime().close_and_drain().await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    assert_eq!(
        number(&mut c, "SELECT count(*) AS value FROM request_record_tool"),
        1
    );
    let before = fingerprints(&mut c, false);
    let schema = catalog(&mut c);
    let registrations = rows(
        &mut c,
        "SELECT json_array(version,run_on) AS value FROM __diesel_schema_migrations ORDER BY version",
    );
    for fault in [v24::FailurePoint::None, v24::FailurePoint::AfterSnapshot] {
        let error = v24::migrate_sqlite(&mut c, source30::AT, fault).unwrap_err();
        assert_eq!(error.code, v24::MigrationCode::SourceBoundary);
        assert_eq!(error.field, "requires empty Source30 request_record_tool");
        assert_eq!(fingerprints(&mut c, false), before);
        assert_eq!(catalog(&mut c), schema);
        assert_eq!(
            rows(
                &mut c,
                "SELECT json_array(version,run_on) AS value FROM __diesel_schema_migrations ORDER BY version"
            ),
            registrations
        );
        assert_eq!(
            number(&mut c, "SELECT count(*) AS value FROM sqlite_temp_master"),
            0
        );
    }
    let error = v24::current_sqlite(&mut c, source30::AT, v24::FailurePoint::None).unwrap_err();
    assert!(
        error.contains("requires empty Source30 request_record_tool"),
        "{error}"
    );
    assert_eq!(fingerprints(&mut c, false), before);
    assert_eq!(catalog(&mut c), schema);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(version,run_on) AS value FROM __diesel_schema_migrations ORDER BY version"
        ),
        registrations
    );
}

#[tokio::test]
async fn sqlite_current31_native_tool_history_allows_restart() {
    let db = cyder_database::test_support::provider_go_command::source31_sqlite(
        "v24-native-tool-restart.db",
    )
    .await;
    v24_terminal::seed(&db, AccountingMode::WalletAndCost, true).await;
    v24_terminal::seed_tool(&db).await;
    TerminalStoreV24::persist(&db, v24_terminal::input_with_tool(9001))
        .await
        .unwrap();
    db.runtime().close_and_drain().await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    assert_eq!(
        number(&mut c, "SELECT count(*) AS value FROM request_record_tool"),
        1
    );
    assert!(
        !v24::migrate_sqlite(&mut c, source30::AT, v24::FailurePoint::None)
            .unwrap()
            .applied
    );
    v24::current_sqlite(&mut c, source30::AT, v24::FailurePoint::None).unwrap();
    assert_eq!(
        number(&mut c, "SELECT count(*) AS value FROM request_record_tool"),
        1
    );
}

#[tokio::test]
async fn sqlite_source30_empty_exact_schema_and_restart() {
    let db = source30::empty_sqlite("v24-empty.db").await;
    db.runtime().close_and_drain().await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    let report = v24::migrate_sqlite(&mut c, source30::AT, v24::FailurePoint::None).unwrap();
    assert!(report.applied);
    assert_eq!(report.converted_requests, 0);
    v24::validate_sqlite(&mut c).unwrap();
    let manifest: BTreeMap<String, Vec<String>> =
        serde_json::from_str(v24::TARGET_MANIFEST).unwrap();
    assert_eq!(
        (
            manifest.len(),
            manifest.values().map(Vec::len).sum::<usize>(),
            manifest.values().map(Vec::len).max()
        ),
        (43, 401, Some(30))
    );
    assert_eq!(
        number(
            &mut c,
            "SELECT count(*) AS value FROM __diesel_schema_migrations"
        ),
        31
    );
    assert_eq!(
        number(
            &mut c,
            "SELECT count(*) AS value FROM pragma_table_info('request_record_data')"
        ),
        28
    );
    assert_eq!(
        number(
            &mut c,
            "SELECT count(*) AS value FROM pragma_table_info('request_record_tool')"
        ),
        26
    );
    assert!(
        !v24::migrate_sqlite(&mut c, source30::AT, v24::FailurePoint::None)
            .unwrap()
            .applied
    );
}

#[tokio::test]
async fn sqlite_actual_v22_v23_preserve_money_stale_line_prices_and_uncollected_diagnostics() {
    let db = source30::nonempty_sqlite("v24-history.db").await;
    db.runtime().close_and_drain().await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    assert_eq!(
        rows(
            &mut c,
            "SELECT CAST(record_format_version AS TEXT) AS value FROM request_record_data ORDER BY request_record_id"
        ),
        vec!["22", "23"]
    );
    // Frozen Source30 with retained money, but quantity/line evidence no longer re-rates.
    edit(
        &mut c,
        "UPDATE request_record_data SET billing_json=json_set(billing_json,'$.request_charge.amount_picos','9') WHERE request_record_id=9001",
    );
    c.batch_execute("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(32,30,10,'VALUATION_ONLY',NULL,120); UPDATE model_billing_profile SET current_version_id=32,revision=revision+1,updated_at=120 WHERE id=30; INSERT INTO fx_rate_fact VALUES(502,'USD','CNY',17,1,'MANUAL',NULL,NULL,120)").unwrap();
    let before = fingerprints(&mut c, true);
    assert_eq!(
        v24::migrate_sqlite(&mut c, source30::AT, v24::FailurePoint::None)
            .unwrap()
            .converted_requests,
        2
    );
    assert_eq!(fingerprints(&mut c, true), before);
    let money = rows(
        &mut c,
        "SELECT json_array(primary_amount_picos,primary_wallet_amount_picos,primary_usd_amount_picos,accounting_flags) AS value FROM request_record_data ORDER BY request_record_id",
    );
    assert_eq!(money, vec!["[10,10,10,7]", "[10,10,10,7]"]);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_extract(billing_json,'$.request_charge.amount_picos') AS value FROM request_record_data WHERE request_record_id=9001"
        ),
        vec!["9"]
    );
    let diagnostics: Vec<Value> = rows(
        &mut c,
        "SELECT diagnostic_json AS value FROM request_record_data ORDER BY request_record_id",
    )
    .iter()
    .map(|s| serde_json::from_str(s).unwrap())
    .collect();
    assert_eq!(
        diagnostics[0]["request"]["unavailable_reason"],
        "HISTORICAL_NOT_COLLECTED"
    );
    assert_eq!(
        diagnostics[1]["request"]["events"][0]["occurrence_count"],
        3
    );
    assert_eq!(
        diagnostics[1]["response"]["unavailable_reason"],
        "OBSERVATION_FAILED"
    );
    assert_eq!(
        number(&mut c, "SELECT count(*) AS value FROM request_record_tool"),
        0
    );
    v24::validate_sqlite(&mut c).unwrap();
}

#[tokio::test]
async fn sqlite_each_unrepresentable_financial_view_rolls_back_with_record_and_category() {
    for (column, field) in [
        ("cost_amount_picos", "cost original"),
        ("cost_usd_amount_picos", "cost USD"),
        ("wallet_usd_amount_picos", "wallet USD"),
    ] {
        let db = source30::nonempty_sqlite(&format!("v24-{column}.db")).await;
        db.runtime().close_and_drain().await;
        let mut c = SqliteConnection::establish(db.database_url()).unwrap();
        edit(
            &mut c,
            &format!("UPDATE request_record_data SET {column}=9 WHERE request_record_id=9001"),
        );
        let before = fingerprints(&mut c, false);
        let schema = catalog(&mut c);
        let error = v24::migrate_sqlite(&mut c, source30::AT, v24::FailurePoint::None).unwrap_err();
        assert_eq!(error.code, v24::MigrationCode::FinancialMismatch);
        assert_eq!(error.record_id, Some(9001));
        assert_eq!(error.field, field);
        assert_eq!(fingerprints(&mut c, false), before);
        assert_eq!(catalog(&mut c), schema);
        assert_eq!(
            number(
                &mut c,
                "SELECT count(*) AS value FROM __diesel_schema_migrations"
            ),
            30
        );
    }
}

#[tokio::test]
async fn sqlite_every_injected_stage_restores_schema_facts_registration_and_connection_pragmas() {
    let db = source30::nonempty_sqlite("v24-atomic.db").await;
    db.runtime().close_and_drain().await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    c.batch_execute(
        "PRAGMA foreign_keys=ON; PRAGMA legacy_alter_table=OFF; PRAGMA temp_store=MEMORY",
    )
    .unwrap();
    let before = fingerprints(&mut c, false);
    let schema = catalog(&mut c);
    for fault in [
        v24::FailurePoint::AfterSnapshot,
        v24::FailurePoint::AfterCopy,
        v24::FailurePoint::AfterReplace,
        v24::FailurePoint::BeforeRegistration,
    ] {
        assert_eq!(
            v24::migrate_sqlite(&mut c, source30::AT, fault)
                .unwrap_err()
                .code,
            v24::MigrationCode::InjectedFailure
        );
        assert_eq!(fingerprints(&mut c, false), before);
        assert_eq!(catalog(&mut c), schema);
        assert_eq!(
            number(&mut c, "SELECT count(*) AS value FROM sqlite_temp_master"),
            0
        );
        assert_eq!(
            number(
                &mut c,
                "SELECT foreign_keys AS value FROM pragma_foreign_keys"
            ),
            1
        );
        assert_eq!(
            number(
                &mut c,
                "SELECT legacy_alter_table AS value FROM pragma_legacy_alter_table"
            ),
            0
        );
        assert_eq!(
            number(&mut c, "SELECT temp_store AS value FROM pragma_temp_store"),
            2
        );
    }
}

#[test]
fn postgres_url_guard_is_specific_to_the_isolated_v24_database() {
    assert!(
        source30::validate_postgres_url(
            "postgresql://postgres@127.0.0.1:55444/cyder_request_evidence_v24_test"
        )
        .is_ok()
    );
    for url in [
        "postgresql://postgres@127.0.0.1:55444/production",
        "postgresql://postgres@db.example/cyder_request_evidence_v24_test",
        "postgresql://user@localhost/cyder_request_evidence_v24_test",
        "postgresql://postgres@localhost/cyder_request_evidence_v24_test?options=-csearch_path=public",
    ] {
        assert!(source30::validate_postgres_url(url).is_err());
    }
}

#[tokio::test]
async fn sqlite_current31_fresh_source30_equivalence_and_outer_chain_rollback() {
    let mut empty = SqliteConnection::establish(":memory:").unwrap();
    assert!(
        v24::current_sqlite(
            &mut empty,
            source30::AT,
            v24::FailurePoint::BeforeRegistration
        )
        .is_err()
    );
    assert_eq!(
        number(
            &mut empty,
            "SELECT count(*) AS value FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'"
        ),
        0
    );
    v24::current_sqlite(&mut empty, source30::AT, v24::FailurePoint::None).unwrap();
    let db = source30::empty_sqlite("v24-current31.db").await;
    db.runtime().close_and_drain().await;
    let mut upgraded = SqliteConnection::establish(db.database_url()).unwrap();
    v24::current_sqlite(&mut upgraded, source30::AT, v24::FailurePoint::None).unwrap();
    assert_eq!(catalog(&mut empty), catalog(&mut upgraded));
    assert_eq!(
        fingerprints(&mut empty, true),
        fingerprints(&mut upgraded, true)
    );
    v24::current_sqlite(&mut upgraded, source30::AT, v24::FailurePoint::None).unwrap();
    assert_eq!(
        number(
            &mut upgraded,
            "SELECT count(*) AS value FROM __diesel_schema_migrations"
        ),
        31
    );
}

#[tokio::test]
async fn sqlite_malformed_json_reference_and_posted_ledger_mismatches_preserve_source30() {
    for (label, statement) in [
        (
            "duplicate-json",
            r#"UPDATE request_record_data SET billing_json='{"usage":[],"usage":[]}' WHERE request_record_id=9001"#,
        ),
        (
            "missing-reference",
            "UPDATE request_record_data SET billing_json=json_set(billing_json,'$.rate_card_version_id','999999') WHERE request_record_id=9001",
        ),
        (
            "ledger-mismatch",
            "UPDATE request_record_data SET wallet_amount_picos=11 WHERE request_record_id=9001",
        ),
    ] {
        let db = source30::nonempty_sqlite(&format!("v24-{label}.db")).await;
        db.runtime().close_and_drain().await;
        let mut c = SqliteConnection::establish(db.database_url()).unwrap();
        edit(&mut c, statement);
        let before = fingerprints(&mut c, false);
        assert!(v24::migrate_sqlite(&mut c, source30::AT, v24::FailurePoint::None).is_err());
        assert_eq!(fingerprints(&mut c, false), before);
        assert_eq!(
            number(
                &mut c,
                "SELECT count(*) AS value FROM __diesel_schema_migrations"
            ),
            30
        );
    }
}

#[tokio::test]
async fn sqlite_unknown_null_money_becomes_zero_without_inventing_currency_or_diagnostics() {
    let db = source30::cost_only_sqlite("v24-null-money.db").await;
    db.runtime().close_and_drain().await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    edit(
        &mut c,
        "UPDATE request_record_data SET pricing_amount_picos=NULL,pricing_usd_amount_picos=NULL,cost_amount_picos=NULL,cost_usd_amount_picos=NULL,wallet_usd_amount_picos=NULL,pricing_status='UNRATED',cost_status='UNRATED',pricing_currency_code=NULL,primary_pricing_issue_flags=2 WHERE request_record_id=9001",
    );
    let before = fingerprints(&mut c, true);
    v24::migrate_sqlite(&mut c, source30::AT, v24::FailurePoint::None).unwrap();
    assert_eq!(fingerprints(&mut c, true), before);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(primary_amount_picos,primary_usd_amount_picos,primary_wallet_amount_picos,primary_pricing_currency_code,wallet_currency_code,diagnostic_json,accounting_flags,pricing_flags) AS value FROM request_record_data"
        ),
        vec!["[0,0,0,null,null,null,1,2]"]
    );
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 V24 database"]
async fn postgres17_source30_tool_history_is_rejected_before_snapshot_and_preserved() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated V24 PostgreSQL17 URL");
    let db = source30::nonempty_postgres(&url).await;
    seed_source30_tool(&db).await;
    db.runtime().close_and_drain().await;
    let mut c = PgConnection::establish(&url).unwrap();
    assert_eq!(
        diesel::sql_query("SELECT count(*) AS value FROM request_record_tool")
            .get_result::<Number>(&mut c)
            .unwrap()
            .value,
        1
    );
    let snapshot = |c: &mut PgConnection| {
        let manifest: BTreeMap<String, Vec<String>> = serde_json::from_str(include_str!(
            "../src/bootstrap/database_refactor_phase3/target-manifest.json"
        ))
        .unwrap();
        manifest
            .keys()
            .map(String::as_str)
            .chain(["__diesel_schema_migrations"])
            .map(|table| {
                let values = diesel::sql_query(format!(
                    "SELECT row_to_json(t)::text AS value FROM \"{table}\" t ORDER BY value"
                ))
                .load::<TextRow>(c)
                .unwrap()
                .into_iter()
                .map(|r| r.value)
                .collect::<Vec<_>>();
                (table.to_owned(), values)
            })
            .collect::<BTreeMap<_, _>>()
    };
    let before = snapshot(&mut c);
    let schema = v24::postgres_catalog(&mut c).unwrap();
    for fault in [v24::FailurePoint::None, v24::FailurePoint::AfterSnapshot] {
        let error = v24::migrate_postgres(&mut c, source30::AT, fault).unwrap_err();
        assert_eq!(error.code, v24::MigrationCode::SourceBoundary);
        assert_eq!(error.field, "requires empty Source30 request_record_tool");
        assert_eq!(snapshot(&mut c), before);
        assert_eq!(v24::postgres_catalog(&mut c).unwrap(), schema);
        assert_eq!(
            diesel::sql_query(
                "SELECT count(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()"
            )
            .get_result::<Number>(&mut c)
            .unwrap()
            .value,
            0
        );
    }
    let error = v24::current_postgres(&mut c, source30::AT, v24::FailurePoint::None).unwrap_err();
    assert!(
        error.contains("requires empty Source30 request_record_tool"),
        "{error}"
    );
    assert_eq!(snapshot(&mut c), before);
    assert_eq!(v24::postgres_catalog(&mut c).unwrap(), schema);
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 V24 database"]
async fn postgres17_source30_actual_v22_v23_money_schema_and_atomicity() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated V24 PostgreSQL17 URL");
    let db = source30::nonempty_postgres(&url).await;
    db.runtime().close_and_drain().await;
    let mut c = PgConnection::establish(&url).unwrap();
    let money = |c: &mut PgConnection| {
        diesel::sql_query("SELECT json_build_array(id,user_id,kind,amount_picos,request_record_id)::text AS value FROM credit_transaction ORDER BY id").load::<TextRow>(c).unwrap().into_iter().map(|r|r.value).collect::<Vec<_>>()
    };
    let before = money(&mut c);
    for column in [
        "cost_amount_picos",
        "cost_usd_amount_picos",
        "wallet_usd_amount_picos",
    ] {
        let edit = |c: &mut PgConnection, value: i64| {
            c.batch_execute(&format!("DROP TRIGGER trg_phase2_request_record_data_immutable ON request_record_data; UPDATE request_record_data SET {column}={value} WHERE request_record_id=9001; CREATE TRIGGER trg_phase2_request_record_data_immutable BEFORE DELETE OR UPDATE ON request_record_data FOR EACH ROW EXECUTE FUNCTION phase2_reject_fact_mutation()"))
        };
        edit(&mut c, 9).unwrap();
        let error =
            v24::migrate_postgres(&mut c, source30::AT, v24::FailurePoint::None).unwrap_err();
        assert_eq!(error.code, v24::MigrationCode::FinancialMismatch);
        assert_eq!(error.record_id, Some(9001));
        assert_eq!(money(&mut c), before);
        edit(&mut c, 10).unwrap();
    }
    for fault in [
        v24::FailurePoint::AfterSnapshot,
        v24::FailurePoint::AfterCopy,
        v24::FailurePoint::AfterReplace,
        v24::FailurePoint::BeforeRegistration,
    ] {
        let error = v24::migrate_postgres(&mut c, source30::AT, fault).unwrap_err();
        assert_eq!(
            error.code,
            v24::MigrationCode::InjectedFailure,
            "{fault:?}: {error:?}"
        );
        assert_eq!(money(&mut c), before);
    }
    assert_eq!(
        v24::migrate_postgres(&mut c, source30::AT, v24::FailurePoint::None)
            .unwrap()
            .converted_requests,
        2
    );
    assert_eq!(money(&mut c), before);
    let rows=diesel::sql_query("SELECT json_build_array(record_format_version,primary_amount_picos,primary_wallet_amount_picos,primary_usd_amount_picos)::text AS value FROM request_record_data ORDER BY request_record_id").load::<TextRow>(&mut c).unwrap();
    assert_eq!(
        rows.into_iter()
            .map(|r| serde_json::from_str::<Value>(&r.value).unwrap())
            .collect::<Vec<_>>(),
        vec![json!([24, 10, 10, 10]), json!([24, 10, 10, 10])]
    );
    v24::validate_postgres(&mut c).unwrap();
    assert!(
        !v24::migrate_postgres(&mut c, source30::AT, v24::FailurePoint::None)
            .unwrap()
            .applied
    );
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 V24 database"]
async fn postgres17_empty_source30_native_target_catalog_matches_reviewed_asset() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated V24 PostgreSQL17 URL");
    let db = source30::empty_postgres(&url).await;
    db.runtime().close_and_drain().await;
    let mut c = PgConnection::establish(&url).unwrap();
    c.batch_execute(include_str!(
        "../migrations/postgres_r102/2026-10-30-120000_request_evidence_v24/up.sql"
    ))
    .unwrap();
    let actual = v24::postgres_catalog(&mut c).unwrap();
    let expected: Value = serde_json::from_str(include_str!(
        "../src/bootstrap/request_evidence_v24/postgres-target-catalog.json"
    ))
    .unwrap();
    for key in [
        "columns",
        "constraints",
        "indexes",
        "protections",
        "functions",
    ] {
        let a = actual[key].as_array().unwrap();
        let e = expected[key].as_array().unwrap();
        let first = a.iter().zip(e).find(|(a, e)| a != e);
        assert_eq!(a.len(), e.len(), "{key} count");
        assert!(
            first.is_none(),
            "{key} first catalog definition difference: {first:?}"
        );
    }
    v24::validate_postgres(&mut c).unwrap();
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 V24 database"]
async fn postgres17_current31_fresh_source30_equivalence_and_outer_chain_rollback() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated V24 PostgreSQL17 URL");
    let mut c = source30::reset_postgres(&url);
    assert!(
        v24::current_postgres(&mut c, source30::AT, v24::FailurePoint::BeforeRegistration).is_err()
    );
    assert_eq!(diesel::sql_query("SELECT count(*) AS value FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relkind='r'").get_result::<Number>(&mut c).unwrap().value,0);
    v24::current_postgres(&mut c, source30::AT, v24::FailurePoint::None).unwrap();
    let fresh = v24::postgres_catalog(&mut c).unwrap();
    drop(c);
    let db = source30::empty_postgres(&url).await;
    db.runtime().close_and_drain().await;
    let mut c = PgConnection::establish(&url).unwrap();
    v24::current_postgres(&mut c, source30::AT, v24::FailurePoint::None).unwrap();
    assert_eq!(v24::postgres_catalog(&mut c).unwrap(), fresh);
    v24::current_postgres(&mut c, source30::AT, v24::FailurePoint::None).unwrap();
    assert_eq!(
        diesel::sql_query("SELECT count(*) AS value FROM __diesel_schema_migrations")
            .get_result::<Number>(&mut c)
            .unwrap()
            .value,
        31
    );
}
