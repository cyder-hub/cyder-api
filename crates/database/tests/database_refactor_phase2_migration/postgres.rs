use cyder_database::{
    TestDatabase,
    test_support::{phase2_preparation as prep, phase2_source28_postgres as source},
};
use diesel::connection::SimpleConnection;
use diesel::{Connection, PgConnection};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
const AT: i64 = 1_900_000_000_000;
fn url() -> String {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL17 test URL");
    source::validate_url(&url).unwrap();
    url
}
pub(super) async fn valid_source() -> TestDatabase {
    let db = source::nonempty(&url()).await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    source::mutate(
        &mut c,
        r#"UPDATE provider_version SET config_json='{"base_url_override":null,"use_proxy":false}' WHERE id=2"#,
    );
    use cyder_domain::{
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::{RequestPatchRuleInput, RequestPatchRulesPayload},
    };
    let patch = RequestPatchRulesPayload::from_inputs(&[RequestPatchRuleInput {
        placement: RequestPatchPlacement::Body,
        target: "/temperature".into(),
        operation: RequestPatchOperation::Remove,
        value_json: None,
        description: None,
    }])
    .unwrap();
    source::mutate(
        &mut c,
        &format!(
            "INSERT INTO request_patch_variant VALUES(60000,1,'CHAT_COMPLETIONS',NULL,60001,NULL,0,NULL,1800000000000,1800000000000); INSERT INTO request_patch_variant_version VALUES(60001,60000,NULL,TRUE,FALSE,1,{},decode('{}','hex'),1800000000000)",
            text(patch.canonical()),
            hex(patch.digest().as_bytes())
        ),
    );
    db
}
fn hex(b: &[u8]) -> String {
    super::preparation::hex(b)
}
fn text(s: &str) -> String {
    format!("convert_from(decode('{}','hex'),'UTF8')", hex(s.as_bytes()))
}
fn manual_fx(c: &mut PgConnection, base: i64, at: i64, n: i64) {
    source::mutate(
        c,
        &format!(
            "INSERT INTO fx_rate_observation VALUES({base},'MANUAL',NULL,NULL,NULL,{at},'2030-03-17',decode('{}','hex'),NULL,'rate-note'); INSERT INTO fx_rate_fact VALUES({a},{base},0,'USD','CNY',{n},1,'DIRECT',NULL,NULL,{at}); INSERT INTO fx_rate_fact VALUES({b},{base},1,'CNY','USD',1,{n},'INVERSE',{a},NULL,{at})",
            format!("{:02x}", base % 256).repeat(32),
            a = base + 1,
            b = base + 2
        ),
    );
}
fn target_fingerprints(c: &mut PgConnection) -> BTreeMap<String, Value> {
    use sha2::{Digest, Sha256};
    super::target()["tables"].as_object().unwrap().iter().map(|(n,t)|{
        let cols=t["columns"].as_array().unwrap().iter().map(|col|{
            let name=col["name"].as_str().unwrap();
            match col["postgres_type"].as_str().unwrap(){"BYTEA"=>format!("encode(\"{name}\",'hex')"),"BOOLEAN"=>format!("CASE WHEN \"{name}\" IS NULL THEN NULL WHEN \"{name}\" THEN 1 ELSE 0 END"),_=>format!("\"{name}\"")}
        }).collect::<Vec<_>>().join(",");
        let r=source::rows(c,&format!("SELECT json_build_array({cols})::text AS value FROM \"{n}\""));
        let mut values=r.iter().map(|r|serde_json::to_string(r).unwrap()).collect::<Vec<_>>();values.sort();
        (n.clone(),json!({"rows":values.len(),"sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&values).unwrap()))}))
    }).collect()
}
fn sqlite_fingerprints(c: &mut diesel::SqliteConnection) -> BTreeMap<String, Value> {
    use sha2::{Digest, Sha256};
    super::target()["tables"].as_object().unwrap().iter().map(|(n,t)|{
        let cols=t["columns"].as_array().unwrap().iter().map(|col|{let name=col["name"].as_str().unwrap();if col["postgres_type"]=="BYTEA" {format!("CASE WHEN \"{name}\" IS NULL THEN NULL ELSE lower(hex(\"{name}\")) END")} else {format!("\"{name}\"")}}).collect::<Vec<_>>().join(",");
        let r=super::preparation::rows(c,&format!("SELECT json_array({cols}) AS value FROM \"{n}\""));let mut values=r.iter().map(|r|serde_json::to_string(r).unwrap()).collect::<Vec<_>>();values.sort();
        (n.clone(),json!({"rows":values.len(),"sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&values).unwrap()))}))
    }).collect()
}
fn no_staging(c: &mut PgConnection) {
    assert_eq!(
        source::rows(
            c,
            "SELECT json_build_array(count(*))::text AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema() AND relname LIKE 'phase2_%'"
        ),
        vec![json!([0])]
    );
}
fn markers(c: &mut PgConnection) -> Vec<Value> {
    source::rows(
        c,
        "SELECT json_build_array(version)::text AS value FROM __diesel_schema_migrations ORDER BY version",
    )
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_nonempty_upgrade_equals_sqlite_and_preserves_new_data_on_reconnect() {
    let db = valid_source().await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    manual_fx(&mut c, 1000, AT - 100, 7);
    manual_fx(&mut c, 1010, AT + 100, 8);
    let sqlite = super::preparation::valid_source28("phase2-pg-parity.sqlite").await;
    let mut sc = super::sqlite::connect(&sqlite);
    super::preparation::manual_fx(&mut sc, 1000, AT - 100, 7);
    super::preparation::manual_fx(&mut sc, 1010, AT + 100, 8);
    let report = prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None).unwrap();
    let sr = prep::migrate_sqlite(&mut sc, AT, prep::FailurePoint::None).unwrap();
    assert_eq!(report, sr);
    assert!(report.applied);
    assert_eq!(report.preparation.unwrap().retained_fx_fact_id, Some(1001));
    assert_eq!(target_fingerprints(&mut c), sqlite_fingerprints(&mut sc));
    prep::validate_target_postgres(&mut c).unwrap();
    no_staging(&mut c);
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(count(*),max(version))::text AS value FROM __diesel_schema_migrations"
        ),
        vec![json!([29, "20261020120000"])]
    );
    c.batch_execute("UPDATE credit_account SET available_amount_picos=77,revision=revision+1; UPDATE system_setting SET value_json='false',revision=revision+1 WHERE setting_key='fx.automatic_enabled'").unwrap();
    let before = target_fingerprints(&mut c);
    let catalog = source::catalog(&mut c);
    assert!(
        !prep::migrate_postgres(&mut c, AT + 1, prep::FailurePoint::AfterPreparation)
            .unwrap()
            .applied
    );
    assert_eq!(target_fingerprints(&mut c), before);
    assert_eq!(source::catalog(&mut c), catalog);
    drop(c);
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    assert!(
        !prep::migrate_postgres(&mut c, AT + 2, prep::FailurePoint::None)
            .unwrap()
            .applied
    );
    assert_eq!(target_fingerprints(&mut c), before);
    db.runtime().close_and_drain().await;
    sqlite.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_all_five_failures_restore_full_source_catalog_rows_and_session_settings() {
    for fault in [
        prep::FailurePoint::AfterPreparation,
        prep::FailurePoint::AfterHistoryClear,
        prep::FailurePoint::AfterConfigCopy,
        prep::FailurePoint::BeforeConstraintsRestore,
        prep::FailurePoint::BeforeRegistration,
    ] {
        let db = valid_source().await;
        let mut c = PgConnection::establish(db.database_url()).unwrap();
        let before = source::fingerprints(&mut c);
        let original = source::catalog(&mut c);
        let version = markers(&mut c);
        let settings = source::rows(
            &mut c,
            "SELECT json_build_array(current_setting('lock_timeout'),current_setting('session_replication_role'))::text AS value",
        );
        let e = prep::migrate_postgres(&mut c, AT, fault).unwrap_err();
        assert_eq!(e.code, prep::PreparationCode::InjectedFailure, "{e}");
        assert_eq!(source::fingerprints(&mut c), before);
        assert_eq!(source::catalog(&mut c), original);
        assert_eq!(markers(&mut c), version);
        assert_eq!(
            source::rows(
                &mut c,
                "SELECT json_build_array(current_setting('lock_timeout'),current_setting('session_replication_role'))::text AS value"
            ),
            settings
        );
        no_staging(&mut c);
        assert!(
            prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None)
                .unwrap()
                .applied
        );
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_empty_upgrade_has_no_invented_financial_facts_and_exact_manifest_columns() {
    let db = source::empty(&url()).await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None).unwrap();
    let actual = source::catalog(&mut c);
    let columns = actual["columns"].as_array().unwrap();
    assert_eq!(columns.len(), 489);
    assert_eq!(
        columns
            .iter()
            .map(|c| c["table_name"].as_str().unwrap())
            .collect::<BTreeSet<_>>()
            .len(),
        55
    );
    let m = super::target();
    for (table, t) in m["tables"].as_object().unwrap() {
        let cols = columns
            .iter()
            .filter(|c| c["table_name"] == table.as_str())
            .collect::<Vec<_>>();
        let expected = t["columns"].as_array().unwrap();
        assert_eq!(cols.len(), expected.len(), "{table}");
        for (c, e) in cols.iter().zip(expected) {
            assert_eq!(c["column_name"], e["name"], "{table}");
            assert_eq!(
                c["is_nullable"] == "YES",
                e["nullable"].as_bool().unwrap(),
                "{table}"
            );
            let kind = match e["postgres_type"].as_str().unwrap() {
                "BIGINT" => "bigint",
                "INTEGER" => "integer",
                "SMALLINT" => "smallint",
                "BOOLEAN" => "boolean",
                "BYTEA" => "bytea",
                "TEXT" => "text",
                s => panic!("unknown contract type {s}"),
            };
            assert_eq!(c["data_type"], kind, "{table}");
        }
    }
    let fp = target_fingerprints(&mut c);
    for name in [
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
        assert_eq!(fp[name]["rows"], 0, "{name}");
    }
    assert_eq!(fp["system_setting"]["rows"], 3);
    no_staging(&mut c);
    db.runtime().close_and_drain().await;
}

fn basis_fault(c: &mut PgConnection) {
    use cyder_domain::{
        cost::rate_card::{
            v2::UnitPriceV2,
            v4::{PricingPayloadV4, ValidatedPricingPayloadV4},
        },
        model::BillingScene,
    };
    let row = source::rows(
        c,
        "SELECT json_build_array(pricing_payload,schedule_id)::text AS value FROM rate_card_version WHERE id=401",
    );
    let mut p: PricingPayloadV4 = serde_json::from_str(row[0][0].as_str().unwrap()).unwrap();
    let scheduled = p.scheduled.as_mut().unwrap();
    for profile in [
        &mut scheduled.default_profile,
        &mut scheduled.alternate_profile,
    ] {
        match &mut profile.base.items[0].unit_price {
            UnitPriceV2::Flat {
                pricing_quantity, ..
            }
            | UnitPriceV2::SpecTable {
                pricing_quantity, ..
            } => *pricing_quantity = 1000,
        }
    }
    let v = ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, row[0][1].as_i64(), p)
        .unwrap();
    source::mutate(
        c,
        &format!(
            "UPDATE rate_card_version SET pricing_payload={},canonical_sha256=decode('{}','hex') WHERE id=401",
            text(v.canonical()),
            hex(v.digest().as_bytes())
        ),
    );
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_bad_source_hash_basis_currency_ownership_and_overflow_are_atomic_and_redacted()
{
    for (sql, code) in [
        (
            "UPDATE rate_card_version SET canonical_sha256=decode(repeat('00',32),'hex') WHERE id=401",
            prep::PreparationCode::InvalidDigest,
        ),
        (
            "UPDATE pricing_schedule_version SET canonical_sha256=decode(repeat('00',32),'hex') WHERE id=501",
            prep::PreparationCode::InvalidDigest,
        ),
        (
            "UPDATE request_patch_variant_version SET payload_hash=decode(repeat('00',32),'hex') WHERE id=60001",
            prep::PreparationCode::InvalidDigest,
        ),
        (
            "UPDATE rate_card SET currency_code='EUR' WHERE id=22100",
            prep::PreparationCode::UnsupportedCurrencyReference,
        ),
        (
            "UPDATE rate_card SET billing_scene='IMAGE_GENERATION' WHERE id=22100",
            prep::PreparationCode::Ownership,
        ),
        (
            "UPDATE credit_balance_projection SET revision=9223372036854775807 WHERE credit_account_id=70",
            prep::PreparationCode::Overflow,
        ),
        (
            "UPDATE credit_replenishment_plan SET revision=9223372036854775807 WHERE id=700",
            prep::PreparationCode::Overflow,
        ),
        (
            "UPDATE provider_version SET config_json='{\"secret\":\"NEVER_ECHO_FIXTURE\"}' WHERE id=2",
            prep::PreparationCode::InvalidValue,
        ),
        (
            "DELETE FROM __diesel_schema_migrations WHERE version='20260928120000'",
            prep::PreparationCode::SourceBoundary,
        ),
        (
            "INSERT INTO __diesel_schema_migrations(version) VALUES('20990101000000')",
            prep::PreparationCode::SourceBoundary,
        ),
        ("BASIS", prep::PreparationCode::NonstandardBasis),
    ] {
        let db = valid_source().await;
        let mut c = PgConnection::establish(db.database_url()).unwrap();
        if sql == "BASIS" {
            basis_fault(&mut c);
        } else {
            source::mutate(&mut c, sql);
        }
        let before = source::fingerprints(&mut c);
        let original = source::catalog(&mut c);
        let version = markers(&mut c);
        let e = prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None).unwrap_err();
        assert_eq!(e.code, code, "{e}");
        assert!(!e.to_string().contains("NEVER_ECHO_FIXTURE"));
        if code == prep::PreparationCode::NonstandardBasis {
            assert_eq!(e.row_id, Some(401));
            assert_eq!(e.related_id, Some(400));
            assert!(e.field.ends_with("pricing_quantity"));
        }
        assert_eq!(source::fingerprints(&mut c), before);
        assert_eq!(source::catalog(&mut c), original);
        assert_eq!(markers(&mut c), version);
        no_staging(&mut c);
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_future_saved_small_id_closed_user_and_unbound_currency_follow_exact_policy() {
    let db = valid_source().await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    source::mutate(
        &mut c,
        "UPDATE users SET is_enabled=TRUE WHERE id=156124233170945; INSERT INTO credit_replenishment_plan_version SELECT 702,plan_id,3,schema_version,mode,17000000,cap_amount_picos,interval_kind,timezone,2100000000000,1800000004000 FROM credit_replenishment_plan_version WHERE id=703; INSERT INTO rate_card SELECT 30000,'unbound-eur','Unbound EUR',description,billing_scene,'EUR',revision,archived_at,created_at,updated_at FROM rate_card WHERE id=400; INSERT INTO rate_card_version SELECT 30100,30000,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE id=401",
    );
    let r = prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None)
        .unwrap()
        .preparation
        .unwrap();
    assert_eq!(
        (
            r.removed_unsupported_cards,
            r.removed_plan_versions,
            r.closed_wallets
        ),
        (1, 3, 1)
    );
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(current_version_id,enabled,last_processed_cycle_key,next_scheduled_at)::text AS value FROM credit_replenishment_plan WHERE user_id=156124233170946"
        ),
        vec![json!([702, false, null, null])]
    );
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(id,amount_picos,created_at)::text AS value FROM credit_replenishment_plan_version WHERE id=702"
        ),
        vec![json!([702, 17000000, 1800000004000_i64])]
    );
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(is_enabled)::text AS value FROM users WHERE id=156124233170945"
        ),
        vec![json!([true])]
    );
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(count(*))::text AS value FROM rate_card WHERE id=30000"
        ),
        vec![json!([0])]
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_lossy_down_drift_and_owned_connection_state_fail_without_data_changes() {
    let db = valid_source().await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    let before = source::fingerprints(&mut c);
    c.batch_execute(
        "CREATE TEMP TABLE caller_owned(value BIGINT); INSERT INTO caller_owned VALUES(73)",
    )
    .unwrap();
    assert_eq!(
        prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None)
            .unwrap_err()
            .code,
        prep::PreparationCode::SourceBoundary
    );
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(value)::text AS value FROM caller_owned"
        ),
        vec![json!([73])]
    );
    c.batch_execute("DROP TABLE caller_owned").unwrap();
    c.transaction::<(), diesel::result::Error, _>(|c| {
        assert_eq!(
            prep::migrate_postgres(c, AT, prep::FailurePoint::None)
                .unwrap_err()
                .code,
            prep::PreparationCode::SourceBoundary
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(source::fingerprints(&mut c), before);
    prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None).unwrap();
    let before = target_fingerprints(&mut c);
    let original = source::catalog(&mut c);
    let marker = markers(&mut c);
    let down = include_str!(
        "../../migrations/postgres_r102/2026-10-20-120000_database_refactor_phase2/down.sql"
    );
    assert!(
        c.transaction::<(), diesel::result::Error, _>(|c| c.batch_execute(down))
            .is_err()
    );
    assert_eq!(target_fingerprints(&mut c), before);
    assert_eq!(source::catalog(&mut c), original);
    assert_eq!(markers(&mut c), marker);
    no_staging(&mut c);
    c.batch_execute(
        "ALTER TABLE request_record DISABLE TRIGGER trg_phase2_request_record_immutable",
    )
    .unwrap();
    assert_eq!(
        prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None)
            .unwrap_err()
            .code,
        prep::PreparationCode::Catalog
    );
    assert_eq!(target_fingerprints(&mut c), before);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_competing_runners_wait_on_the_native_registration_lock_and_reset_once() {
    use std::sync::{Arc, Barrier};
    let db = valid_source().await;
    let mut owner = PgConnection::establish(db.database_url()).unwrap();
    let pid = source::rows(
        &mut owner,
        "SELECT json_build_array(pg_backend_pid())::text AS value",
    )[0][0]
        .as_i64()
        .unwrap();
    owner
        .batch_execute("BEGIN; LOCK TABLE __diesel_schema_migrations IN ACCESS EXCLUSIVE MODE")
        .unwrap();
    let barrier = Arc::new(Barrier::new(3));
    let mut jobs = vec![];
    for label in ["cyder_phase2_runner_a", "cyder_phase2_runner_b"] {
        let url = db.database_url().to_owned();
        let b = Arc::clone(&barrier);
        jobs.push(std::thread::spawn(move || {
            let mut c = PgConnection::establish(&url).unwrap();
            c.batch_execute(&format!("SET application_name='{label}'"))
                .unwrap();
            b.wait();
            prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None)
        }));
    }
    barrier.wait();
    let mut observer = PgConnection::establish(db.database_url()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let observed = loop {
        let n=source::rows(&mut observer,&format!("SELECT json_build_array(count(*))::text AS value FROM pg_stat_activity a WHERE a.datname=current_database() AND a.application_name IN ('cyder_phase2_runner_a','cyder_phase2_runner_b') AND a.wait_event_type='Lock' AND {pid}=ANY(pg_blocking_pids(a.pid))"))[0][0].as_i64().unwrap();
        if n == 2 {
            break true;
        }
        if std::time::Instant::now() >= deadline {
            break false;
        }
        std::thread::yield_now();
    };
    owner.batch_execute("COMMIT").unwrap();
    let reports = jobs
        .into_iter()
        .map(|j| j.join().unwrap().unwrap())
        .collect::<Vec<_>>();
    assert!(
        observed,
        "both runners must be observed blocked by the owned native lock"
    );
    assert_eq!(reports.iter().filter(|r| r.applied).count(), 1);
    assert_eq!(
        reports.iter().filter(|r| r.preparation.is_some()).count(),
        1
    );
    assert_eq!(
        source::rows(
            &mut owner,
            "SELECT json_build_array(revision,available_amount_picos)::text AS value FROM credit_account WHERE user_id=156124233170944"
        ),
        vec![json!([9, 0])]
    );
    assert_eq!(markers(&mut owner).len(), 29);
    prep::validate_target_postgres(&mut owner).unwrap();
    db.runtime().close_and_drain().await;
}

fn insert(table: &str, row: Value) -> String {
    let m = super::target();
    let columns = m["tables"][table]["columns"].as_array().unwrap();
    let values = columns
        .iter()
        .map(|col| {
            let v = &row[col["name"].as_str().unwrap()];
            match v {
                Value::Null => "NULL".into(),
                Value::Bool(b) => {
                    if *b {
                        "TRUE".into()
                    } else {
                        "FALSE".into()
                    }
                }
                _ if ["BIGINT", "INTEGER", "SMALLINT"]
                    .iter()
                    .any(|t| col["postgres_type"] == *t) =>
                {
                    v.as_i64()
                        .unwrap_or_else(|| v.as_str().unwrap().parse::<i64>().unwrap())
                        .to_string()
                }
                _ => text(v.as_str().unwrap()),
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "INSERT INTO {table}({}) VALUES({values})",
        columns
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect::<Vec<_>>()
            .join(",")
    )
}
fn request(id: i64) -> (String, String) {
    let (r, d) = super::sqlite_contract::request_rows(id);
    (
        insert("request_record", r),
        insert("request_record_data", d),
    )
}
fn reject(c: &mut PgConnection, sql: &str) {
    assert!(
        c.batch_execute(sql).is_err(),
        "invalid SQL contract row was accepted"
    );
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_native_constraints_enforce_pairs_foreign_owners_flags_and_immutable_facts() {
    let db = valid_source().await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None).unwrap();
    let (root, data) = request(9001);
    assert!(
        c.transaction::<(), diesel::result::Error, _>(|c| c.batch_execute(&root))
            .is_err()
    );
    reject(&mut c, &data);
    for bad in [
        root.replace("156124233170944", "156124233170945"),
        root.replace(",10,11,1,2,", ",20,11,1,2,"),
    ] {
        assert_ne!(root, bad);
        assert!(
            c.transaction::<(), diesel::result::Error, _>(|c| {
                c.batch_execute(&bad)?;
                c.batch_execute(&data)
            })
            .is_err()
        );
    }
    let (_, base) = super::sqlite_contract::request_rows(9001);
    for (field, value) in [
        ("record_format_version", json!(21)),
        ("known_input_tokens", json!("-1")),
        ("primary_pricing_issue_flags", json!(4)),
        ("wallet_amount_picos", Value::Null),
        ("pricing_amount_picos", Value::Null),
        ("pricing_currency_code", json!("EUR")),
        ("detail_json", json!("[]")),
        ("billing_json", json!("{")),
    ] {
        let mut row = base.clone();
        row[field] = value;
        let bad = insert("request_record_data", row);
        assert!(
            c.transaction::<(), diesel::result::Error, _>(|c| {
                c.batch_execute(&root)?;
                c.batch_execute(&bad)
            })
            .is_err(),
            "accepted invalid {field}"
        );
    }
    c.transaction::<(), diesel::result::Error, _>(|c| {
        c.batch_execute(&root)?;
        c.batch_execute(&data)
    })
    .unwrap();
    for sql in [
        "UPDATE credit_account SET consumed_amount_picos=-1 WHERE user_id=156124233170944",
        "UPDATE credit_account SET unknown_exposure_count=9223372036854775808 WHERE user_id=156124233170944",
        "UPDATE credit_replenishment_plan SET next_scheduled_at=1000 WHERE user_id=156124233170944",
        "UPDATE system_setting SET value_json='1' WHERE setting_key='fx.automatic_enabled'",
        "INSERT INTO system_setting VALUES('arbitrary.key','true',1,0,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'CNY','USD',1,7,'MANUAL',NULL,NULL,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',7,0,'MANUAL',NULL,NULL,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',7,1,'PRESET',NULL,NULL,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',7,1,'ECB','2030-99-99',NULL,1000)",
    ] {
        reject(&mut c, sql);
    }
    c.batch_execute("INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',7,1,'MANUAL',NULL,NULL,1000); INSERT INTO fx_rate_fact VALUES(9992,'USD','CNY',7,1,'MANUAL',NULL,NULL,1001); INSERT INTO request_record_tool VALUES(9001,21,NULL,NULL,NULL,'NOT_BILLABLE','UNRATED','NOT_BILLABLE','UNRATED','NOT_REQUIRED','NOT_REQUIRED',1); INSERT INTO credit_adjustment_receipt VALUES('00000000-0000-0000-0000-000000000123',156124233170944,'ADD',1,1,10,'reason',1000)").unwrap();
    assert!(c.batch_execute("INSERT INTO credit_transaction VALUES(9993,156124233170945,'MANUAL_ADD',1,'00000000-0000-0000-0000-000000000123',NULL,NULL,1000)").unwrap_err().to_string().contains("source owner mismatch"));
    c.batch_execute("INSERT INTO credit_transaction VALUES(9993,156124233170944,'MANUAL_ADD',1,'00000000-0000-0000-0000-000000000123',NULL,NULL,1000); INSERT INTO credit_replenishment_cycle VALUES(9994,156124233170944,713,'DAILY:2030-03-17',0,'SCHEDULED',1000)").unwrap();
    reject(
        &mut c,
        "INSERT INTO credit_transaction VALUES(9995,156124233170944,'MANUAL_ADD',1,'00000000-0000-0000-0000-000000000123',NULL,NULL,1001)",
    );
    reject(
        &mut c,
        "INSERT INTO credit_replenishment_cycle VALUES(9995,156124233170945,713,'DAILY:2030-03-18',0,'SCHEDULED',1000)",
    );
    for table in [
        "request_record",
        "request_record_data",
        "request_record_tool",
        "fx_rate_fact",
        "credit_transaction",
        "credit_adjustment_receipt",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
    ] {
        let field = super::target()["tables"][table]["columns"][0]["name"]
            .as_str()
            .unwrap()
            .to_owned();
        reject(&mut c, &format!("UPDATE {table} SET {field}={field}"));
        reject(&mut c, &format!("DELETE FROM {table}"));
    }
    reject(
        &mut c,
        "UPDATE credit_account SET currency_code='CNY' WHERE user_id=156124233170944",
    );
    c.batch_execute(&format!("INSERT INTO request_artifact VALUES(9001,'DOWNSTREAM_REQUEST','LOCAL','PRESENT',1000,1000,NULL,NULL,'JSON','IDENTITY',1,1,'{}','{}')","a".repeat(64),"b".repeat(64))).unwrap();
    c.batch_execute("UPDATE request_artifact SET object_state='MISSING',object_state_updated_at=1100 WHERE request_record_id=9001").unwrap();
    reject(
        &mut c,
        "UPDATE request_artifact SET object_state_updated_at=1200 WHERE request_record_id=9001",
    );
    reject(
        &mut c,
        "UPDATE request_artifact SET object_state='PRESENT',object_state_updated_at=1050 WHERE request_record_id=9001",
    );
    reject(
        &mut c,
        "UPDATE request_artifact SET captured_at=999 WHERE request_record_id=9001",
    );
    prep::validate_target_postgres(&mut c).unwrap();
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_ecb_fact_metadata_and_disabled_automatic_flag_match_sqlite_exactly() {
    let db = valid_source().await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    let sqlite = super::preparation::valid_source28("phase2-ecb-pg-parity.sqlite").await;
    let mut sc = super::sqlite::connect(&sqlite);
    let id = super::preparation::automatic_fx(&mut sc);
    let schema: Value =
        serde_json::from_str(cyder_database::test_support::source28::SCHEMA_MANIFEST).unwrap();
    let mut sql = String::new();
    for table in ["fx_rate_observation", "fx_rate_fact"] {
        let cols = schema["tables"][table]["columns"].as_array().unwrap();
        let projection=cols.iter().map(|col|{let name=col["name"].as_str().unwrap();if col["sqlite_type"]=="BLOB" || col["postgres_type"]=="BYTEA" {format!("CASE WHEN {name} IS NULL THEN NULL ELSE json_object('hex',lower(hex({name}))) END")} else {name.to_owned()}}).collect::<Vec<_>>().join(",");
        let data = super::preparation::rows(
            &mut sc,
            &format!(
                "SELECT json_array({projection}) AS value FROM {table} WHERE id>=2000 ORDER BY id"
            ),
        );
        let names = cols
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect::<Vec<_>>()
            .join(",");
        for row in data {
            let values = row
                .as_array()
                .unwrap()
                .iter()
                .map(|v| match v {
                    Value::Null => "NULL".into(),
                    Value::Number(n) => {
                        assert!(n.is_i64());
                        n.to_string()
                    }
                    Value::String(s) => text(s),
                    Value::Object(o) => format!("decode('{}','hex')", o["hex"].as_str().unwrap()),
                    _ => panic!("unsupported synthetic FX value"),
                })
                .collect::<Vec<_>>()
                .join(",");
            sql.push_str(&format!("INSERT INTO {table}({names}) VALUES({values});"));
        }
    }
    sql.push_str("UPDATE fx_rate_source_state SET automatic_enabled=FALSE,revision=42");
    source::mutate(&mut c, &sql);
    super::preparation::mutate(
        &mut sc,
        "UPDATE fx_rate_source_state SET automatic_enabled=FALSE,revision=42",
    );
    assert_eq!(
        prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None)
            .unwrap()
            .preparation
            .unwrap()
            .retained_fx_fact_id,
        Some(id)
    );
    prep::migrate_sqlite(&mut sc, AT, prep::FailurePoint::None).unwrap();
    assert_eq!(target_fingerprints(&mut c), sqlite_fingerprints(&mut sc));
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(rate_numerator,rate_denominator,source,provider_date,manual_reason)::text AS value FROM fx_rate_fact"
        ),
        vec![json!([7, 1, "ECB", "2030-03-17", null])]
    );
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(value_json,revision)::text AS value FROM system_setting WHERE setting_key='fx.automatic_enabled'"
        ),
        vec![json!(["false", 0])]
    );
    db.runtime().close_and_drain().await;
    sqlite.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_sessions_all_roles_future_times_and_missing_fx_are_preserved_without_reconversion()
 {
    let db = valid_source().await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    let at = 1_790_000_000_000_i64;
    source::mutate(
        &mut c,
        &format!(
            "UPDATE users SET role='manager',password_verifier=(SELECT password_verifier FROM users WHERE role='admin'),credential_revision=1 WHERE id=156124233170944; INSERT INTO user_auth_session SELECT 9504,156124233267200,'pg-admin',refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,NULL,NULL FROM user_auth_session WHERE id=9502; INSERT INTO user_auth_session SELECT 9505,156124233170944,'pg-manager',refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,NULL,NULL FROM user_auth_session WHERE id=9502; INSERT INTO user_auth_session SELECT 9506,156124233170946,'pg-user',refresh_generation,signing_key_id,credential_epoch,{},{},{},{},NULL,NULL FROM user_auth_session WHERE id=9502",
            at + 1,
            at + 1,
            at + 2,
            at + 3
        ),
    );
    let before_accounts = source::rows(
        &mut c,
        &format!(
            "SELECT json_build_array(a.user_id,a.currency_code,b.revision+1,GREATEST(a.updated_at,b.updated_at,{at}))::text AS value FROM credit_account a JOIN credit_balance_projection b ON b.credit_account_id=a.id ORDER BY a.user_id"
        ),
    );
    let r = prep::migrate_postgres(&mut c, at, prep::FailurePoint::None)
        .unwrap()
        .preparation
        .unwrap();
    assert_eq!(r.sessions_to_revoke, 4);
    assert_eq!(r.retained_fx_fact_id, None);
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(user_id,currency_code,revision,updated_at)::text AS value FROM credit_account ORDER BY user_id"
        ),
        before_accounts
    );
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(revoked_at,revoked_reason)::text AS value FROM user_auth_session WHERE id=9503"
        ),
        vec![json!([1750000000000_i64, "operator-revoked"])]
    );
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(id,revoked_at,revoked_reason)::text AS value FROM user_auth_session WHERE id>=9504 ORDER BY id"
        ),
        vec![
            json!([9504, at, "DATABASE_REFACTOR_PHASE2"]),
            json!([9505, at, "DATABASE_REFACTOR_PHASE2"]),
            json!([9506, at + 1, "DATABASE_REFACTOR_PHASE2"])
        ]
    );
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(current_version_id)::text AS value FROM credit_replenishment_plan WHERE user_id=156124233170946"
        ),
        vec![json!([703])]
    );
    let saved = target_fingerprints(&mut c);
    assert!(
        !prep::migrate_postgres(&mut c, at + 10, prep::FailurePoint::None)
            .unwrap()
            .applied
    );
    assert_eq!(target_fingerprints(&mut c), saved);
    db.runtime().close_and_drain().await;
}

