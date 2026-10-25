//! Frozen Source29 and independent phase-three preservation acceptance.
use cyder_database::test_support::{phase2_preparation as phase2, source29};
use diesel::{Connection, PgConnection, SqliteConnection, connection::SimpleConnection};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path};

const PLAN: &str = include_str!("fixtures/database_refactor_phase3/preservation-plan.json");
const ORACLE: &str = include_str!("fixtures/database_refactor_phase3/sqlite-source-oracle.json");

#[path = "database_refactor_phase3_migration/sqlite.rs"]
mod sqlite;

#[path = "database_refactor_phase3_migration/postgres.rs"]
mod postgres;

#[path = "database_refactor_phase3_migration/current.rs"]
mod current;

#[test]
fn frozen_source29_assets_and_first29_migration_pairs_do_not_drift() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let pairs: Vec<Value> = serde_json::from_str(include_str!(
        "fixtures/database_refactor_phase3/source-migrations.json"
    ))
    .unwrap();
    assert_eq!(pairs.len(), 29);
    for pair in pairs {
        for backend in ["sqlite", "postgres"] {
            for entry in [&pair[backend], &pair[backend]["down"]] {
                let path = root.join(entry["path"].as_str().unwrap());
                if entry["sha256"].is_null() {
                    assert!(!path.exists());
                } else {
                    assert_eq!(
                        format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap())),
                        entry["sha256"].as_str().unwrap(),
                        "{}",
                        path.display()
                    );
                }
            }
        }
    }
    let hashes: Value =
        serde_json::from_str(include_str!("../src/test_support/source29/sha256.json")).unwrap();
    for (file, expected) in hashes.as_object().unwrap() {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(std::fs::read(root.join(file)).unwrap())
            ),
            expected.as_str().unwrap(),
            "{file}"
        );
    }
    for (source, forbidden) in [
        (
            include_str!("../src/test_support/source29/mod.rs"),
            "new_sqlite_default(",
        ),
        (
            include_str!("../src/test_support/source29/postgres.rs"),
            "new_postgres(",
        ),
    ] {
        assert!(!source.contains(forbidden));
        assert!(!source.contains("bootstrap::current"));
    }
}

#[test]
fn preservation_plan_covers_every_source_table_without_overlapping_cleanup() {
    let manifest: Value = serde_json::from_str(source29::SCHEMA_MANIFEST).unwrap();
    let plan: Value = serde_json::from_str(PLAN).unwrap();
    let tables = manifest["tables"].as_object().unwrap();
    assert_eq!(tables.len(), 55);
    let counts: Vec<usize> = tables
        .values()
        .map(|t| t["columns"].as_array().unwrap().len())
        .collect();
    assert_eq!(counts.iter().sum::<usize>(), 489);
    assert_eq!(counts.iter().max(), Some(&28));
    assert_eq!(
        tables.keys().collect::<BTreeSet<_>>(),
        plan["tables"].as_object().unwrap().keys().collect()
    );
    let actions = plan["tables"].as_object().unwrap();
    for action in actions.values() {
        assert!(
            ["preserve", "extend_preserve", "clear_rebuild", "remove"]
                .contains(&action.as_str().unwrap())
        );
    }
    assert_eq!(actions.values().filter(|v| *v == "remove").count(), 12);
    assert_eq!(
        actions.values().filter(|v| *v == "clear_rebuild").count(),
        1
    );
    assert_eq!(actions["operation_audit"], "clear_rebuild");
    assert_eq!(actions["request_record"], "extend_preserve");
    assert_eq!(actions["request_record_data"], "extend_preserve");
    for table in [
        "credit_account",
        "credit_transaction",
        "credit_adjustment_receipt",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "users",
        "user_auth_session",
        "user_totp",
        "api_key",
        "api_key_credential",
        "request_artifact",
        "request_record_tool",
        "system_setting",
    ] {
        assert_eq!(actions[table], "preserve", "{table}");
    }
    assert_eq!(plan["preserved_format_version"], 22);
    assert_eq!(plan["root_initialization"]["request_source"], "STANDARD");
    assert_eq!(
        plan["data_initialization"]["request_transform_status"],
        "UNKNOWN"
    );
    assert_eq!(
        plan["data_initialization"]["response_transform_status"],
        "UNKNOWN"
    );
    assert!(plan["data_initialization"]["diagnostic_json"].is_null());
}

