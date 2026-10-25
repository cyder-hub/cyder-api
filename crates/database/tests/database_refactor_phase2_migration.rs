//! Source28 and target29 acceptance oracles; never opens an operator database.
#[path = "database_refactor_phase2_migration/current.rs"]
mod current;
#[path = "database_refactor_phase2_migration/postgres.rs"]
mod postgres;
#[path = "database_refactor_phase2_migration/preparation.rs"]
mod preparation;
#[path = "database_refactor_phase2_migration/sqlite.rs"]
mod sqlite;
#[path = "database_refactor_phase2_migration/sqlite_contract.rs"]
mod sqlite_contract;
use cyder_database::test_support::source28;
use diesel::{Connection, QueryableByName, RunQueryDsl, SqliteConnection, sql_types::*};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, path::Path};

fn target() -> Value {
    serde_json::from_str(include_str!(
        "fixtures/database_refactor_phase2/target-manifest.json"
    ))
    .unwrap()
}
fn names(value: &Value) -> BTreeSet<&str> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}

#[test]
fn phase2_manifest_covers_all_columns_and_independent_data_actions() {
    let manifest = target();
    let source: Value = serde_json::from_str(source28::SCHEMA_MANIFEST).unwrap();
    let tables = manifest["tables"].as_object().unwrap();
    let source = source["tables"].as_object().unwrap();
    assert_eq!(tables.len(), 55);
    assert_eq!(
        tables
            .values()
            .map(|t| t["columns"].as_array().unwrap().len())
            .sum::<usize>(),
        489
    );
    assert_eq!(
        tables
            .values()
            .map(|t| t["columns"].as_array().unwrap().len())
            .max(),
        Some(28)
    );
    let cleared = names(&manifest["cleared_tables"]);
    let removed = names(&manifest["removed_tables"]);
    let added = names(&manifest["added_tables"]);
    assert_eq!(cleared.len(), 26);
    assert_eq!(removed.len(), 20);
    assert_eq!(
        added,
        BTreeSet::from(["request_record_data", "request_record_tool"])
    );
    let expected = source
        .keys()
        .map(String::as_str)
        .filter(|n| !removed.contains(n))
        .chain(added.iter().copied())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        tables.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        expected
    );
    assert!(cleared.iter().all(|n| source.contains_key(*n)));
    for table in [
        "pricing_adjustment",
        "credit_account",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "fx_rate_fact",
        "rate_card",
        "rate_card_version",
        "operation_audit",
        "operations_notification_outbox",
        "users",
        "api_key",
    ] {
        assert!(
            !cleared.contains(table),
            "must preserve/transform {table}, not clear"
        );
    }
    let actions = manifest["source_actions"].as_object().unwrap();
    assert_eq!(
        actions.keys().collect::<BTreeSet<_>>(),
        source.keys().collect()
    );
    assert!(cleared.iter().all(|n| actions[*n] == "CLEAR"));
    assert_eq!(actions["user_auth_session"], "REVOKE_ACTIVE_KEEP_HISTORY");
    for (name, table) in tables {
        let columns = table["columns"].as_array().unwrap();
        let column_names = columns
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(column_names.len(), columns.len(), "duplicate {name} column");
        assert!(!table["data_action"].as_str().unwrap().is_empty());
        for column in columns {
            assert!(column["nullable"].is_boolean());
            assert!(column["pk_position"].is_u64());
            for key in ["sqlite_type", "postgres_type", "diesel_type", "source"] {
                assert!(!column[key].as_str().unwrap().is_empty(), "{name}.{key}");
            }
        }
        for fk in table["fks"].as_array().into_iter().flatten() {
            let target = fk["target"].as_str().unwrap();
            assert!(
                tables[target]["columns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|c| c["name"] == fk["to"]),
                "{name} stale FK"
            );
        }
        for fk in table["foreign_keys"].as_array().into_iter().flatten() {
            let referenced = fk["target"].as_str().unwrap();
            assert!(
                tables.contains_key(referenced),
                "{name} references retired table {referenced}"
            );
            assert_eq!(
                fk["columns"].as_array().unwrap().len(),
                fk["target_columns"].as_array().unwrap().len()
            );
            for c in fk["columns"].as_array().unwrap() {
                assert!(column_names.contains(c.as_str().unwrap()));
            }
            for c in fk["target_columns"].as_array().unwrap() {
                assert!(
                    tables[referenced]["columns"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|col| col["name"] == *c)
                );
            }
        }
        // Unchanged objects carry executable source DDL; replacements carry
        // explicit backend-independent keys, indexes, triggers and checks.
        assert!(
            !table["objects"].as_array().unwrap().is_empty()
                || ["primary_key", "indexes", "triggers", "checks"]
                    .iter()
                    .all(|k| table[k].is_array())
        );
        for object in table["objects"].as_array().unwrap() {
            let sql = object["sql"].as_str().unwrap();
            for retired in &removed {
                assert!(
                    !sql.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .any(|token| token == *retired),
                    "{name} stale {retired} DDL"
                );
            }
        }
    }
    for (name, count) in [
        ("request_record", 28),
        ("request_record_data", 28),
        ("request_record_tool", 12),
        ("request_artifact", 14),
        ("fx_rate_fact", 9),
        ("credit_account", 7),
        ("credit_transaction", 8),
        ("credit_adjustment_receipt", 8),
        ("credit_replenishment_plan", 8),
        ("credit_replenishment_plan_version", 8),
        ("credit_replenishment_cycle", 7),
    ] {
        assert_eq!(
            tables[name]["columns"].as_array().unwrap().len(),
            count,
            "{name}"
        );
    }
}