fn normalized_expr(s: &str) -> String {
    s.replace("::text", "")
        .replace("::bigint", "")
        .chars()
        .filter(|c| !c.is_whitespace() && !['(', ')', '"'].contains(c))
        .collect()
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_native_foreign_keys_indexes_and_retired_function_cleanup_match_manifest() {
    let db = valid_source().await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    prep::migrate_postgres(&mut c, AT, prep::FailurePoint::None).unwrap();
    let m = super::target();
    for (table, t) in m["tables"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, t)| t["objects"].as_array().unwrap().is_empty())
    {
        let actual = source::rows(
            &mut c,
            &format!(
                "SELECT json_build_array((SELECT json_agg(a.attname ORDER BY u.ord) FROM unnest(f.conkey) WITH ORDINALITY u(attnum,ord) JOIN pg_attribute a ON a.attrelid=f.conrelid AND a.attnum=u.attnum),p.relname,(SELECT json_agg(a.attname ORDER BY u.ord) FROM unnest(f.confkey) WITH ORDINALITY u(attnum,ord) JOIN pg_attribute a ON a.attrelid=f.confrelid AND a.attnum=u.attnum),CASE f.confdeltype WHEN 'r' THEN 'RESTRICT' WHEN 'c' THEN 'CASCADE' ELSE 'NO ACTION' END,f.condeferrable,f.condeferred)::text AS value FROM pg_constraint f JOIN pg_class t ON t.oid=f.conrelid JOIN pg_class p ON p.oid=f.confrelid JOIN pg_namespace n ON n.oid=t.relnamespace WHERE n.nspname=current_schema() AND t.relname='{table}' AND f.contype='f'"
            ),
        );
        let actual = actual
            .iter()
            .map(|v| serde_json::to_string(v).unwrap())
            .collect::<BTreeSet<_>>();
        let expected = t["foreign_keys"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                serde_json::to_string(&json!([
                    f["columns"],
                    f["target"],
                    f["target_columns"],
                    f["on_delete"],
                    f["deferred"],
                    f["deferred"]
                ]))
                .unwrap()
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, expected, "foreign keys {table}");
        let indexes = source::rows(
            &mut c,
            &format!(
                "SELECT json_build_array(i.indisunique,COALESCE(pg_get_expr(i.indpred,i.indrelid),''),(SELECT json_agg(pg_get_indexdef(i.indexrelid,k,true) ORDER BY k) FROM generate_series(1,i.indnkeyatts) k),(SELECT json_agg((i.indoption[k-1]::integer & 1)=1 ORDER BY k) FROM generate_series(1,i.indnkeyatts) k))::text AS value FROM pg_index i JOIN pg_class t ON t.oid=i.indrelid JOIN pg_namespace n ON n.oid=t.relnamespace WHERE n.nspname=current_schema() AND t.relname='{table}'"
            ),
        );
        for expected in t["indexes"].as_array().unwrap() {
            let columns = expected["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| normalized_expr(s.as_str().unwrap().trim_end_matches(" DESC")))
                .collect::<Vec<_>>();
            let desc = expected["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().ends_with(" DESC"))
                .collect::<Vec<_>>();
            let pred = normalized_expr(expected["predicate"].as_str().unwrap_or(""));
            let matched = indexes
                .iter()
                .filter(|r| {
                    r[0] == expected["unique"]
                        && normalized_expr(r[1].as_str().unwrap()) == pred
                        && r[2]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|s| normalized_expr(s.as_str().unwrap()))
                            .collect::<Vec<_>>()
                            == columns
                        && r[3]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|b| b.as_bool().unwrap())
                            .collect::<Vec<_>>()
                            == desc
                })
                .count();
            assert_eq!(matched, 1, "index {table}: {expected}");
        }
    }
    let catalog = source::catalog(&mut c);
    for f in catalog["functions"].as_array().unwrap() {
        let tokens = f["definition"]
            .as_str()
            .unwrap()
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .collect::<BTreeSet<_>>();
        for name in m["removed_tables"].as_array().unwrap() {
            assert!(
                !tokens.contains(name.as_str().unwrap()),
                "retired table in function {}",
                f["name"]
            );
        }
    }
    db.runtime().close_and_drain().await;
}
#[test]
fn postgres17_phase2_fixture_rejects_other_databases_and_non_loopback_before_connecting() {
    for url in [
        "postgres://postgres:synthetic@127.0.0.1:55443/cyder_database_refactor_phase2_test",
        "postgresql://postgres@localhost/cyder_database_refactor_phase2_test",
    ] {
        assert!(source::validate_url(url).is_ok());
    }
    for url in [
        "postgres://postgres@127.0.0.1/cyder_database_refactor_phase1_test",
        "postgres://postgres@remote/cyder_database_refactor_phase2_test",
        "postgres://app@localhost/cyder_database_refactor_phase2_test",
        "postgres://postgres@localhost/cyder_database_refactor_phase2_test?host=remote",
    ] {
        assert!(source::validate_url(url).is_err());
    }
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 phase2 database"]
async fn postgres17_source28_and_shared_preparation_preserve_all_original_rows() {
    let db = valid_source().await;
    let mut c = PgConnection::establish(db.database_url()).unwrap();
    let before = source::fingerprints(&mut c);
    let original = source::catalog(&mut c);
    let r = c
        .transaction::<_, prep::PreparationError, _>(|c| prep::prepare_postgres(c, AT))
        .unwrap();
    assert_eq!(
        (
            r.reset_wallets,
            r.closed_wallets,
            r.reset_plans,
            r.retained_cards,
            r.retained_price_versions
        ),
        (4, 1, 3, 2, 2)
    );
    assert_eq!(source::fingerprints(&mut c), before);
    assert_eq!(source::catalog(&mut c), original);
    assert_eq!(
        source::rows(
            &mut c,
            "SELECT json_build_array(count(*),max(version))::text AS value FROM __diesel_schema_migrations"
        ),
        vec![json!([28, "20261014120000"])]
    );
    prep::discard_postgres(&mut c).unwrap();
    db.runtime().close_and_drain().await;
}
