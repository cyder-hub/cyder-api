use super::*;
use cyder_database::test_support::{phase3_preparation as phase3, source29::postgres as pg};
use std::collections::BTreeMap;
use std::sync::{Arc, Barrier};

const NOW: i64 = 1_800_000_000_100;
fn url() -> String {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated phase3 PostgreSQL17 URL");
    pg::validate_url(&url).unwrap();
    url
}
pub(super) fn assert_preserved(c: &mut PgConnection) {
    let frozen: Value = serde_json::from_str(source29::SCHEMA_MANIFEST).unwrap();
    let plan: Value = serde_json::from_str(PLAN).unwrap();
    let oracle: Value = serde_json::from_str(include_str!(
        "../fixtures/database_refactor_phase3/postgres-source-oracle.json"
    ))
    .unwrap();
    for (table, schema) in frozen["tables"].as_object().unwrap() {
        let action = plan["tables"][table].as_str().unwrap();
        if action == "remove" || action == "clear_rebuild" {
            continue;
        }
        let fields=schema["columns"].as_array().unwrap().iter().map(|col| {
            let name=col["name"].as_str().unwrap();
            if table=="request_record_data" && name=="upstream_request_sent_after_ms" {
                "quote_nullable((SELECT r.upstream_request_sent_after_ms FROM request_record r WHERE r.record_id=request_record_data.request_record_id)::text)".into()
            } else {format!("quote_nullable(\"{name}\"::text)")}
        }).collect::<Vec<_>>().join(",");
        let filter = if table == "system_setting" {
            " WHERE setting_key<>'diagnostic.consumer_key_id'"
        } else {
            ""
        };
        let values = pg::rows(
            c,
            &format!(
                "SELECT json_build_array({fields})::text AS value FROM \"{table}\"{filter} ORDER BY value"
            ),
        );
        assert_eq!(
            values.len(),
            oracle[table]["rows"].as_u64().unwrap() as usize,
            "{table}"
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(serde_json::to_vec(&values).unwrap())),
            oracle[table]["sha256"].as_str().unwrap(),
            "{table}"
        );
    }
    assert_eq!(
        pg::rows(
            c,
            "SELECT json_build_array(value_json,schema_version,revision,updated_at)::text AS value FROM system_setting WHERE setting_key='diagnostic.consumer_key_id'"
        ),
        [json!(["null", 1, 0, NOW])]
    );
    assert_eq!(
        pg::rows(
            c,
            "SELECT json_build_array(request_source,request_transform_status,response_transform_status,diagnostic_json)::text AS value FROM request_record JOIN request_record_data ON record_id=request_record_id ORDER BY record_id"
        ),
        vec![json!(["STANDARD", "UNKNOWN", "UNKNOWN", null]); 5]
    );
    assert_eq!(
        pg::rows(
            c,
            "SELECT json_build_array(count(*),max(n))::text AS value FROM (SELECT count(*) AS n FROM information_schema.columns WHERE table_schema=current_schema() AND table_name<>'__diesel_schema_migrations' GROUP BY table_name) x"
        ),
        [json!([43, 30])]
    );
    assert_eq!(
        pg::rows(
            c,
            "SELECT json_build_array(count(*),max(version))::text AS value FROM __diesel_schema_migrations"
        ),
        [json!([30, phase3::VERSION])]
    );
    assert_eq!(
        pg::rows(
            c,
            "SELECT json_build_array(count(*))::text AS value FROM operation_audit"
        ),
        [json!([0])]
    );
    let catalog = phase3::target_postgres_catalog(c).unwrap();
    let columns = catalog["columns"].as_array().unwrap();
    assert_eq!(columns.len(), 389);
    let mut actual = BTreeMap::<String, Vec<String>>::new();
    for col in columns {
        actual
            .entry(col["table_name"].as_str().unwrap().into())
            .or_default()
            .push(col["column_name"].as_str().unwrap().into());
    }
    assert_eq!(
        actual,
        serde_json::from_str::<BTreeMap<String, Vec<String>>>(phase3::TARGET_MANIFEST).unwrap()
    );
    assert!(!catalog["functions"].as_array().unwrap().iter().any(|f| {
        f["name"]
            .as_str()
            .unwrap()
            .starts_with("r109_diagnostic_context")
            || f["name"] == "r109_reject_diagnostic_context_mutation"
    }));
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_nonempty29_to30_keeps_exact_values_json_and_financial_facts() {
    let url = url();
    let db = pg::nonempty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    c.batch_execute("SET lock_timeout='3s'").unwrap();
    assert!(
        phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None)
            .unwrap()
            .applied
    );
    assert_preserved(&mut c);
    phase3::validate_target_postgres(&mut c).unwrap();
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT json_build_array(current_setting('lock_timeout'),current_setting('session_replication_role'))::text AS value"
        ),
        [json!(["3s", "origin"])]
    );
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT json_build_array(count(*))::text AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema()"
        ),
        [json!([0])]
    );
    db.runtime().close_and_drain().await;
}