#[test]
fn phase2_first_28_sql_pairs_and_frozen_source_assets_do_not_drift() {
    let assets: Vec<Value> = serde_json::from_str(include_str!(
        "fixtures/database_refactor_phase2/source-migrations.json"
    ))
    .unwrap();
    assert_eq!(assets.len(), 28);
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for pair in assets {
        for backend in ["sqlite", "postgres"] {
            for asset in [&pair[backend], &pair[backend]["down"]] {
                let path = root.join(asset["path"].as_str().unwrap());
                if asset["sha256"].is_null() {
                    assert!(
                        !path.exists(),
                        "historically absent SQL added: {}",
                        path.display()
                    );
                } else {
                    assert_eq!(
                        format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap())),
                        asset["sha256"].as_str().unwrap(),
                        "{}",
                        path.display()
                    );
                }
            }
        }
    }
    let files: std::collections::BTreeMap<String, String> =
        serde_json::from_str(include_str!("../src/test_support/source28/sha256.json")).unwrap();
    assert_eq!(files.len(), 4);
    for (file, digest) in files {
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(
                    std::fs::read(root.join("src/test_support/source28").join(file)).unwrap()
                )
            ),
            digest
        );
    }
}

#[derive(QueryableByName)]
struct Card {
    #[diesel(sql_type = Text)]
    scene: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    schedule_id: Option<i64>,
    #[diesel(sql_type = Text)]
    pricing_payload: String,
    #[diesel(sql_type = Binary)]
    canonical_sha256: Vec<u8>,
}

