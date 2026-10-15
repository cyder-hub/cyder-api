//! Explicit database probes for cross-layer server regression tests.
//! Test-only SQL and connection handling remain beside the database fixtures.

use std::path::Path;

use cyder_database::TestDatabase;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Binary, Nullable, Text},
};
use serde::Serialize;

#[derive(QueryableByName)]
struct I64Row {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName)]
struct FingerprintRow {
    #[diesel(sql_type = Binary)]
    fingerprint: Vec<u8>,
}

#[derive(QueryableByName)]
struct EvidenceRow {
    #[diesel(sql_type = Binary)]
    fingerprint: Vec<u8>,
    #[diesel(sql_type = BigInt)]
    debit_count: i64,
    #[diesel(sql_type = BigInt)]
    debit_amount_picos: i64,
}

#[derive(QueryableByName)]
struct RequestOwnerRow {
    #[diesel(sql_type = BigInt)]
    user_id: i64,
    #[diesel(sql_type = Text)]
    username_snapshot: String,
}

#[derive(QueryableByName, Serialize)]
pub struct CommittedRecord {
    #[diesel(sql_type = BigInt)]
    pub record_id: i64,
    #[diesel(sql_type = Text)]
    pub request_id: String,
    #[diesel(sql_type = BigInt)]
    pub user_id: i64,
    #[diesel(sql_type = Text)]
    pub status: String,
    #[diesel(sql_type = Nullable<Text>)]
    pub error_code: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub error_summary: Option<String>,
    #[diesel(sql_type = Text)]
    pub terminal_stage: String,
    #[diesel(sql_type = BigInt)]
    pub persisted_at: i64,
    #[diesel(sql_type = BigInt)]
    pub received_at: i64,
    #[diesel(sql_type = BigInt)]
    pub total_duration_ms: i64,
}

pub fn install_retained_r105_source(
    db_url: &str,
    migrations: &Path,
    key_hash: &str,
    verifier: &str,
) {
    let mut dirs = std::fs::read_dir(migrations)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect::<Vec<_>>();
    dirs.sort();
    // This retained-source fixture intentionally ends at the 18-step User
    // login boundary. Later increments are tested separately.
    dirs.retain(|path| {
        path.file_name().is_some_and(|name| {
            name.to_string_lossy().split('_').next().unwrap() <= "2026-09-28-120000"
        })
    });
    assert_eq!(dirs.len(), 18);
    assert!(
        dirs[11]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .contains("r105_r109")
    );
    let mut conn = SqliteConnection::establish(db_url).unwrap();
    conn.batch_execute("PRAGMA foreign_keys=OFF;").unwrap();
    let mut versions = Vec::new();
    for dir in &dirs[..11] {
        let sql = std::fs::read_to_string(dir.join("up.sql")).unwrap();
        conn.batch_execute(&sql).unwrap();
        versions.push(
            dir.file_name()
                .unwrap()
                .to_string_lossy()
                .split('_')
                .next()
                .unwrap()
                .replace('-', ""),
        );
    }
    conn.batch_execute("CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);").unwrap();
    for version in versions {
        conn.batch_execute(&format!(
            "INSERT INTO __diesel_schema_migrations(version) VALUES('{version}');"
        ))
        .unwrap();
    }
    conn.batch_execute(&format!("BEGIN;
        INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(990001,990002,'retained_gateway_key',0,1000,1000);
        INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at) VALUES(990002,990001,1,'retained_gateway_key',1,'ALLOW',1000);
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at) VALUES(990003,990001,'{key_hash}','cy-old','-key',1000);
        INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at) VALUES(990004,990001,'USD','OPEN',0,1000,1000);
        INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES(990004,0,1000000000000,0,0,1000);
        INSERT INTO manager_credential(singleton_id,password_verifier,credential_epoch,created_at,updated_at) VALUES(1,'{verifier}','00000000-0000-4000-8000-000000000777',1000,1000);
        UPDATE diagnostic_settings SET default_api_key_id=990001,revision=1,updated_at=1000 WHERE id=1;
        COMMIT;" )).unwrap();
}

pub fn sqlite_diagnostic_default_key_id(db_url: &str) -> i64 {
    let mut conn = SqliteConnection::establish(db_url).unwrap();
    diesel::sql_query("SELECT default_api_key_id AS value FROM diagnostic_settings WHERE id=1")
        .get_result::<I64Row>(&mut conn)
        .unwrap()
        .value
}

