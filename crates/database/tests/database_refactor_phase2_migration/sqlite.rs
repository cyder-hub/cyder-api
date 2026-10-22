use super::{
    preparation::{manual_fx, mutate, rows, valid_source28},
    target,
};
use cyder_database::{
    TestDatabase,
    test_support::{phase2_preparation as phase2, source28},
};
use diesel::{Connection, SqliteConnection, connection::SimpleConnection};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const AT: i64 = 1_900_000_000_000;
pub(super) fn connect(db: &TestDatabase) -> SqliteConnection {
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    c.batch_execute(
        "PRAGMA foreign_keys=ON; PRAGMA legacy_alter_table=OFF; PRAGMA temp_store=MEMORY",
    )
    .unwrap();
    c
}
fn pragmas(c: &mut SqliteConnection) -> Vec<Value> {
    rows(
        c,
        "SELECT json_array(foreign_keys,legacy_alter_table,temp_store) AS value FROM pragma_foreign_keys,pragma_legacy_alter_table,pragma_temp_store",
    )
}
fn catalog(c: &mut SqliteConnection) -> Vec<Value> {
    rows(
        c,
        "SELECT json_array(type,name,tbl_name,sql) AS value FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type,name",
    )
}
fn no_staging(c: &mut SqliteConnection) {
    assert_eq!(
        rows(
            c,
            "SELECT json_array(count(*)) AS value FROM sqlite_temp_master WHERE name LIKE 'phase2_%'"
        ),
        vec![json!([0])]
    );
}
pub(super) fn target_fingerprints(c: &mut SqliteConnection) -> BTreeMap<String, Vec<Value>> {
    target()["tables"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(n, t)| {
            let cols = t["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| format!("quote(\"{}\")", c["name"].as_str().unwrap()))
                .collect::<Vec<_>>()
                .join(",");
            (
                n.clone(),
                rows(
                    c,
                    &format!("SELECT json_array({cols}) AS value FROM \"{n}\" ORDER BY value"),
                ),
            )
        })
        .collect()
}
fn source_projection(c: &mut SqliteConnection, table: &str) -> Vec<Value> {
    let m: Value = serde_json::from_str(source28::SCHEMA_MANIFEST).unwrap();
    let cols = m["tables"][table]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| format!("quote(\"{}\")", c["name"].as_str().unwrap()))
        .collect::<Vec<_>>()
        .join(",");
    rows(
        c,
        &format!("SELECT json_array({cols}) AS value FROM \"{table}\" ORDER BY value"),
    )
}