fn scalar(db: &cyder_database::TestDatabase, query: &str) -> i64 {
    source29::rows(db, query)[0].parse().unwrap()
}
#[tokio::test]
async fn sqlite_source29_complete_nonempty_graph_matches_frozen_value_and_byte_oracle() {
    let db = source29::nonempty_sqlite("source29-frozen.sqlite").await;
    let oracle: Value = serde_json::from_str(ORACLE).unwrap();
    assert_eq!(
        serde_json::to_value(source29::fingerprints(&db)).unwrap(),
        oracle
    );
    assert_eq!(
        source29::rows(
            &db,
            "SELECT setting_key AS value FROM system_setting ORDER BY setting_key"
        ),
        [
            "fx.automatic_enabled",
            "user.default_group_id",
            "user.max_keys_per_user"
        ]
    );
    assert_eq!(
        source29::rows(
            &db,
            "SELECT value_json AS value FROM system_setting WHERE setting_key='fx.automatic_enabled'"
        ),
        ["false"]
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(revision AS TEXT) AS value FROM system_setting WHERE setting_key='fx.automatic_enabled'"
        ),
        1
    );
    for (table, count) in [
        ("request_record", 5),
        ("request_record_data", 5),
        ("request_record_tool", 1),
        ("request_artifact", 4),
        ("request_diagnostic_context", 1),
        ("request_transform_segment_projection", 1),
        ("request_transform_issue_projection", 1),
        ("operation_audit", 1),
        ("operation_audit_stage", 1),
        ("operations_notification_outbox", 8),
    ] {
        assert_eq!(
            scalar(
                &db,
                &format!("SELECT CAST(count(*) AS TEXT) AS value FROM {table}")
            ),
            count,
            "{table}"
        );
    }
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(count(DISTINCT state) AS TEXT) AS value FROM operations_notification_outbox"
        ),
        8
    );
    assert!(
        scalar(
            &db,
            "SELECT CAST(available_amount_picos AS TEXT) AS value FROM credit_account WHERE user_id=7"
        ) > 0
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(count(*) AS TEXT) AS value FROM credit_replenishment_plan WHERE enabled=1"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(count(*) AS TEXT) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        4
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(count(*) AS TEXT) AS value FROM user_auth_session WHERE revoked_at IS NULL"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(count(*) AS TEXT) AS value FROM request_record_data WHERE upstream_request_sent_after_ms IS NULL"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(count(*) AS TEXT) AS value FROM request_record WHERE actual_response_mode='STREAMING' AND status='CANCELLED'"
        ),
        1
    );
    let details = source29::rows(
        &db,
        "SELECT detail_json AS value FROM request_record_data WHERE request_record_id=29002",
    );
    assert_eq!(
        serde_json::from_str::<Value>(&details[0]).unwrap()["selection_reason"],
        "ADMIN_DIAGNOSTIC"
    );
    assert!(details[0].ends_with('\n'));
    let body = include_bytes!("fixtures/database_refactor_phase3/artifact-object.json");
    let digest = format!("{:x}", Sha256::digest(body));
    assert_eq!(
        source29::rows(
            &db,
            "SELECT DISTINCT object_sha256 AS value FROM request_artifact"
        ),
        vec![digest.clone()]
    );
    assert_eq!(
        source29::rows(
            &db,
            "SELECT DISTINCT content_sha256 AS value FROM request_artifact"
        ),
        vec![digest]
    );
    let objects: Vec<Value> = serde_json::from_str(include_str!(
        "fixtures/database_refactor_phase3/artifact-oracle.json"
    ))
    .unwrap();
    assert_eq!(objects.len(), 4);
    for object in objects {
        use cyder_domain::request_evidence::{
            ArtifactKindV4, ArtifactObjectKeyV1, RequestRecordId,
        };
        let request = RequestRecordId::parse(object["request_id"].as_str().unwrap()).unwrap();
        assert_eq!(
            ArtifactObjectKeyV1::for_request(&request, ArtifactKindV4::DownstreamResponse).as_str(),
            object["object_key"].as_str().unwrap()
        );
        assert_eq!(object["stored_size_bytes"], body.len());
        assert_eq!(
            object["object_sha256"],
            format!("{:x}", Sha256::digest(body))
        );
    }
    // Reopening the frozen boundary validates constraints without resetting data.
    source29::assert_boundary(&db);
    assert_eq!(
        serde_json::to_value(source29::fingerprints(&db)).unwrap(),
        oracle
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_source29_empty_boundary_and_catalog_drift_are_independent_of_current() {
    let db = source29::empty_sqlite("source29-empty.sqlite").await;
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(count(*) AS TEXT) AS value FROM request_record"
        ),
        0
    );
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    c.batch_execute("CREATE TABLE unexpected_source_table(id INTEGER)")
        .unwrap();
    assert!(phase2::validate_target_sqlite(&mut c).is_err());
    db.runtime().close_and_drain().await;
}
#[test]
fn postgres_source29_url_guard_rejects_other_databases_hosts_users_and_options() {
    use source29::postgres::validate_url;
    assert!(
        validate_url("postgresql://postgres@127.0.0.1:55443/cyder_database_refactor_phase3_test")
            .is_ok()
    );
    for url in [
        "postgresql://postgres@127.0.0.1/cyder_database_refactor_phase2_test",
        "postgresql://postgres@db.example/cyder_database_refactor_phase3_test",
        "postgresql://cyder@localhost/cyder_database_refactor_phase3_test",
        "postgresql://postgres@localhost/cyder_database_refactor_phase3_test?options=-csearch_path=public",
        "postgresql://postgres@127.0.0.1:0/cyder_database_refactor_phase3_test",
    ] {
        assert!(validate_url(url).is_err(), "{url}");
    }
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
async fn postgres_source29_empty_nonempty_catalog_values_and_restart_are_frozen() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated phase3 PostgreSQL17 URL");
    use source29::postgres as pg;
    pg::validate_url(&url).unwrap();
    let empty = pg::empty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT json_build_array(count(*),max(version))::text AS value FROM __diesel_schema_migrations"
        ),
        vec![json!([29, source29::VERSION])]
    );
    assert_eq!(
        pg::catalog(&mut c),
        serde_json::from_str::<Value>(source29::POSTGRES_CATALOG).unwrap()
    );
    empty.runtime().close_and_drain().await;
    drop(c);
    drop(empty);
    let db = pg::nonempty(&url).await;
    let mut c = PgConnection::establish(&url).unwrap();
    let before = pg::fingerprints(&mut c);
    assert_eq!(before.len(), 55);
    assert_eq!(
        pg::rows(
            &mut c,
            "SELECT json_build_array(value_json,revision)::text AS value FROM system_setting WHERE setting_key='fx.automatic_enabled'"
        ),
        vec![json!(["false", 1])]
    );
    assert_eq!(
        serde_json::to_value(&before).unwrap(),
        serde_json::from_str::<Value>(include_str!(
            "fixtures/database_refactor_phase3/postgres-source-oracle.json"
        ))
        .unwrap()
    );
    assert!(
        !phase2::migrate_postgres(&mut c, 1_800_000_000_100, phase2::FailurePoint::None)
            .unwrap()
            .applied
    );
    assert_eq!(before, pg::fingerprints(&mut c));
    assert_eq!(
        pg::catalog(&mut c),
        serde_json::from_str::<Value>(source29::POSTGRES_CATALOG).unwrap()
    );
    db.runtime().close_and_drain().await;
}