fn native_identity(c: &mut PgConnection) -> Vec<Value> {
    pg::rows(
        c,
        "SELECT json_build_object('classes',(SELECT json_agg(json_build_array(c.oid,c.relname,c.relkind,c.relrowsecurity,c.relforcerowsecurity) ORDER BY c.relname) FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema()),'constraints',(SELECT json_agg(json_build_array(f.oid,c.relname,f.conname,f.convalidated) ORDER BY c.relname,f.conname) FROM pg_constraint f JOIN pg_class c ON c.oid=f.conrelid JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname=current_schema()))::text AS value",
    )
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_every_failure_and_preservation_mismatch_restore_original_physical_identity() {
    use phase3::FailurePoint as F;
    let url = url();
    for fault in [
        F::AfterSnapshot,
        F::AfterCopy,
        F::AfterRetirement,
        F::BeforeConstraintsRestore,
        F::BeforeRegistration,
        F::CorruptRetainedJson,
    ] {
        let db = pg::nonempty(&url).await;
        let mut c = PgConnection::establish(&url).unwrap();
        c.batch_execute("SET lock_timeout='3s'").unwrap();
        let before = pg::fingerprints(&mut c);
        let catalog = pg::catalog(&mut c);
        let identities = native_identity(&mut c);
        let error = phase3::migrate_postgres(&mut c, NOW, fault).unwrap_err();
        assert_eq!(
            error.code,
            if fault == F::CorruptRetainedJson {
                phase3::MigrationCode::Preservation
            } else {
                phase3::MigrationCode::InjectedFailure
            },
            "{fault:?}"
        );
        assert_eq!(pg::fingerprints(&mut c), before);
        assert_eq!(pg::catalog(&mut c), catalog);
        assert_eq!(native_identity(&mut c), identities);
        assert_eq!(
            pg::rows(
                &mut c,
                "SELECT json_build_array(count(*),max(version))::text AS value FROM __diesel_schema_migrations"
            ),
            [json!([29, source29::VERSION])]
        );
        assert_eq!(
            pg::rows(
                &mut c,
                "SELECT json_build_array(current_setting('lock_timeout'),(SELECT count(*) FROM pg_class WHERE relnamespace=pg_my_temp_schema()))::text AS value"
            ),
            [json!(["3s", 0])]
        );
        phase3::migrate_postgres(&mut c, NOW, F::None).unwrap();
        assert_preserved(&mut c);
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_empty_source_and_restart_preserve_new_records_and_selected_key() {
    let url = url();
    let db = pg::empty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT json_build_array(count(*))::text AS value FROM request_record"
        ),
        [json!([0])]
    );
    insert_audit(&mut c);
    c.batch_execute("UPDATE system_setting SET value_json='8',revision=1,updated_at=1800000000200 WHERE setting_key='diagnostic.consumer_key_id'").unwrap();
    let before = phase3::target_postgres_catalog(&mut c).unwrap();
    let identities = native_identity(&mut c);
    assert!(
        !phase3::migrate_postgres(&mut c, NOW + 1, phase3::FailurePoint::BeforeRegistration)
            .unwrap()
            .applied
    );
    assert_eq!(phase3::target_postgres_catalog(&mut c).unwrap(), before);
    assert_eq!(native_identity(&mut c), identities);
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT json_build_array(value_json,revision,updated_at)::text AS value FROM system_setting WHERE setting_key='diagnostic.consumer_key_id'"
        ),
        [json!(["8", 1, 1800000000200_i64])]
    );
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT json_build_array(count(*))::text AS value FROM operation_audit"
        ),
        [json!([1])]
    );
    c.batch_execute("DROP INDEX request_record_data_response_transform")
        .unwrap();
    assert_eq!(
        phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None)
            .unwrap_err()
            .code,
        phase3::MigrationCode::Catalog
    );
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT json_build_array(count(*))::text AS value FROM operation_audit"
        ),
        [json!([1])]
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_unapproved_catalog_registration_and_disabled_protection_are_not_repaired() {
    let url = url();
    for mutation in [
        "CREATE TABLE unapproved_reference(id BIGINT REFERENCES operations_event(id))",
        "CREATE VIEW unapproved_view AS SELECT * FROM operations_notification_outbox",
        "ALTER TABLE users ENABLE ROW LEVEL SECURITY",
        "ALTER TABLE request_record_data DISABLE TRIGGER trg_phase2_request_record_data_immutable",
        "ALTER TABLE request_record_data ADD CONSTRAINT unvalidated_check CHECK (request_record_id>0) NOT VALID",
        "DELETE FROM __diesel_schema_migrations WHERE version='20261014120000'",
    ] {
        let db = pg::nonempty(&url).await;
        let mut c = PgConnection::establish(&url).unwrap();
        c.batch_execute(mutation).unwrap();
        let before = pg::fingerprints(&mut c);
        let catalog = pg::catalog(&mut c);
        let identities = native_identity(&mut c);
        let error = phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None).unwrap_err();
        assert!(matches!(
            error.code,
            phase3::MigrationCode::Catalog | phase3::MigrationCode::SourceBoundary
        ));
        assert_eq!(pg::fingerprints(&mut c), before);
        assert_eq!(pg::catalog(&mut c), catalog);
        assert_eq!(native_identity(&mut c), identities);
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_validated_metadata_does_not_hide_bad_foreign_key_values() {
    let url = url();
    let db = pg::nonempty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    c.batch_execute("SET session_replication_role=replica; UPDATE request_record_data SET request_record_id=999999 WHERE request_record_id=29001; SET session_replication_role=origin").unwrap();
    // Catalog is byte-identical and still VALIDATED; this is an intentional test-only corruption.
    assert_eq!(
        pg::catalog(&mut c),
        serde_json::from_str::<Value>(source29::POSTGRES_CATALOG).unwrap()
    );
    let before = pg::fingerprints(&mut c);
    let identities = native_identity(&mut c);
    let error = phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None).unwrap_err();
    assert_eq!(error.code, phase3::MigrationCode::InvalidSource);
    assert_eq!(error.field, "foreign key values");
    assert_eq!(pg::fingerprints(&mut c), before);
    assert_eq!(native_identity(&mut c), identities);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_caller_transaction_temp_schema_clock_and_replication_mode_are_preserved() {
    let url = url();
    let db = pg::nonempty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    let before = pg::fingerprints(&mut c);
    let catalog = pg::catalog(&mut c);
    c.transaction::<_, diesel::result::Error, _>(|c| {
        assert_eq!(
            phase3::migrate_postgres(c, NOW, phase3::FailurePoint::None)
                .unwrap_err()
                .code,
            phase3::MigrationCode::SourceBoundary
        );
        Ok(())
    })
    .unwrap();
    c.batch_execute(
        "CREATE TEMP TABLE caller_owned(v TEXT); INSERT INTO caller_owned VALUES('keep')",
    )
    .unwrap();
    assert!(phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None).is_err());
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT json_build_array(v)::text AS value FROM caller_owned"
        ),
        [json!(["keep"])]
    );
    c.batch_execute("DROP TABLE caller_owned").unwrap();
    for now in [-1, 9_007_199_254_740_992] {
        assert!(phase3::migrate_postgres(&mut c, now, phase3::FailurePoint::None).is_err());
    }
    c.batch_execute("SET session_replication_role=replica")
        .unwrap();
    assert!(phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None).is_err());
    c.batch_execute("SET session_replication_role=origin")
        .unwrap();
    assert_eq!(pg::fingerprints(&mut c), before);
    assert_eq!(pg::catalog(&mut c), catalog);
    db.runtime().close_and_drain().await;
}

