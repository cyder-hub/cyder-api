#[path = "fixtures/user_foundation_baseline/mod.rs"]
mod baseline;
#[path = "fixtures/accounting_transition/mod.rs"]
#[allow(dead_code)]
mod older_source;
#[path = "fixtures/user_foundation_transition/mod.rs"]
mod transition;

use baseline::accounting::snapshot::rows;
use cyder_database::{TestDatabase, runtime::DatabaseBackendKind};
use diesel::{Connection, SqliteConnection, connection::SimpleConnection};
use std::collections::BTreeMap;

/// Compare every retained source column, including binary evidence, across
/// the entire schema. New owner columns and the retired quota table are the
/// only deliberate exclusions. Length-prefixed SQL-quoted cells preserve NULL,
/// binary, and separator-containing text without a lossy aggregate hash.
fn original_graph(
    database: &TestDatabase,
    columns: Option<&BTreeMap<String, Vec<String>>>,
) -> (BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<String>>) {
    let tables = if let Some(columns) = columns {
        columns.keys().cloned().collect::<Vec<_>>()
    } else {
        let query = match database.backend() {
            DatabaseBackendKind::Sqlite => {
                "SELECT name AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name NOT IN ('__diesel_schema_migrations','api_key_quota_rollup') ORDER BY name"
            }
            DatabaseBackendKind::Postgres => {
                "SELECT table_name AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' AND table_name NOT IN ('__diesel_schema_migrations','api_key_quota_rollup') ORDER BY table_name"
            }
        };
        rows(database, query)
    };
    let mut column_map = BTreeMap::new();
    let mut values = BTreeMap::new();
    for table in tables {
        assert!(
            table
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        );
        let source_columns = if let Some(columns) = columns {
            columns[&table].clone()
        } else {
            let query = match database.backend() {
                DatabaseBackendKind::Sqlite => {
                    format!("SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid")
                }
                DatabaseBackendKind::Postgres => format!(
                    "SELECT column_name AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='{table}' ORDER BY ordinal_position"
                ),
            };
            rows(database, &query)
                .into_iter()
                .filter(|column| !(table == "credit_account" && column == "api_key_id"))
                .collect::<Vec<_>>()
        };
        assert!(!source_columns.is_empty(), "{table}");
        let mut expressions = Vec::with_capacity(source_columns.len());
        for column in &source_columns {
            assert!(
                column
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
            );
            let quoted = match database.backend() {
                DatabaseBackendKind::Sqlite => format!("quote(\"{column}\")"),
                DatabaseBackendKind::Postgres => format!("quote_nullable(\"{column}\"::text)"),
            };
            expressions.push(format!("length({quoted}) || ':' || {quoted}"));
        }
        let query = format!(
            "SELECT {} AS value FROM \"{table}\"",
            expressions.join(" || ")
        );
        let mut records = rows(database, &query);
        records.sort();
        column_map.insert(table.clone(), source_columns);
        values.insert(table, records);
    }
    (column_map, values)
}

fn copied_request_sql(database: &TestDatabase, record_id: i64, owner: &str) -> String {
    let hash = match database.backend() {
        DatabaseBackendKind::Sqlite => format!("X'{}'", "c".repeat(64)),
        DatabaseBackendKind::Postgres => format!("decode('{}','hex')", "c".repeat(64)),
    };
    format!(
        "INSERT INTO request_record(\
        record_id,request_id,client_request_id,user_id,api_key_id,api_key_version_id,\
        api_key_credential_id,logical_model_id,logical_model_version_id,operation,\
        downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,\
        status,terminal_stage,visibility,error_code,received_at,persisted_at,total_duration_ms,\
        upstream_request_sent_after_ms,first_response_body_after_ms,first_token_after_ms,\
        evidence_schema_version,evidence_content_sha256,canonical_request_sha256)\
        SELECT {record_id},'00000000-0000-0000-0000-{record_id:012}',r.client_request_id,{owner},\
        r.api_key_id,r.api_key_version_id,r.api_key_credential_id,r.logical_model_id,\
        r.logical_model_version_id,r.operation,r.downstream_protocol,r.requested_model_name,\
        r.requested_model_namespace,r.requested_model_variant,r.status,r.terminal_stage,\
        r.visibility,r.error_code,r.received_at,r.persisted_at,r.total_duration_ms,\
        r.upstream_request_sent_after_ms,r.first_response_body_after_ms,r.first_token_after_ms,\
        r.evidence_schema_version,r.evidence_content_sha256,{hash}\
        FROM request_record r WHERE r.record_id=1002"
    )
}