#[tokio::test]
async fn sqlite29_nonempty_atomic_upgrade_matches_independent_preservation_and_restart_oracles() {
    let db = valid_source28("phase2-sqlite29-nonempty.sqlite").await;
    let mut c = connect(&db);
    manual_fx(&mut c, 1000, AT - 100, 7);
    manual_fx(&mut c, 1010, AT + 100, 8);
    let before_pragmas = pragmas(&mut c);
    let m = target();
    let retained = m["source_actions"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(n, a)| {
            a.as_str() == Some("PRESERVE")
                && !["rate_card", "rate_card_version", "system_setting"].contains(&n.as_str())
        })
        .map(|(n, _)| (n.clone(), source_projection(&mut c, n)))
        .collect::<BTreeMap<_, _>>();
    let report = phase2::migrate_sqlite(&mut c, AT, phase2::FailurePoint::None).unwrap();
    assert!(report.applied);
    let report = report.preparation.unwrap();
    assert_eq!(report.reset_wallets, 4);
    assert_eq!(report.closed_wallets, 1);
    assert_eq!(report.reset_plans, 3);
    assert_eq!(report.removed_plan_versions, 2);
    assert_eq!(report.retained_fx_fact_id, Some(1001));
    assert_eq!(pragmas(&mut c), before_pragmas);
    phase2::validate_target_sqlite(&mut c).unwrap();
    no_staging(&mut c);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(count(*),max(version)) AS value FROM __diesel_schema_migrations"
        ),
        vec![json!([29, "20261020120000"])]
    );
    let actual = target_fingerprints(&mut c);
    assert_eq!(actual.len(), 55);
    for (n, expected) in retained {
        assert_eq!(actual[&n], expected, "retained {n}");
    }
    for n in m["cleared_tables"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|n| actual.contains_key(*n))
        .chain(["request_record_data", "request_record_tool"])
    {
        assert!(actual[n].is_empty(), "reset {n}");
    }
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at) AS value FROM credit_account ORDER BY user_id"
        ),
        vec![
            json!([156124233170944_i64, "USD", 0, 0, 0, 9, AT]),
            json!([156124233170945_i64, "CNY", 0, 0, 0, 1, AT]),
            json!([156124233170946_i64, "USD", 0, 0, 0, 3, AT]),
            json!([156124233267200_i64, "USD", 0, 0, 0, 1, AT])
        ]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(current_version_id,revision,enabled,last_processed_cycle_key,next_scheduled_at) AS value FROM credit_replenishment_plan ORDER BY current_version_id"
        ),
        vec![
            json!([703, 2, 0, null, null]),
            json!([713, 3, 0, null, null]),
            json!([721, 1, 0, null, null])
        ]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(id,amount_picos,created_at) AS value FROM credit_replenishment_plan_version ORDER BY id"
        ),
        vec![
            json!([703, 9000000, 1800000002000_i64]),
            json!([713, 2000000, 1800000003000_i64]),
            json!([721, 3000000, 1800000001000_i64])
        ]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(id,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at) AS value FROM fx_rate_fact"
        ),
        vec![json!([1001, 7, 1, "MANUAL", null, "rate-note", AT - 100])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(current_version_id) AS value FROM model_billing_profile WHERE id=42"
        ),
        vec![json!([22601])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(id,pricing_schema_version) AS value FROM rate_card_version ORDER BY id"
        ),
        vec![json!([401, 5]), json!([22101, 5])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(count(*)) AS value FROM user_auth_session WHERE revoked_at IS NULL"
        ),
        vec![json!([0])]
    );
    // New authoritative data after the upgrade proves restart cannot clear again.
    c.batch_execute("UPDATE credit_account SET available_amount_picos=77,revision=revision+1; UPDATE system_setting SET value_json='false',revision=revision+1 WHERE setting_key='fx.automatic_enabled'").unwrap();
    let committed = target_fingerprints(&mut c);
    let committed_catalog = catalog(&mut c);
    let again =
        phase2::migrate_sqlite(&mut c, AT + 100, phase2::FailurePoint::AfterPreparation).unwrap();
    assert!(!again.applied);
    assert!(again.preparation.is_none());
    assert_eq!(target_fingerprints(&mut c), committed);
    assert_eq!(catalog(&mut c), committed_catalog);
    drop(c);
    let mut c = connect(&db);
    assert!(
        !phase2::migrate_sqlite(&mut c, AT + 200, phase2::FailurePoint::None)
            .unwrap()
            .applied
    );
    assert_eq!(target_fingerprints(&mut c), committed);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite29_all_five_faults_restore_source_data_catalog_pragmas_and_registration() {
    for (i, fault) in [
        phase2::FailurePoint::AfterPreparation,
        phase2::FailurePoint::AfterHistoryClear,
        phase2::FailurePoint::AfterConfigCopy,
        phase2::FailurePoint::BeforeConstraintsRestore,
        phase2::FailurePoint::BeforeRegistration,
    ]
    .into_iter()
    .enumerate()
    {
        let db = valid_source28(&format!("phase2-sqlite29-fault-{i}.sqlite")).await;
        let mut c = connect(&db);
        if i % 2 == 1 {
            c.batch_execute(
                "PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; PRAGMA temp_store=DEFAULT",
            )
            .unwrap();
        }
        let before = source28::fingerprints(&db);
        let original = catalog(&mut c);
        let settings = pragmas(&mut c);
        let e = phase2::migrate_sqlite(&mut c, AT, fault).unwrap_err();
        assert_eq!(e.code, phase2::PreparationCode::InjectedFailure, "{e}");
        assert_eq!(source28::fingerprints(&db), before);
        assert_eq!(catalog(&mut c), original);
        assert_eq!(pragmas(&mut c), settings);
        no_staging(&mut c);
        source28::assert_boundary(&db);
        assert!(
            phase2::migrate_sqlite(&mut c, AT + 1, phase2::FailurePoint::None)
                .unwrap()
                .applied
        );
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn sqlite29_empty_upgrade_is_exact_and_has_no_invented_financial_facts() {
    let db = source28::empty_sqlite("phase2-sqlite29-empty.sqlite").await;
    let mut c = connect(&db);
    assert!(
        phase2::migrate_sqlite(&mut c, AT, phase2::FailurePoint::None)
            .unwrap()
            .applied
    );
    let actual = target_fingerprints(&mut c);
    assert_eq!(actual.len(), 55);
    for n in [
        "credit_account",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_transaction",
        "credit_adjustment_receipt",
        "credit_replenishment_cycle",
        "fx_rate_fact",
        "request_record",
        "request_record_data",
        "request_record_tool",
        "request_artifact",
    ] {
        assert!(actual[n].is_empty(), "empty source must not invent {n}");
    }
    assert_eq!(actual["system_setting"].len(), 3);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(value_json,revision) AS value FROM system_setting WHERE setting_key='fx.automatic_enabled'"
        ),
        vec![json!(["true", 0])]
    );
    phase2::validate_target_sqlite(&mut c).unwrap();
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite29_restart_detects_catalog_drift_and_lossy_down_cannot_remove_the_marker() {
    let db = valid_source28("phase2-sqlite29-down.sqlite").await;
    let mut c = connect(&db);
    phase2::migrate_sqlite(&mut c, AT, phase2::FailurePoint::None).unwrap();
    let before = target_fingerprints(&mut c);
    let original = catalog(&mut c);
    let down = include_str!(
        "../../migrations/sqlite_r102/2026-10-20-120000_database_refactor_phase2/down.sql"
    );
    assert!(
        c.transaction::<(), diesel::result::Error, _>(|c| c.batch_execute(down))
            .is_err()
    );
    assert_eq!(target_fingerprints(&mut c), before);
    assert_eq!(catalog(&mut c), original);
    no_staging(&mut c);
    c.batch_execute("DROP TRIGGER trg_phase2_request_record_immutable_update")
        .unwrap();
    assert_eq!(
        phase2::migrate_sqlite(&mut c, AT + 1, phase2::FailurePoint::None)
            .unwrap_err()
            .code,
        phase2::PreparationCode::Catalog
    );
    assert_eq!(target_fingerprints(&mut c), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite29_refuses_owned_temp_objects_and_nested_transactions_without_mutation() {
    let db = valid_source28("phase2-sqlite29-connection.sqlite").await;
    let mut c = connect(&db);
    c.batch_execute(
        "CREATE TEMP TABLE caller_owned(value INTEGER); INSERT INTO caller_owned VALUES(73)",
    )
    .unwrap();
    let before = source28::fingerprints(&db);
    let settings = pragmas(&mut c);
    assert_eq!(
        phase2::migrate_sqlite(&mut c, AT, phase2::FailurePoint::None)
            .unwrap_err()
            .code,
        phase2::PreparationCode::SourceBoundary
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(value) AS value FROM caller_owned"
        ),
        vec![json!([73])]
    );
    assert_eq!(pragmas(&mut c), settings);
    c.batch_execute("DROP TABLE caller_owned").unwrap();
    c.transaction::<(), diesel::result::Error, _>(|c| {
        assert_eq!(
            phase2::migrate_sqlite(c, AT, phase2::FailurePoint::None)
                .unwrap_err()
                .code,
            phase2::PreparationCode::SourceBoundary
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(source28::fingerprints(&db), before);
    assert_eq!(pragmas(&mut c), settings);
    no_staging(&mut c);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite29_bad_source_rejects_before_clearing_and_restores_connection_settings() {
    for (i, sql, code) in [
        (
            0,
            "UPDATE rate_card_version SET canonical_sha256=zeroblob(32) WHERE id=401",
            phase2::PreparationCode::InvalidDigest,
        ),
        (
            1,
            "UPDATE model_billing_profile SET current_version_id=156124233633795 WHERE id=42; UPDATE rate_card SET currency_code='EUR' WHERE id=22100",
            phase2::PreparationCode::UnsupportedCurrencyReference,
        ),
        (
            2,
            "UPDATE credit_balance_projection SET revision=9223372036854775807 WHERE credit_account_id=70",
            phase2::PreparationCode::Overflow,
        ),
        (
            3,
            "UPDATE model SET current_version_id=13 WHERE id=10",
            phase2::PreparationCode::Ownership,
        ),
        (
            4,
            "UPDATE provider_version SET config_json='{\"secret\":\"NEVER_REPORT_SYNTHETIC_PAYLOAD\"}' WHERE id=2",
            phase2::PreparationCode::InvalidValue,
        ),
        (
            5,
            "DELETE FROM __diesel_schema_migrations WHERE version='20260928120000'",
            phase2::PreparationCode::SourceBoundary,
        ),
        (
            6,
            "INSERT INTO __diesel_schema_migrations(version) VALUES('20990101000000')",
            phase2::PreparationCode::SourceBoundary,
        ),
    ] {
        let db = valid_source28(&format!("phase2-sqlite29-bad-{i}.sqlite")).await;
        let mut c = connect(&db);
        mutate(&mut c, sql);
        let before = source28::fingerprints(&db);
        let original = catalog(&mut c);
        let settings = pragmas(&mut c);
        let e = phase2::migrate_sqlite(&mut c, AT, phase2::FailurePoint::None).unwrap_err();
        assert_eq!(e.code, code, "{e}");
        assert!(!e.to_string().contains("NEVER_REPORT_SYNTHETIC_PAYLOAD"));
        assert_eq!(source28::fingerprints(&db), before);
        assert_eq!(catalog(&mut c), original);
        assert_eq!(pragmas(&mut c), settings);
        no_staging(&mut c);
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn sqlite29_small_id_future_max_version_and_unbound_unsupported_card_follow_the_approved_policy()
 {
    let db = valid_source28("phase2-sqlite29-policy.sqlite").await;
    let mut c = connect(&db);
    mutate(
        &mut c,
        "UPDATE users SET is_enabled=TRUE WHERE id=156124233170945; INSERT INTO credit_replenishment_plan_version SELECT 702,plan_id,3,schema_version,mode,17000000,cap_amount_picos,interval_kind,timezone,2100000000000,1800000004000 FROM credit_replenishment_plan_version WHERE id=703; INSERT INTO rate_card SELECT 30000,'unbound-eur','Unbound EUR',description,billing_scene,'EUR',revision,archived_at,created_at,updated_at FROM rate_card WHERE id=400; INSERT INTO rate_card_version SELECT 30100,30000,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE id=401",
    );
    let r = phase2::migrate_sqlite(&mut c, AT, phase2::FailurePoint::None)
        .unwrap()
        .preparation
        .unwrap();
    assert_eq!(r.removed_unsupported_cards, 1);
    assert_eq!(r.removed_plan_versions, 3);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(current_version_id) AS value FROM credit_replenishment_plan WHERE user_id=156124233170946"
        ),
        vec![json!([702])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(id,amount_picos,created_at) AS value FROM credit_replenishment_plan_version WHERE id=702"
        ),
        vec![json!([702, 17000000, 1800000004000_i64])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(count(*)) AS value FROM rate_card WHERE id=30000"
        ),
        vec![json!([0])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(is_enabled) AS value FROM users WHERE id=156124233170945"
        ),
        vec![json!([1])]
    );
    phase2::validate_target_sqlite(&mut c).unwrap();
    db.runtime().close_and_drain().await;
}
