#[path = "fixtures/home_usage_accounting/mod.rs"]
#[allow(dead_code)]
mod fixture;
#[path = "fixtures/accounting_transition/mod.rs"]
mod transition;

use cyder_database::{TestDatabase, runtime::DatabaseBackendKind};
use fixture::snapshot::rows;

async fn assert_v2_usd_retention(database: &TestDatabase) {
    fixture::seed(database).await;
    assert!(transition::apply(database, false).unwrap());
    let source = rows(
        database,
        "SELECT CAST(request_record_id AS TEXT) || ':' || CAST(component_ordinal AS TEXT) AS value FROM cost_component ORDER BY request_record_id,component_ordinal LIMIT 1",
    );
    let (request_id, ordinal) = source[0].split_once(':').unwrap();
    let request_id: i64 = request_id.parse().unwrap();
    let ordinal: i64 = ordinal.parse().unwrap();
    let (blob_a, blob_b, migration, hex) = match database.backend() {
        DatabaseBackendKind::Sqlite => (
            "X'010203'",
            "X'040506'",
            include_str!("../migrations/sqlite_r102/2026-09-24-130000_usd_amount_kind/up.sql"),
            "lower(hex(input_fingerprint)) || ':' || lower(hex(canonical_sha256))",
        ),
        DatabaseBackendKind::Postgres => (
            "decode('010203','hex')",
            "decode('040506','hex')",
            include_str!("../migrations/postgres_r102/2026-09-24-130000_usd_amount_kind/up.sql"),
            "encode(input_fingerprint,'hex') || ':' || encode(canonical_sha256,'hex')",
        ),
    };
    database.execute_batch(format!(
        "INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at) VALUES({request_id},2,'COMPLETE',5,{blob_a},{blob_b},'LEGACY',123); \
         INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,fx_numerator,fx_denominator,usd_amount_picos) VALUES({request_id},{ordinal},'USD',5,1,1,5);"
    )).await.unwrap();
    let old_fact = rows(
        database,
        &format!(
            "SELECT CAST(request_record_id AS TEXT) || ':' || CAST(schema_version AS TEXT) || ':' || source_coverage || ':' || CAST(usd_amount_picos AS TEXT) || ':' || {hex} || ':' || capture_source || ':' || CAST(created_at AS TEXT) AS value FROM cost_usd_fact WHERE request_record_id={request_id}"
        ),
    );
    let old_component = rows(
        database,
        &format!(
            "SELECT CAST(request_record_id AS TEXT) || ':' || CAST(component_ordinal AS TEXT) || ':' || source_currency_code || ':' || CAST(source_amount_picos AS TEXT) || ':' || CAST(fx_numerator AS TEXT) || ':' || CAST(fx_denominator AS TEXT) || ':' || CAST(usd_amount_picos AS TEXT) AS value FROM cost_usd_component WHERE request_record_id={request_id}"
        ),
    );
    database.execute_batch(migration).await.unwrap();
    let new_fact = rows(
        database,
        &format!(
            "SELECT CAST(request_record_id AS TEXT) || ':' || CAST(schema_version AS TEXT) || ':' || source_coverage || ':' || CAST(usd_amount_picos AS TEXT) || ':' || {hex} || ':' || capture_source || ':' || CAST(created_at AS TEXT) AS value FROM cost_usd_fact WHERE request_record_id={request_id} AND amount_kind='VALUATION'"
        ),
    );
    let new_component = rows(
        database,
        &format!(
            "SELECT CAST(request_record_id AS TEXT) || ':' || CAST(component_ordinal AS TEXT) || ':' || source_currency_code || ':' || CAST(source_amount_picos AS TEXT) || ':' || CAST(fx_numerator AS TEXT) || ':' || CAST(fx_denominator AS TEXT) || ':' || CAST(usd_amount_picos AS TEXT) AS value FROM cost_usd_component WHERE request_record_id={request_id} AND amount_kind='VALUATION'"
        ),
    );
    assert_eq!(new_fact, old_fact);
    assert_eq!(new_component, old_component);
    database.execute_batch(format!("INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind) VALUES({request_id},3,'COMPLETE',0,{blob_a},{blob_b},'WALLET',124,'WALLET_DEBIT')")).await.unwrap();
    assert_eq!(
        rows(
            database,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_usd_fact WHERE request_record_id={request_id}"
            )
        ),
        ["2"]
    );
    assert!(database.execute_batch(format!("UPDATE cost_usd_fact SET usd_amount_picos=9 WHERE request_record_id={request_id} AND amount_kind='VALUATION'")).await.is_err());
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_usd_kind_migration_keeps_v2_bytes() {
    let database = transition::sqlite_database("usd-kind-retained.sqlite").await;
    assert_v2_usd_retention(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_accounting_migration_test"]
async fn postgres17_usd_kind_migration_keeps_v2_bytes() {
    let url = fixture::dedicated_postgres_url(transition::POSTGRES_DATABASE);
    let database = transition::postgres_database(&url).await;
    assert_v2_usd_retention(&database).await;
}