async fn assert_retained_upgrade(database: &TestDatabase) {
    let sources = baseline::seed(database).await;
    let v19 = transition::v19::seed(database, &sources).await;
    assert_eq!(v19.envelope.request_record().api_key_id, 50);
    let before = baseline::snapshot(database);
    let generated = baseline::generated_evidence(database);
    let (source_columns, original_rows) = original_graph(database, None);
    assert!(transition::apply_with_duplicate_user_ids(database).is_err());
    assert_eq!(
        baseline::snapshot(database),
        before,
        "ID collision must roll back"
    );
    assert!(transition::apply(database, true).is_err());
    assert_eq!(
        baseline::snapshot(database),
        before,
        "failed DDL must roll back"
    );
    assert_eq!(baseline::generated_evidence(database), generated);
    assert_eq!(
        original_graph(database, Some(&source_columns)).1,
        original_rows
    );
    assert_eq!(baseline::markers(database).len(), 16);
    assert!(transition::apply(database, false).unwrap());
    assert_eq!(baseline::snapshot_migrated(database), before);
    assert_eq!(baseline::generated_evidence(database), generated);
    assert_eq!(
        original_graph(database, Some(&source_columns)).1,
        original_rows
    );
    assert_eq!(baseline::markers(database).len(), 17);
    assert_eq!(
        baseline::markers(database).last().unwrap(),
        transition::VERSION
    );
    assert!(!transition::apply(database, false).unwrap());
    assert_eq!(baseline::snapshot_migrated(database), before);
    assert_eq!(
        rows(
            database,
            "SELECT username || ':' || CASE WHEN is_enabled THEN '1' ELSE '0' END || ':' || COALESCE(CAST(rate_limit_rpm AS TEXT),'~') || ':' || COALESCE(CAST(max_concurrent_requests AS TEXT),'~') AS value FROM users ORDER BY username"
        ),
        ["chen:1:120:3", "retained-key:1:~:~", "zhaoyi:0:2:1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record r JOIN api_key k ON k.id=r.api_key_id AND k.user_id=r.user_id"
        ),
        ["7"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT u.username AS value FROM request_record r JOIN users u ON u.id=r.user_id WHERE r.record_id=3001"
        ),
        ["zhaoyi"],
        "deleted Key history keeps its migrated User"
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_settlement s JOIN request_record r ON r.record_id=s.request_record_id JOIN credit_account a ON a.id=s.credit_account_id AND a.user_id=r.user_id WHERE s.schema_version=3"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users u JOIN api_key k ON k.user_id=u.id JOIN credit_account a ON a.user_id=u.id WHERE u.id=k.id OR u.id=a.id"
        ),
        ["0"],
        "new User IDs must be independent of Key and account IDs"
    );
    let old_owner_column = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_table_info('credit_account') WHERE name='api_key_id'"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='credit_account' AND column_name='api_key_id'"
        }
    };
    assert_eq!(rows(database, old_owner_column), ["0"]);
    let old_quota_table = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM sqlite_master WHERE type='table' AND name='api_key_quota_rollup'"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_name='api_key_quota_rollup'"
        }
    };
    assert_eq!(rows(database, old_quota_table), ["0"]);
    let user_id = rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE username='chen'",
    )[0]
    .parse::<i64>()
    .unwrap();
    assert!(
        database
            .execute_batch("UPDATE users SET username='renamed' WHERE username='chen'")
            .await
            .is_err()
    );
    assert!(
        database
            .execute_batch(format!("UPDATE api_key SET user_id={user_id} WHERE id=60"))
            .await
            .is_err()
    );
    assert!(
        database
            .execute_batch(format!(
                "UPDATE credit_account SET user_id={user_id} WHERE id=80"
            ))
            .await
            .is_err()
    );
    database
        .execute_batch(format!(
            "BEGIN; {}; ROLLBACK;",
            copied_request_sql(database, 9001, "r.user_id")
        ))
        .await
        .unwrap();
    assert!(
        database
            .execute_batch(copied_request_sql(
                database,
                9002,
                "(SELECT id FROM users WHERE username='chen')"
            ))
            .await
            .is_err(),
        "a copied request with its original User succeeds above, so changing only its User must be rejected"
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE record_id=9002"
        ),
        ["0"]
    );
    assert!(database.execute_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at) VALUES(9003,'Chen','Chen',TRUE,0,1,1)").await.is_err());
    assert!(database.execute_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at) VALUES(9003,'new','   ',TRUE,0,1,1)").await.is_err());
    assert!(database.execute_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at) VALUES(9003,'new','\t',TRUE,0,1,1)").await.is_err());
    assert!(database.execute_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at) VALUES(9003,'new','\u{3000}',TRUE,0,1,1)").await.is_err());
    assert_eq!(baseline::snapshot_migrated(database), before);
    database.runtime().close_and_drain().await;
}