#[tokio::test]
async fn sqlite_source28_nonempty_graph_is_valid_complete_and_restart_preserved() {
    let db = source28::nonempty_sqlite("phase2-source28.sqlite").await;
    let before = source28::fingerprints(&db);
    assert_eq!(before.len(), 73);
    assert_eq!(
        before
            .values()
            .map(|t| t["columns"].as_array().unwrap().len())
            .sum::<usize>(),
        667
    );
    assert_eq!(
        before
            .values()
            .map(|t| t["rows"].as_u64().unwrap())
            .sum::<u64>(),
        135
    );
    let scalar = |sql: &str| source28::rows(&db, sql)[0].parse::<i64>().unwrap();
    for table in [
        "request_record",
        "request_execution_component",
        "request_usage_fact",
        "request_usage_quantity",
        "cost_fact",
        "cost_component",
        "cost_usd_fact",
        "credit_settlement",
        "credit_transaction",
        "credit_replenishment_cycle",
        "operation_audit",
        "operation_audit_stage",
        "operations_event",
        "operations_notification_attempt",
        "pricing_adjustment",
        "pricing_schedule_version",
        "fx_rate_fact",
        "user_auth_session",
    ] {
        assert!(
            before[table]["rows"].as_u64().unwrap() > 0,
            "missing {table}"
        );
    }
    for (description, query) in [
        (
            "priced primary and unpriced tool",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM cost_fact WHERE status='PARTIALLY_RATED'",
        ),
        (
            "actual hosted tool",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_execution_component WHERE component_role='HOSTED_IMAGE_TOOL'",
        ),
        (
            "positive wallet",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_balance_projection WHERE available_amount_picos>0",
        ),
        (
            "negative wallet",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_balance_projection WHERE available_amount_picos<0",
        ),
        (
            "zero wallet",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_balance_projection WHERE available_amount_picos=0",
        ),
        (
            "CLOSED wallet",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_account WHERE status='CLOSED'",
        ),
        (
            "enabled plan",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_plan WHERE enabled",
        ),
        (
            "disabled plan",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_plan WHERE NOT enabled",
        ),
        (
            "future last saved rule",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_plan_version v WHERE v.effective_from>1900000000000 AND v.version_no=(SELECT MAX(last.version_no) FROM credit_replenishment_plan_version last WHERE last.plan_id=v.plan_id)",
        ),
        (
            "active session",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session WHERE revoked_at IS NULL",
        ),
        (
            "revoked session",
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session WHERE revoked_at IS NOT NULL",
        ),
    ] {
        assert!(scalar(query) > 0, "{description}");
    }
    assert_eq!(
        source28::rows(
            &db,
            "SELECT state AS value FROM operations_notification_outbox ORDER BY state"
        ),
        [
            "ACCEPTED",
            "CANCELLED",
            "DISPATCHING",
            "EXPIRED",
            "FAILED",
            "PENDING",
            "RETRY_PENDING",
            "SUPERSEDED"
        ]
    );
    // SQL state constraints alone do not prove a queue payload is readable.
    // Exercise the real closed domain decoder (sequence, attempts and state).
    let payloads = source28::rows(
        &db,
        "SELECT job_payload AS value FROM operations_notification_outbox ORDER BY id",
    );
    let admissions = source28::rows(
        &db,
        "SELECT CAST(a.id AS TEXT)||':'||a.phase||':'||CAST(a.notice_sequence AS TEXT) AS value FROM operations_notification_admission a JOIN operations_notification_outbox n ON n.id=a.id ORDER BY a.id",
    );
    assert_eq!(payloads.len(), 8);
    for (payload, admission) in payloads.iter().zip(admissions) {
        let job: cyder_domain::test_support::operations::DeliveryJob =
            serde_json::from_str(payload)
                .expect("synthetic notification must satisfy real domain invariants");
        let phase = serde_json::to_value(job.key().phase).unwrap();
        assert_eq!(
            admission,
            format!(
                "{}:{}:{}",
                job.id().get(),
                phase.as_str().unwrap(),
                job.key().sequence.get()
            )
        );
    }
    assert_eq!(
        scalar("SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_check"),
        0
    );
    let mut conn = SqliteConnection::establish(db.database_url()).unwrap();
    let cards = diesel::sql_query("SELECT r.billing_scene AS scene,v.schedule_id,v.pricing_payload,v.canonical_sha256 FROM rate_card_version v JOIN rate_card r ON r.id=v.rate_card_id").load::<Card>(&mut conn).unwrap();
    assert_eq!(cards.len(), 2);
    for card in cards {
        let scene = serde_json::from_value(Value::String(card.scene)).unwrap();
        cyder_domain::cost::rate_card::v4::ValidatedPricingPayloadV4::decode(
            scene,
            4,
            card.schedule_id,
            &card.pricing_payload,
            cyder_domain::canonical::ContentDigest::try_from_slice(&card.canonical_sha256).unwrap(),
        )
        .unwrap();
    }
    source28::assert_boundary(&db);
    assert_eq!(
        source28::fingerprints(&db),
        before,
        "source28 restart must not reset history"
    );
    if let Ok(destination) = std::env::var("CYDER_PHASE2_SOURCE_FINGERPRINTS") {
        assert_eq!(
            destination,
            "task/evidence/database-refactor-phase2/01-source28.json"
        );
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(destination);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path,serde_json::to_vec_pretty(&serde_json::json!({"source_version":source28::VERSION,"backend":"SQLite","tables":before,"million_scale":"SKIPPED_NOT_REQUIRED"})).unwrap()).unwrap();
    }
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_source27_and_empty_source28_remain_independent_of_current() {
    let source = cyder_database::TestDatabase::new_sqlite_facts_only27("source27.sqlite").await;
    assert_eq!(
        source28::rows(
            &source,
            "SELECT MAX(version) AS value FROM __diesel_schema_migrations"
        ),
        ["20261012090000"]
    );
    let empty = source28::empty_sqlite("source28-empty.sqlite").await;
    assert_eq!(
        source28::rows(
            &empty,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
        ),
        ["0"]
    );
    assert_eq!(source28::fingerprints(&empty).len(), 73);
    source.runtime().close_and_drain().await;
    empty.runtime().close_and_drain().await;
}