pub fn sqlite_cost_evidence(db_url: &str, record_id: i64) -> (Vec<u8>, i64, i64) {
    let mut conn = SqliteConnection::establish(db_url).unwrap();
    let row = diesel::sql_query("SELECT f.input_fingerprint AS fingerprint, (SELECT COUNT(*) FROM credit_transaction WHERE request_record_id=? AND kind='COST_DEBIT') AS debit_count, (SELECT amount_picos FROM credit_transaction WHERE request_record_id=? AND kind='COST_DEBIT') AS debit_amount_picos FROM cost_fact f WHERE f.request_record_id=?")
        .bind::<BigInt, _>(record_id)
        .bind::<BigInt, _>(record_id)
        .bind::<BigInt, _>(record_id)
        .get_result::<EvidenceRow>(&mut conn).unwrap();
    (row.fingerprint, row.debit_count, row.debit_amount_picos)
}

pub fn sqlite_cost_fingerprint(db_url: &str, record_id: i64) -> Vec<u8> {
    let mut conn = SqliteConnection::establish(db_url).unwrap();
    diesel::sql_query(
        "SELECT input_fingerprint AS fingerprint FROM cost_fact WHERE request_record_id=?",
    )
    .bind::<BigInt, _>(record_id)
    .get_result::<FingerprintRow>(&mut conn)
    .unwrap()
    .fingerprint
}

pub fn sqlite_request_owner(db_url: &str, request_id: &str) -> (i64, String) {
    let mut conn = SqliteConnection::establish(db_url).unwrap();
    let row = diesel::sql_query(
        "SELECT user_id,username_snapshot FROM request_record WHERE request_id=?",
    )
    .bind::<Text, _>(request_id)
    .get_result::<RequestOwnerRow>(&mut conn)
    .unwrap();
    (row.user_id, row.username_snapshot)
}

pub async fn committed_records_after(database: TestDatabase, after: i64) -> Vec<CommittedRecord> {
    tokio::task::spawn_blocking(move || {
        let query = format!(
            "SELECT r.record_id,r.request_id,r.user_id,r.status,r.error_code,d.error_summary,r.terminal_stage,r.persisted_at,r.received_at,r.total_duration_ms FROM request_record r LEFT JOIN request_record_detail d ON d.request_record_id=r.record_id WHERE r.record_id>{after} ORDER BY r.record_id LIMIT 10000"
        );
        let url = database.database_url();
        if url.starts_with("postgres") {
            let mut conn = PgConnection::establish(url).unwrap();
            diesel::sql_query(query).load::<CommittedRecord>(&mut conn).unwrap()
        } else {
            let mut conn = SqliteConnection::establish(url).unwrap();
            diesel::sql_query(query).load::<CommittedRecord>(&mut conn).unwrap()
        }
    })
    .await
    .unwrap()
}

pub async fn pending_statistics_count(database: TestDatabase) -> i64 {
    tokio::task::spawn_blocking(move || {
        let query = "SELECT COUNT(*) AS value FROM statistics_ingest_state WHERE status='PENDING'";
        let url = database.database_url();
        if url.starts_with("postgres") {
            let mut conn = PgConnection::establish(url).unwrap();
            diesel::sql_query(query)
                .get_result::<I64Row>(&mut conn)
                .unwrap()
                .value
        } else {
            let mut conn = SqliteConnection::establish(url).unwrap();
            diesel::sql_query(query)
                .get_result::<I64Row>(&mut conn)
                .unwrap()
                .value
        }
    })
    .await
    .unwrap()
}

/// Read-only shape/evidence probe for the Current diagnostic compatibility tests.
pub fn sqlite_phase1_diagnostic_shape(
    url: &str,
    request_id: Option<&str>,
) -> (Vec<(String, i64)>, i64, Option<String>) {
    use diesel::OptionalExtension;
    #[derive(QueryableByName)]
    struct Payload {
        #[diesel(sql_type = Text)]
        value: String,
    }
    let mut conn = SqliteConnection::establish(url).unwrap();
    let tables = [
        "diagnostic_settings",
        "request_diagnostic_context",
        "request_transform_segment_projection",
        "request_transform_issue_projection",
    ];
    let shape = tables
        .into_iter()
        .map(|table| {
            let n = diesel::sql_query(format!(
                "SELECT CAST(COUNT(*) AS BIGINT) AS value FROM pragma_table_info('{table}')"
            ))
            .get_result::<I64Row>(&mut conn)
            .unwrap()
            .value;
            (table.to_owned(), n)
        })
        .collect();
    let transforms=diesel::sql_query("SELECT CAST((SELECT COUNT(*) FROM request_transform_segment_projection)+(SELECT COUNT(*) FROM request_transform_issue_projection) AS BIGINT) AS value").get_result::<I64Row>(&mut conn).unwrap().value;
    let context=request_id.and_then(|id| {
        assert!(cyder_domain::request_evidence::RequestRecordId::parse(id).is_ok());
        diesel::sql_query("SELECT d.context_payload AS value FROM request_diagnostic_context d JOIN request_record r ON r.record_id=d.request_record_id WHERE r.request_id=$1").bind::<Text,_>(id).get_result::<Payload>(&mut conn).optional().unwrap().map(|v|v.value)
    });
    (shape, transforms, context)
}