async fn assert_empty_upgrade(database: &TestDatabase) {
    assert!(transition::apply(database, false).unwrap());
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM users"
        ),
        ["0"]
    );
    assert_eq!(baseline::markers(database).len(), 17);
    assert!(!transition::apply(database, false).unwrap());
    database.runtime().close_and_drain().await;
}

async fn assert_preflight_failure(database: &TestDatabase, mutation: &str, message: &str) {
    baseline::seed(database).await;
    database.execute_batch(mutation).await.unwrap();
    let before = baseline::snapshot(database);
    let error = transition::apply(database, false).unwrap_err();
    assert!(error.contains(message), "{error}");
    assert_eq!(baseline::snapshot(database), before);
    assert_eq!(baseline::markers(database).len(), 16);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_source_upgrade_preserves_every_frozen_value_and_rolls_back_failure() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-foundation-migration.sqlite").await;
    assert_retained_upgrade(&database).await;
}

#[tokio::test]
async fn sqlite_empty_source_reaches_candidate_schema_once() {
    let database = TestDatabase::new_sqlite_source16_default("user-foundation-empty.sqlite").await;
    assert_empty_upgrade(&database).await;
}

#[tokio::test]
async fn sqlite_invalid_and_duplicate_deleted_key_names_stop_before_ddl() {
    for (name, mutation, message) in [
        (
            "uppercase",
            "UPDATE api_key SET current_name='Chen' WHERE id=90",
            "Key 90",
        ),
        (
            "whitespace",
            "UPDATE api_key SET current_name=' chen' WHERE id=90",
            "Key 90",
        ),
        (
            "illegal-character",
            "UPDATE api_key SET current_name='chen!' WHERE id=90",
            "Key 90",
        ),
        (
            "overlong",
            "UPDATE api_key SET current_name='abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklm' WHERE id=90",
            "Key 90",
        ),
        (
            "deleted-duplicate",
            "UPDATE api_key SET current_name='chen' WHERE id=60",
            "[60, 90]",
        ),
    ] {
        let database = TestDatabase::new_sqlite_source16_default(name).await;
        assert_preflight_failure(&database, mutation, message).await;
    }
}

#[tokio::test]
async fn sqlite_key_without_account_stops_before_ddl() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-foundation-unowned.sqlite").await;
    assert_preflight_failure(&database, "BEGIN; INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(95,96,'unowned',0,1,1); INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at) VALUES(96,95,1,'unowned',TRUE,'ALLOW',1); COMMIT;", "Key 95 has no Credit Account").await;
}

