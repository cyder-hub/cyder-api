use super::*;
use cyder_database::{TestDatabase, test_support::phase3_preparation as phase3};
use diesel::{QueryableByName, RunQueryDsl, sql_types::Text};
use std::{
    collections::BTreeMap,
    sync::{Arc, Barrier},
};

const NOW: i64 = 1_800_000_000_100;
#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type=Text)]
    value: String,
}
fn rows(c: &mut SqliteConnection, sql: &str) -> Vec<String> {
    diesel::sql_query(sql)
        .load::<TextRow>(c)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
fn connect(db: &TestDatabase) -> SqliteConnection {
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    c.batch_execute("PRAGMA foreign_keys=ON; PRAGMA legacy_alter_table=OFF; PRAGMA temp_store=MEMORY; PRAGMA busy_timeout=10000").unwrap();
    c
}
fn pragmas(c: &mut SqliteConnection) -> Vec<String> {
    rows(
        c,
        "SELECT json_array((SELECT foreign_keys FROM pragma_foreign_keys),(SELECT legacy_alter_table FROM pragma_legacy_alter_table),(SELECT temp_store FROM pragma_temp_store)) AS value",
    )
}
fn catalog(c: &mut SqliteConnection) -> Vec<String> {
    rows(
        c,
        "SELECT json_array(type,name,tbl_name,sql) AS value FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY type,name",
    )
}
fn fingerprint_projection(c: &mut SqliteConnection, query: &str) -> Value {
    let values = rows(c, query);
    json!({"rows":values.len(),"sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&values).unwrap()))})
}
// This acceptance uses the frozen source column order/oracle, independently of target manifest.
pub(super) fn assert_preserved(c: &mut SqliteConnection) {
    let frozen: Value = serde_json::from_str(source29::SCHEMA_MANIFEST).unwrap();
    let source: Value = serde_json::from_str(ORACLE).unwrap();
    let plan: Value = serde_json::from_str(PLAN).unwrap();
    for (table, schema) in frozen["tables"].as_object().unwrap() {
        let action = plan["tables"][table].as_str().unwrap();
        if action == "remove" || action == "clear_rebuild" {
            continue;
        }
        let fields = schema["columns"].as_array().unwrap().iter().map(|col| {
            let name=col["name"].as_str().unwrap();
            if table == "request_record_data" && name == "upstream_request_sent_after_ms" {
                "quote((SELECT r.upstream_request_sent_after_ms FROM request_record r WHERE r.record_id=request_record_data.request_record_id))".into()
            } else {format!("quote(\"{name}\")")}
        }).collect::<Vec<_>>().join(",");
        let filter = if table == "system_setting" {
            " WHERE setting_key<>'diagnostic.consumer_key_id'"
        } else {
            ""
        };
        let projection = fingerprint_projection(
            c,
            &format!(
                "SELECT json_array({fields}) AS value FROM \"{table}\"{filter} ORDER BY value"
            ),
        );
        assert_eq!(projection["rows"], source[table]["rows"], "{table}");
        assert_eq!(projection["sha256"], source[table]["sha256"], "{table}");
    }
    assert_eq!(
        rows(
            c,
            "SELECT json_array(value_json,schema_version,revision,updated_at) AS value FROM system_setting WHERE setting_key='diagnostic.consumer_key_id'"
        ),
        [json!(["null", 1, 0, NOW]).to_string()]
    );
    assert_eq!(
        rows(
            c,
            "SELECT json_array(request_source,request_transform_status,response_transform_status,diagnostic_json) AS value FROM request_record JOIN request_record_data ON record_id=request_record_id ORDER BY record_id"
        ),
        vec![json!(["STANDARD", "UNKNOWN", "UNKNOWN", null]).to_string(); 5]
    );
    let tables: Value = serde_json::from_str(phase3::TARGET_MANIFEST).unwrap();
    assert_eq!(tables.as_object().unwrap().len(), 43);
    assert_eq!(
        tables
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_array().unwrap().len())
            .sum::<usize>(),
        389
    );
    assert_eq!(
        rows(
            c,
            "SELECT json_array(count(*),max(n)) AS value FROM (SELECT count(*) AS n FROM sqlite_master m JOIN pragma_table_info(m.name) p WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%' AND m.name<>'__diesel_schema_migrations' GROUP BY m.name)"
        ),
        ["[43,30]"]
    );
    assert_eq!(
        rows(
            c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'"
        ),
        ["44"]
    );
    for (table, action) in plan["tables"].as_object().unwrap() {
        if action == "remove" {
            assert_eq!(
                rows(
                    c,
                    &format!(
                        "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_master WHERE name='{table}'"
                    )
                ),
                ["0"]
            );
        }
    }
    assert_eq!(
        rows(
            c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
    );
    assert_eq!(
        rows(
            c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM pragma_foreign_key_check"
        ),
        ["0"]
    );
    assert_eq!(
        rows(
            c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_temp_master"
        ),
        ["0"]
    );
}

#[tokio::test]
async fn sqlite_nonempty_29_to30_preserves_every_unapproved_fact_and_json_byte() {
    let db = source29::nonempty_sqlite("phase3-preserve.sqlite").await;
    let mut c = connect(&db);
    let before = pragmas(&mut c);
    assert!(
        phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None)
            .unwrap()
            .applied
    );
    assert_eq!(pragmas(&mut c), before);
    assert_preserved(&mut c);
    phase3::validate_target_sqlite(&mut c).unwrap();
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(count(*),max(version)) AS value FROM __diesel_schema_migrations"
        ),
        [json!([30, phase3::VERSION]).to_string()]
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_empty_source_reaches30_while_current31_and_frozen29_stay_independent() {
    let current = cyder_database::test_support::provider_go_command::source31_sqlite(
        "current31-independent.sqlite",
    )
    .await;
    cyder_database::test_support::v24_migration::validate_sqlite(&mut connect(&current)).unwrap();
    current.runtime().close_and_drain().await;
    let db = source29::empty_sqlite("phase3-empty.sqlite").await;
    let mut c = connect(&db);
    phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    phase3::validate_target_sqlite(&mut c).unwrap();
    assert_eq!(
        rows(
            &mut c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM request_record"
        ),
        ["0"]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(value_json,revision) AS value FROM system_setting WHERE setting_key='diagnostic.consumer_key_id'"
        ),
        ["[\"null\",0]"]
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_every_transaction_phase_and_preservation_mismatch_roll_back_exactly() {
    use phase3::FailurePoint as F;
    for fault in [
        F::AfterSnapshot,
        F::AfterCopy,
        F::AfterRetirement,
        F::BeforeConstraintsRestore,
        F::BeforeRegistration,
        F::CorruptRetainedJson,
    ] {
        let db = source29::nonempty_sqlite("phase3-rollback.sqlite").await;
        let mut c = connect(&db);
        let before = pragmas(&mut c);
        let objects = catalog(&mut c);
        let fingerprints = source29::fingerprints(&db);
        let error = phase3::migrate_sqlite(&mut c, NOW, fault).unwrap_err();
        assert_eq!(
            error.code,
            if fault == F::CorruptRetainedJson {
                phase3::MigrationCode::Preservation
            } else {
                phase3::MigrationCode::InjectedFailure
            }
        );
        assert_eq!(pragmas(&mut c), before);
        assert_eq!(catalog(&mut c), objects);
        assert_eq!(source29::fingerprints(&db), fingerprints);
        assert_eq!(
            rows(
                &mut c,
                "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_temp_master"
            ),
            ["0"]
        );
        source29::assert_boundary(&db);
        assert!(
            phase3::migrate_sqlite(&mut c, NOW, F::None)
                .unwrap()
                .applied
        );
        assert_preserved(&mut c);
        db.runtime().close_and_drain().await;
    }
}

fn insert_audit(c: &mut SqliteConnection) {
    c.batch_execute("INSERT INTO operation_audit(id,occurred_at,actor_user_id,operation_kind,result,target_kind,target_id,detail_json) VALUES(99001,1800000000200,7,'PROVIDER_CREATE','FAILED','PROVIDER',1,'{\"schema_version\":1,\"content\":{\"kind\":\"FAILED\",\"reason\":\"BUSINESS_REJECTED\"}}')").unwrap();
}

#[tokio::test]
async fn sqlite_restart_does_not_clear_new_records_or_reinitialize_setting() {
    let db = source29::nonempty_sqlite("phase3-restart.sqlite").await;
    let mut c = connect(&db);
    phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    insert_audit(&mut c);
    c.batch_execute("UPDATE system_setting SET value_json='8',revision=1,updated_at=1800000000200 WHERE setting_key='diagnostic.consumer_key_id'").unwrap();
    let before = catalog(&mut c);
    assert!(
        !phase3::migrate_sqlite(&mut c, NOW + 999, phase3::FailurePoint::BeforeRegistration)
            .unwrap()
            .applied
    );
    assert_eq!(catalog(&mut c), before);
    assert_eq!(
        rows(
            &mut c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(value_json,revision,updated_at) AS value FROM system_setting WHERE setting_key='diagnostic.consumer_key_id'"
        ),
        ["[\"8\",1,1800000000200]"]
    );
    c.batch_execute("DROP INDEX request_record_data_response_transform")
        .unwrap();
    assert_eq!(
        phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None)
            .unwrap_err()
            .code,
        phase3::MigrationCode::Catalog
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT CAST(count(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["1"]
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_unapproved_catalog_and_registration_are_rejected_without_cleanup() {
    for mutation in [
        "CREATE TABLE unapproved_reference(id INTEGER REFERENCES operations_event(id))",
        "CREATE VIEW unapproved_view AS SELECT * FROM operations_notification_outbox",
        "DROP INDEX idx_phase2_request_record_1",
        "DELETE FROM __diesel_schema_migrations WHERE version='20261014120000'",
    ] {
        let db = source29::nonempty_sqlite("phase3-bad-catalog.sqlite").await;
        let mut c = connect(&db);
        c.batch_execute(mutation).unwrap();
        let objects = catalog(&mut c);
        let fingerprints = source29::fingerprints(&db);
        let modes = pragmas(&mut c);
        let error = phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).unwrap_err();
        assert!(matches!(
            error.code,
            phase3::MigrationCode::Catalog | phase3::MigrationCode::SourceBoundary
        ));
        assert_eq!(catalog(&mut c), objects);
        assert_eq!(source29::fingerprints(&db), fingerprints);
        assert_eq!(pragmas(&mut c), modes);
        assert_eq!(
            rows(
                &mut c,
                "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_temp_master"
            ),
            ["0"]
        );
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn sqlite_illegal_source_values_and_foreign_keys_are_rejected_safely() {
    for assignment in [
        "known_input_tokens='synthetic-secret-must-not-leak'",
        "request_record_id=999999",
    ] {
        let db = source29::nonempty_sqlite("phase3-bad-values.sqlite").await;
        let mut c = connect(&db);
        let trigger: Vec<Value> = serde_json::from_str(source29::SQLITE_CATALOG).unwrap();
        let original = trigger
            .iter()
            .find(|o| o["name"] == "trg_phase2_request_record_data_immutable_update")
            .unwrap()["sql"]
            .as_str()
            .unwrap();
        c.batch_execute(&format!("PRAGMA foreign_keys=OFF; PRAGMA ignore_check_constraints=ON; DROP TRIGGER trg_phase2_request_record_data_immutable_update; UPDATE request_record_data SET {assignment} WHERE request_record_id=29001; {original}; PRAGMA ignore_check_constraints=OFF; PRAGMA foreign_keys=ON")).unwrap();
        let before = source29::fingerprints(&db);
        let objects = catalog(&mut c);
        let error = phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).unwrap_err();
        assert!(matches!(
            error.code,
            phase3::MigrationCode::Catalog | phase3::MigrationCode::InvalidSource
        ));
        assert!(!error.to_string().contains("synthetic-secret"));
        assert_eq!(source29::fingerprints(&db), before);
        assert_eq!(catalog(&mut c), objects);
        assert_eq!(
            rows(
                &mut c,
                "SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_temp_master"
            ),
            ["0"]
        );
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn sqlite_caller_transaction_temp_schema_clock_and_disabled_checks_are_preserved() {
    let db = source29::nonempty_sqlite("phase3-connection.sqlite").await;
    let mut c = connect(&db);
    let before = source29::fingerprints(&db);
    let modes = pragmas(&mut c);
    c.transaction::<_, diesel::result::Error, _>(|c| {
        assert_eq!(
            phase3::migrate_sqlite(c, NOW, phase3::FailurePoint::None)
                .unwrap_err()
                .code,
            phase3::MigrationCode::SourceBoundary
        );
        assert_eq!(pragmas(c), modes);
        Ok(())
    })
    .unwrap();
    c.batch_execute(
        "CREATE TEMP TABLE caller_owned(v TEXT); INSERT INTO caller_owned VALUES('keep')",
    )
    .unwrap();
    assert!(phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).is_err());
    assert_eq!(
        rows(&mut c, "SELECT v AS value FROM caller_owned"),
        ["keep"]
    );
    c.batch_execute("DROP TABLE caller_owned").unwrap();
    for invalid_now in [-1, 9_007_199_254_740_992] {
        assert!(phase3::migrate_sqlite(&mut c, invalid_now, phase3::FailurePoint::None).is_err());
    }
    c.batch_execute("PRAGMA ignore_check_constraints=ON")
        .unwrap();
    assert!(phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).is_err());
    c.batch_execute("PRAGMA ignore_check_constraints=OFF")
        .unwrap();
    assert_eq!(source29::fingerprints(&db), before);
    assert_eq!(pragmas(&mut c), modes);
    source29::assert_boundary(&db);
    db.runtime().close_and_drain().await;
}

fn insert_request(
    c: &mut SqliteConnection,
    replacements: &[(&str, &str)],
    version: &str,
) -> diesel::QueryResult<()> {
    let manifest: BTreeMap<String, Vec<String>> =
        serde_json::from_str(phase3::TARGET_MANIFEST).unwrap();
    c.transaction(|c| {
        for (table, key) in [
            ("request_record", "record_id"),
            ("request_record_data", "request_record_id"),
        ] {
            let columns = &manifest[table];
            let values = columns
                .iter()
                .map(|col| {
                    if col == key {
                        "99001".into()
                    } else if col == "request_id" {
                        "'00000000-0000-0000-0000-000000099001'".into()
                    } else if col == "record_format_version" {
                        version.into()
                    } else if let Some((_, value)) =
                        replacements.iter().find(|(name, _)| name == col)
                    {
                        (*value).to_string()
                    } else {
                        format!("\"{col}\"")
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
            let fields = columns
                .iter()
                .map(|col| format!("\"{col}\""))
                .collect::<Vec<_>>()
                .join(",");
            c.batch_execute(&format!(
                "INSERT INTO {table}({fields}) SELECT {values} FROM {table} WHERE {key}=29001"
            ))?;
        }
        Ok(())
    })
}

#[tokio::test]
async fn sqlite_new_request_format_statuses_json_and_original_ownership_are_enforced() {
    let db = source29::nonempty_sqlite("phase3-constraints.sqlite").await;
    let mut c = connect(&db);
    phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    for (replacements, version) in [
        (vec![], "22"),
        (vec![], "24"),
        (vec![("request_source", "'KEY_GUESSED'")], "23"),
        (vec![("request_transform_status", "'INCOMPLETE'")], "23"),
        (
            vec![("response_transform_status", "'STREAM_CONVERTED'")],
            "23",
        ),
        (vec![("diagnostic_json", "'[]'")], "23"),
        (vec![("diagnostic_json", "'broken-json'")], "23"),
        (vec![("upstream_request_sent_after_ms", "-1")], "23"),
        (vec![("api_key_id", "999999")], "23"),
    ] {
        assert!(
            insert_request(&mut c, &replacements, version).is_err(),
            "{replacements:?}/{version}"
        );
        assert_eq!(
            rows(
                &mut c,
                "SELECT CAST(count(*) AS TEXT) AS value FROM request_record"
            ),
            ["5"]
        );
    }
    insert_request(
        &mut c,
        &[
            ("request_source", "'ADMIN_DIAGNOSTIC'"),
            ("request_transform_status", "'LOSSY'"),
            ("response_transform_status", "'CONVERTED'"),
            (
                "diagnostic_json",
                "'{\"request\":{\"events\":[]},\"response\":{\"events\":[]}}'",
            ),
        ],
        "23",
    )
    .unwrap();
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(record_format_version,request_transform_status,response_transform_status) AS value FROM request_record_data WHERE request_record_id=99001"
        ),
        ["[23,\"LOSSY\",\"CONVERTED\"]"]
    );
    for table in [
        "request_record",
        "request_record_data",
        "request_record_tool",
    ] {
        let key = if table == "request_record" {
            "record_id"
        } else {
            "request_record_id"
        };
        let error = c
            .batch_execute(&format!("UPDATE {table} SET {key}={key}"))
            .unwrap_err();
        assert!(error.to_string().contains("immutable"), "{table}: {error}");
        let error = c
            .batch_execute(&format!("DELETE FROM {table}"))
            .unwrap_err();
        assert!(error.to_string().contains("immutable"), "{table}: {error}");
    }
    let error = c
        .batch_execute("UPDATE request_artifact SET original_size_bytes=original_size_bytes+1")
        .unwrap_err();
    assert!(error.to_string().contains("immutable"));
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_operation_record_closed_codes_and_append_only_constraints_are_enforced() {
    let db = source29::nonempty_sqlite("phase3-audit-constraints.sqlite").await;
    let mut c = connect(&db);
    phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    insert_audit(&mut c);
    for assignment in [
        "id=0",
        "actor_user_id=0",
        "occurred_at=-1",
        "target_id=0",
        "operation_kind='NOTIFICATION_TEST'",
        "target_kind='NOTIFICATION_SETTINGS'",
        "result='COMMITTED'",
        "detail_json='[]'",
        "detail_json='{}'",
    ] {
        let (column, value) = assignment.split_once('=').unwrap();
        let fields = [
            "id",
            "occurred_at",
            "actor_user_id",
            "operation_kind",
            "result",
            "target_kind",
            "target_id",
            "detail_json",
        ];
        let values = fields
            .iter()
            .map(|f| {
                if *f == column {
                    value.into()
                } else if *f == "id" {
                    "99002".into()
                } else {
                    format!("\"{f}\"")
                }
            })
            .collect::<Vec<String>>()
            .join(",");
        assert!(c.batch_execute(&format!("INSERT INTO operation_audit({}) SELECT {values} FROM operation_audit WHERE id=99001",fields.join(","))).is_err(),"{assignment}");
    }
    use cyder_domain::operation_audit::records::OperationKind;
    for (i, kind) in OperationKind::ALL.iter().enumerate() {
        let action = serde_json::to_value(kind).unwrap();
        let target = serde_json::to_value(kind.target_kind()).unwrap();
        c.batch_execute(&format!("INSERT INTO operation_audit(id,occurred_at,actor_user_id,operation_kind,result,target_kind,detail_json) VALUES({},0,999999,'{}','UNKNOWN','{}','{{\"schema_version\":1}}')",100000+i,action.as_str().unwrap(),target.as_str().unwrap())).unwrap();
    }
    assert!(
        c.batch_execute("UPDATE operation_audit SET result='UNKNOWN'")
            .is_err()
    );
    assert!(c.batch_execute("DELETE FROM operation_audit").is_err());
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_two_competing_boundary_owners_apply_once_and_keep_all_facts() {
    let db = source29::nonempty_sqlite("phase3-concurrent.sqlite").await;
    let barrier = Arc::new(Barrier::new(2));
    let workers = (0..2)
        .map(|_| {
            let barrier = Arc::clone(&barrier);
            let url = db.database_url().to_string();
            std::thread::spawn(move || {
                let mut c = SqliteConnection::establish(&url).unwrap();
                c.batch_execute("PRAGMA busy_timeout=10000; PRAGMA foreign_keys=ON")
                    .unwrap();
                barrier.wait();
                phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None)
                    .unwrap()
                    .applied
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(
        workers
            .into_iter()
            .map(|w| w.join().unwrap())
            .filter(|applied| *applied)
            .count(),
        1
    );
    let mut c = connect(&db);
    assert_preserved(&mut c);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_diagnostic_setting_is_closed_positive_or_null_and_keeps_other_settings() {
    let db = source29::nonempty_sqlite("phase3-setting.sqlite").await;
    let mut c = connect(&db);
    phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    let before = rows(
        &mut c,
        "SELECT json_array(setting_key,value_json,schema_version,revision,updated_at) AS value FROM system_setting WHERE setting_key<>'diagnostic.consumer_key_id' ORDER BY setting_key",
    );
    for value in [
        "0",
        "-1",
        "true",
        "1.5",
        "\"8\"",
        "{}",
        "9223372036854775808",
    ] {
        assert!(c.batch_execute(&format!("UPDATE system_setting SET value_json='{value}' WHERE setting_key='diagnostic.consumer_key_id'")).is_err(),"{value}");
    }
    for value in ["1", "9223372036854775807", "null"] {
        c.batch_execute(&format!("UPDATE system_setting SET value_json='{value}' WHERE setting_key='diagnostic.consumer_key_id'")).unwrap();
    }
    assert!(
        c.batch_execute("INSERT INTO system_setting VALUES('diagnostic.arbitrary','null',1,0,0)")
            .is_err()
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(setting_key,value_json,schema_version,revision,updated_at) AS value FROM system_setting WHERE setting_key<>'diagnostic.consumer_key_id' ORDER BY setting_key"
        ),
        before
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_and_native_pg30_catalogs_match_all_columns_nullability_primary_and_foreign_keys() {
    let source_manifest: Value = serde_json::from_str(source29::SCHEMA_MANIFEST).unwrap();
    let db = source29::empty_sqlite("phase3-parity.sqlite").await;
    let mut c = connect(&db);
    phase3::migrate_sqlite(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    let pg: Value = serde_json::from_str(include_str!(
        "../../src/bootstrap/database_refactor_phase3/postgres-target-catalog.json"
    ))
    .unwrap();
    let manifest: BTreeMap<String, Vec<String>> =
        serde_json::from_str(phase3::TARGET_MANIFEST).unwrap();
    let mut sqlite_fks = Vec::new();
    let mut pg_fks = Vec::new();
    for table in manifest.keys() {
        let columns=rows(&mut c,&format!("SELECT json_array(name,type,\"notnull\",pk) AS value FROM pragma_table_info('{table}') ORDER BY cid")).into_iter().map(|s|serde_json::from_str::<Value>(&s).unwrap()).collect::<Vec<_>>();
        let expected = pg["columns"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["table_name"] == table.as_str())
            .collect::<Vec<_>>();
        assert_eq!(columns.len(), expected.len());
        for (column, expected) in columns.iter().zip(expected) {
            assert_eq!(column[0], expected["column_name"], "{table}");
            let nullable = column[2] == 0 && column[3] == 0;
            assert_eq!(
                nullable,
                expected["is_nullable"] == "YES",
                "{table}.{}",
                column[0]
            );
            let pg_type = expected["data_type"].as_str().unwrap();
            if let Some(prior) = source_manifest["tables"][table]["columns"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["name"] == column[0])
            {
                assert_eq!(
                    pg_type,
                    prior["postgres_type"]
                        .as_str()
                        .unwrap()
                        .to_ascii_lowercase(),
                    "{table}.{}",
                    column[0]
                );
            }
            let compatible = match column[1].as_str().unwrap() {
                "INTEGER" | "BIGINT" => {
                    matches!(pg_type, "smallint" | "integer" | "bigint")
                        || pg_type == "boolean"
                            && source_manifest["tables"][table]["columns"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|v| v["name"] == column[0] && v["diesel_type"] == "Bool")
                }
                "BOOLEAN" => pg_type == "boolean",
                "BLOB" => pg_type == "bytea",
                "TEXT" => pg_type == "text",
                other => panic!("unreviewed type {other}"),
            };
            assert!(compatible, "{table}.{}", column[0]);
        }
        let mut primary = columns
            .iter()
            .filter(|v| v[3].as_i64().unwrap() > 0)
            .collect::<Vec<_>>();
        primary.sort_by_key(|v| v[3].as_i64().unwrap());
        let primary = primary
            .into_iter()
            .map(|v| v[0].as_str().unwrap().to_string())
            .collect::<Vec<_>>();
        let pg_primary = pg["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["table_name"] == table.as_str() && v["kind"] == "p")
            .unwrap()["definition"]
            .as_str()
            .unwrap();
        let parse_columns = |s: &str| {
            s.split(',')
                .map(|c| c.trim().trim_matches('"').to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            primary,
            parse_columns(
                pg_primary
                    .strip_prefix("PRIMARY KEY (")
                    .unwrap()
                    .strip_suffix(')')
                    .unwrap()
            ),
            "{table}"
        );
        let values = rows(
            &mut c,
            &format!(
                "SELECT json_array(id,seq,\"table\",\"from\",\"to\",on_delete) AS value FROM pragma_foreign_key_list('{table}') ORDER BY id,seq"
            ),
        );
        let mut groups = BTreeMap::<i64, (String, Vec<String>, Vec<String>, String)>::new();
        for value in values {
            let v: Value = serde_json::from_str(&value).unwrap();
            let entry = groups.entry(v[0].as_i64().unwrap()).or_insert_with(|| {
                (
                    v[2].as_str().unwrap().into(),
                    vec![],
                    vec![],
                    v[5].as_str().unwrap().into(),
                )
            });
            entry.1.push(v[3].as_str().unwrap().into());
            entry.2.push(v[4].as_str().unwrap().into());
        }
        sqlite_fks.extend(
            groups
                .into_values()
                .map(|(parent, child_cols, parent_cols, delete)| {
                    (table.clone(), parent, child_cols, parent_cols, delete)
                }),
        );
        for fk in pg["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["table_name"] == table.as_str() && v["kind"] == "f")
        {
            let definition = fk["definition"].as_str().unwrap();
            let (child, tail) = definition
                .strip_prefix("FOREIGN KEY (")
                .unwrap()
                .split_once(") REFERENCES ")
                .unwrap();
            let (parent, tail) = tail.split_once('(').unwrap();
            let (parent_cols, tail) = tail.split_once(')').unwrap();
            let delete = if tail.contains("ON DELETE CASCADE") {
                "CASCADE"
            } else if tail.contains("ON DELETE RESTRICT") {
                "RESTRICT"
            } else {
                "NO ACTION"
            };
            pg_fks.push((
                table.clone(),
                parent.to_string(),
                parse_columns(child),
                parse_columns(parent_cols),
                delete.to_string(),
            ));
        }
    }
    sqlite_fks.sort();
    pg_fks.sort();
    assert_eq!(sqlite_fks, pg_fks);
    db.runtime().close_and_drain().await;
}