fn insert_request(
    c: &mut PgConnection,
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
                    } else if let Some((_, v)) = replacements.iter().find(|(name, _)| name == col) {
                        (*v).into()
                    } else {
                        format!("\"{col}\"")
                    }
                })
                .collect::<Vec<String>>()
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
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_new_request_constraints_and_original_fact_protections_match_sqlite() {
    let url = url();
    let db = pg::nonempty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None).unwrap();
    for (fields, version) in [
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
            insert_request(&mut c, &fields, version).is_err(),
            "{fields:?}/{version}"
        );
        assert_eq!(
            pg::rows(
                &mut c,
                "SELECT json_build_array(count(*))::text AS value FROM request_record"
            ),
            [json!([5])]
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
        pg::rows(
            &mut c,
            "SELECT json_build_array(record_format_version,request_transform_status,response_transform_status)::text AS value FROM request_record_data WHERE request_record_id=99001"
        ),
        [json!([23, "LOSSY", "CONVERTED"])]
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
        assert!(error.to_string().contains("immutable"));
        let error = c
            .batch_execute(&format!("DELETE FROM {table}"))
            .unwrap_err();
        assert!(error.to_string().contains("immutable"));
    }
    let error = c
        .batch_execute("UPDATE request_artifact SET original_size_bytes=original_size_bytes+1")
        .unwrap_err();
    assert!(error.to_string().contains("immutable"));
    db.runtime().close_and_drain().await;
}