#[tokio::test]
async fn sqlite_orphan_account_is_rejected_before_candidate_ddl() {
    let database = TestDatabase::new_sqlite_source16_default("user-foundation-orphan.sqlite").await;
    baseline::seed(&database).await;
    let mut connection = SqliteConnection::establish(database.database_url()).unwrap();
    connection.batch_execute("PRAGMA foreign_keys=OFF; INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at) VALUES(999,999,'USD','OPEN',0,1,1); PRAGMA foreign_keys=ON;").unwrap();
    let error = transition::apply(&database, false).unwrap_err();
    assert!(error.contains("foreign-key violations"), "{error}");
    assert_eq!(baseline::markers(&database).len(), 16);
    assert_eq!(
        rows(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM sqlite_master WHERE type='table' AND name='users'"
        ),
        ["0"]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_noncurrent_marker_stops_before_ddl() {
    let database = TestDatabase::new_sqlite_source16_default("user-foundation-prefix.sqlite").await;
    baseline::seed(&database).await;
    database
        .execute_batch("DELETE FROM __diesel_schema_migrations WHERE version='20260924140000'")
        .await
        .unwrap();
    let before = baseline::snapshot(&database);
    let error = transition::apply(&database, false).unwrap_err();
    assert!(
        error.contains("unsupported User migration source"),
        "{error}"
    );
    assert_eq!(baseline::snapshot(&database), before);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_actual_older_schema_stops_before_any_candidate_ddl() {
    let database = older_source::sqlite_database("user-foundation-older-prefix.sqlite").await;
    let before = baseline::markers(&database);
    assert_eq!(before.len(), 13);
    let error = transition::apply(&database, false).unwrap_err();
    assert!(
        error.contains("unsupported User migration source"),
        "{error}"
    );
    assert_eq!(baseline::markers(&database), before);
    assert_eq!(
        rows(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM sqlite_master WHERE type='table' AND name='users'"
        ),
        ["0"]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_noncurrent_marker_stops_before_ddl() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    baseline::seed(&database).await;
    database
        .execute_batch("DELETE FROM __diesel_schema_migrations WHERE version='20260924140000'")
        .await
        .unwrap();
    let before = baseline::snapshot(&database);
    let error = transition::apply(&database, false).unwrap_err();
    assert!(
        error.contains("unsupported User migration source"),
        "{error}"
    );
    assert_eq!(baseline::snapshot(&database), before);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_source_upgrade_preserves_every_frozen_value_and_rolls_back_failure() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_retained_upgrade(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_empty_source_reaches_candidate_schema_once() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_empty_upgrade(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_invalid_and_duplicate_deleted_key_names_stop_before_ddl() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    for (mutation, message) in [
        (
            "UPDATE api_key SET current_name='Chen' WHERE id=90",
            "Key 90",
        ),
        (
            "UPDATE api_key SET current_name=' chen' WHERE id=90",
            "Key 90",
        ),
        (
            "UPDATE api_key SET current_name='chen!' WHERE id=90",
            "Key 90",
        ),
        (
            "UPDATE api_key SET current_name='abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklm' WHERE id=90",
            "Key 90",
        ),
        (
            "UPDATE api_key SET current_name='chen' WHERE id=60",
            "[60, 90]",
        ),
    ] {
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            baseline::POSTGRES_DATABASE,
            "postgres",
        );
        let database = TestDatabase::new_postgres_source16(&url).await;
        assert_preflight_failure(&database, mutation, message).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_key_without_account_stops_before_ddl() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_preflight_failure(&database, "BEGIN; INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(95,96,'unowned',0,1,1); INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at) VALUES(96,95,1,'unowned',TRUE,'ALLOW',1); COMMIT;", "Key 95 has no Credit Account").await;
}