fn insert_audit(c: &mut PgConnection) {
    c.batch_execute("INSERT INTO operation_audit(id,occurred_at,actor_user_id,operation_kind,result,target_kind,target_id,detail_json) VALUES(99001,1800000000200,7,'PROVIDER_CREATE','FAILED','PROVIDER',1,'{\"schema_version\":1,\"content\":{\"kind\":\"FAILED\",\"reason\":\"BUSINESS_REJECTED\"}}')").unwrap();
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_new_record_and_setting_closed_values_match_sqlite() {
    let url = url();
    let db = pg::nonempty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None).unwrap();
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
    let old_settings = pg::rows(
        &mut c,
        "SELECT row_to_json(x)::text AS value FROM (SELECT * FROM system_setting WHERE setting_key<>'diagnostic.consumer_key_id' ORDER BY setting_key) x",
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
        pg::rows(
            &mut c,
            "SELECT row_to_json(x)::text AS value FROM (SELECT * FROM system_setting WHERE setting_key<>'diagnostic.consumer_key_id' ORDER BY setting_key) x"
        ),
        old_settings
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_two_competing_owners_apply_once_under_native_locks() {
    let url = url();
    let db = pg::nonempty(&url).await;
    let barrier = Arc::new(Barrier::new(2));
    let workers = (0..2)
        .map(|_| {
            let url = url.clone();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let mut c = PgConnection::establish(&url).unwrap();
                barrier.wait();
                phase3::migrate_postgres(&mut c, NOW, phase3::FailurePoint::None)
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
    let mut c = PgConnection::establish(&url).unwrap();
    assert_preserved(&mut c);
    db.runtime().close_and_drain().await;
}
