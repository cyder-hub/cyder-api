use super::{
    preparation::{hex, rows, valid_source28},
    sqlite::{connect, target_fingerprints},
    target,
};
use cyder_database::test_support::phase2_preparation as phase2;
use diesel::{
    Connection, SqliteConnection,
    connection::{SimpleConnection, TransactionManager},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
const AT: i64 = 1_900_000_000_000;

#[tokio::test]
async fn sqlite29_actual_catalog_matches_manifest_types_primary_keys_foreign_keys_and_indexes() {
    let db = valid_source28("phase2-sqlite29-catalog-contract.sqlite").await;
    let mut c = connect(&db);
    phase2::migrate_sqlite(&mut c, AT, phase2::FailurePoint::None).unwrap();
    let m = target();
    let mut columns = 0;
    let mut widest = 0;
    for (name, t) in m["tables"].as_object().unwrap() {
        let actual = rows(
            &mut c,
            &format!(
                "SELECT json_array(name,upper(type),\"notnull\",pk) AS value FROM pragma_table_info('{name}') ORDER BY cid"
            ),
        );
        let expected = t["columns"].as_array().unwrap();
        assert_eq!(actual.len(), expected.len(), "columns {name}");
        columns += actual.len();
        widest = widest.max(actual.len());
        for (row, col) in actual.iter().zip(expected) {
            assert_eq!(row[0], col["name"], "{name}");
            assert_eq!(row[1], col["sqlite_type"], "{name}");
            assert_eq!(row[3], col["pk_position"], "pk {name}");
            assert_eq!(
                row[2] == 1 || row[3].as_i64().unwrap() > 0,
                !col["nullable"].as_bool().unwrap(),
                "nullable {name}.{}",
                col["name"]
            );
        }
        let fks = rows(
            &mut c,
            &format!(
                "SELECT json_array(id,seq,\"table\",\"from\",\"to\",on_delete) AS value FROM pragma_foreign_key_list('{name}') ORDER BY id,seq"
            ),
        );
        let mut actual = BTreeMap::<i64, (String, Vec<String>, Vec<String>, String)>::new();
        for r in fks {
            let k = r[0].as_i64().unwrap();
            let v = actual.entry(k).or_insert_with(|| {
                (
                    r[2].as_str().unwrap().into(),
                    vec![],
                    vec![],
                    r[5].as_str().unwrap().into(),
                )
            });
            v.1.push(r[3].as_str().unwrap().into());
            v.2.push(r[4].as_str().unwrap().into());
        }
        let mut expected = BTreeMap::<i64, (String, Vec<String>, Vec<String>, String)>::new();
        if let Some(fks) = t["fks"].as_array() {
            for r in fks {
                let v = expected
                    .entry(r["id"].as_i64().unwrap())
                    .or_insert_with(|| {
                        (
                            r["target"].as_str().unwrap().into(),
                            vec![],
                            vec![],
                            r["on_delete"].as_str().unwrap().into(),
                        )
                    });
                v.1.push(r["from"].as_str().unwrap().into());
                v.2.push(r["to"].as_str().unwrap().into());
            }
        } else {
            for (i, r) in t["foreign_keys"].as_array().unwrap().iter().enumerate() {
                expected.insert(
                    i as i64,
                    (
                        r["target"].as_str().unwrap().into(),
                        r["columns"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|c| c.as_str().unwrap().into())
                            .collect(),
                        r["target_columns"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|c| c.as_str().unwrap().into())
                            .collect(),
                        r["on_delete"].as_str().unwrap().into(),
                    ),
                );
            }
        }
        assert_eq!(
            actual.into_values().collect::<BTreeSet<_>>(),
            expected.into_values().collect(),
            "foreign keys {name}"
        );
        if t["objects"].as_array().unwrap().is_empty() {
            let indexes = rows(
                &mut c,
                &format!(
                    "SELECT json_array(i.name,i.\"unique\",i.partial,x.seqno,x.name,x.desc) AS value FROM pragma_index_list('{name}') i JOIN pragma_index_xinfo(i.name) x WHERE x.key=1 ORDER BY i.name,x.seqno"
                ),
            );
            let mut actual = BTreeMap::<String, (bool, bool, Vec<(Option<String>, bool)>)>::new();
            for r in indexes {
                let v = actual
                    .entry(r[0].as_str().unwrap().into())
                    .or_insert_with(|| (r[1] == 1, r[2] == 1, vec![]));
                v.2.push((r[4].as_str().map(str::to_owned), r[5] == 1));
            }
            for index in t["indexes"].as_array().unwrap() {
                let expected = index["columns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| {
                        let s = c.as_str().unwrap();
                        let expression = s.starts_with('(');
                        (
                            if expression {
                                None
                            } else {
                                Some(s.trim_end_matches(" DESC").to_string())
                            },
                            s.ends_with(" DESC"),
                        )
                    })
                    .collect::<Vec<_>>();
                let matching = actual
                    .iter()
                    .filter(|(_, v)| {
                        v.0 == index["unique"].as_bool().unwrap()
                            && v.1 == !index["predicate"].is_null()
                            && v.2 == expected
                    })
                    .collect::<Vec<_>>();
                assert_eq!(matching.len(), 1, "index {name}: {index}");
                let sql = rows(
                    &mut c,
                    &format!(
                        "SELECT json_array(sql) AS value FROM sqlite_master WHERE name=CAST(X'{}' AS TEXT)",
                        hex(matching[0].0.as_bytes())
                    ),
                );
                let sql = sql[0][0].as_str().unwrap();
                if let Some(predicate) = index["predicate"].as_str() {
                    assert_eq!(sql.split_once(" WHERE ").unwrap().1.trim(), predicate);
                }
                if expected.iter().any(|(n, _)| n.is_none()) {
                    assert!(sql.contains("(received_at+total_duration_ms)"));
                }
            }
        }
    }
    assert_eq!((columns, widest), (489, 28));
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(count(*)) AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'"
        ),
        vec![json!([56])]
    );
    db.runtime().close_and_drain().await;
}

fn insert(table: &str, row: Value) -> String {
    let m = target();
    let columns = m["tables"][table]["columns"].as_array().unwrap();
    let values = columns
        .iter()
        .map(|col| {
            let n = col["name"].as_str().unwrap();
            let v = &row[n];
            match v {
                Value::Null => "NULL".into(),
                Value::Bool(b) => {
                    if *b {
                        "1".into()
                    } else {
                        "0".into()
                    }
                }
                _ if col["sqlite_type"] == "INTEGER" => v
                    .as_i64()
                    .unwrap_or_else(|| v.as_str().unwrap().parse::<i64>().unwrap())
                    .to_string(),
                _ => format!("CAST(X'{}' AS TEXT)", hex(v.as_str().unwrap().as_bytes())),
            }
        })
        .collect::<Vec<_>>();
    format!(
        "INSERT INTO {table}({}) VALUES({})",
        columns
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect::<Vec<_>>()
            .join(","),
        values.join(",")
    )
}
pub(super) fn request_rows(record_id: i64) -> (Value, Value) {
    use cyder_domain::request_evidence::v22::{TerminalRecordInputV22, TerminalRecordV22};
    let input:TerminalRecordInputV22=serde_json::from_value(json!({
        "record":{"record_id":record_id.to_string(),"request_id":format!("00000000-0000-0000-0000-{record_id:012}"),"user_id":"156124233170944","api_key_id":"50","api_key_credential_id":"52","model_id":"10","model_version_id":"11","provider_id":"1","provider_version_id":"2","operation":"CONVERSATION","downstream_protocol":"OPENAI","status":"ERROR","visibility":"not_visible","error_code":"invalid_request_error","upstream_outcome":"NOT_DISPATCHED","actual_response_mode":"NOT_FORMED","received_at":1000,"persisted_at":1010,"total_duration_ms":10},
        "data":{"request_record_id":record_id.to_string(),"record_format_version":22,"pricing_amount_picos":"0","cost_amount_picos":"0","wallet_amount_picos":"0","pricing_usd_amount_picos":"0","cost_usd_amount_picos":"0","wallet_usd_amount_picos":"0","pricing_status":"NOT_BILLABLE","cost_status":"NOT_BILLABLE","wallet_settlement_status":"NOT_REQUIRED","has_pricing_adjustment":false,"primary_pricing_issue_flags":0,"detail_json":{"terminal_stage":"PRE_DISPATCH"},"billing_json":{}},"tool":null,"artifacts":[]
    })).unwrap();
    let valid = TerminalRecordV22::try_new(input.clone()).unwrap();
    let mut data = serde_json::to_value(&input.data).unwrap();
    data["detail_json"] = Value::String(valid.detail_json());
    data["billing_json"] = Value::String(valid.billing_json());
    (serde_json::to_value(input.record).unwrap(), data)
}
fn request(record_id: i64) -> (String, String) {
    let (root, data) = request_rows(record_id);
    (
        insert("request_record", root),
        insert("request_record_data", data),
    )
}
fn reject(c: &mut SqliteConnection, sql: &str) {
    assert!(
        c.batch_execute(sql).is_err(),
        "unexpected acceptance: {sql}"
    );
}

#[tokio::test]
async fn sqlite29_request_pair_is_deferred_and_exact_integer_null_enum_json_constraints_reject_bad_rows()
 {
    let db = valid_source28("phase2-sqlite29-scalars.sqlite").await;
    let mut c = connect(&db);
    phase2::migrate_sqlite(&mut c, AT, phase2::FailurePoint::None).unwrap();
    let original = target_fingerprints(&mut c);
    let (root, data) = request(9001);
    assert!(
        c.transaction::<(), diesel::result::Error, _>(|c| c.batch_execute(&root))
            .is_err()
    );
    // SQLite leaves a failed deferred-FK COMMIT open; explicitly roll it back
    // before trying the independent child-only case on this connection.
    if diesel::connection::AnsiTransactionManager::transaction_manager_status_mut(&mut c)
        .transaction_depth()
        .unwrap()
        .is_some()
    {
        diesel::connection::AnsiTransactionManager::rollback_transaction(&mut c).unwrap();
    }
    reject(&mut c, &data); // child without root is rejected immediately
    for (bad_root, bad_data) in [
        (
            root.replace("156124233170944", "156124233170945"),
            data.clone(),
        ),
        (root.replace(",10,11,1,2,", ",20,11,1,2,"), data.clone()),
        (
            root.replace(",1000,1010,10)", ",1.5,1010,10)"),
            data.clone(),
        ),
        (
            root.replace(&hex(b"CONVERSATION"), &hex(b"RETRY")),
            data.clone(),
        ),
        (root.clone(), data.replace(",22,", ",21,")),
        (root.clone(), data.replace(",22,", ",22.5,")),
    ] {
        assert!(
            bad_root != root || bad_data != data,
            "fault must change an actual inserted value"
        );
        assert!(
            c.transaction::<(), diesel::result::Error, _>(|c| {
                c.batch_execute(&bad_root)?;
                c.batch_execute(&bad_data)
            })
            .is_err(),
            "bad insert was accepted"
        );
    }
    let (_, base_data) = request_rows(9001);
    for (field, value) in [
        ("detail_json", json!("[]")),
        ("detail_json", json!("{")),
        ("billing_json", json!("null")),
        ("has_pricing_adjustment", json!("2")),
        ("primary_pricing_issue_flags", json!(4)),
        ("known_input_tokens", json!("-1")),
        ("pricing_amount_picos", Value::Null),
        ("wallet_amount_picos", Value::Null),
        ("pricing_currency_code", json!("EUR")),
    ] {
        let mut row = base_data.clone();
        row[field] = value;
        let bad_data = insert("request_record_data", row);
        assert!(
            c.transaction::<(), diesel::result::Error, _>(|c| {
                c.batch_execute(&root)?;
                c.batch_execute(&bad_data)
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
        "UPDATE credit_account SET available_amount_picos=1.5 WHERE user_id=156124233170944",
        "UPDATE credit_account SET consumed_amount_picos=-1 WHERE user_id=156124233170944",
        "UPDATE credit_account SET unknown_exposure_count=9223372036854775808 WHERE user_id=156124233170944",
        "UPDATE credit_replenishment_plan SET enabled=2 WHERE user_id=156124233170944",
        "UPDATE credit_replenishment_plan SET next_scheduled_at=5 WHERE user_id=156124233170944",
        "UPDATE system_setting SET value_json='1' WHERE setting_key='fx.automatic_enabled'",
        "INSERT INTO system_setting VALUES('arbitrary.key','true',1,0,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'CNY','USD',1,7,'MANUAL',NULL,NULL,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',1.5,1,'MANUAL',NULL,NULL,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',7,0,'MANUAL',NULL,NULL,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',7,1,'PRESET',NULL,NULL,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',7,1,'ECB','2030-99-99',NULL,1000)",
        "INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',7,1,'MANUAL','2030-03-17',NULL,1000)",
        "INSERT INTO rate_card SELECT 9991,'reject-eur','Reject EUR',NULL,billing_scene,'EUR',0,NULL,1000,1000 FROM rate_card WHERE id=400",
        "INSERT INTO rate_card_version SELECT 9991,rate_card_id,effective_from+1,4,pricing_payload,schedule_id,canonical_sha256,NULL,NULL,created_at FROM rate_card_version WHERE id=401",
    ] {
        reject(&mut c, sql);
    }
    let sql =
        "UPDATE credit_account SET revision=9223372036854775807 WHERE user_id=156124233170944";
    let result = c.transaction::<(), diesel::result::Error, _>(|c| {
        c.batch_execute(sql)?;
        reject(
            c,
            "UPDATE credit_account SET revision=revision+1 WHERE user_id=156124233170944",
        );
        Err(diesel::result::Error::RollbackTransaction)
    });
    assert!(result.is_err());
    // New requests stay after failed writes, and source configuration still matches.
    let actual = target_fingerprints(&mut c);
    for (table, rows) in original {
        if !["request_record", "request_record_data"].contains(&table.as_str()) {
            assert_eq!(actual[&table], rows, "{table}");
        }
    }
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite29_facts_are_immutable_ledger_sources_owned_and_artifact_changes_are_limited() {
    let db = valid_source28("phase2-sqlite29-immutability.sqlite").await;
    let mut c = connect(&db);
    phase2::migrate_sqlite(&mut c, AT, phase2::FailurePoint::None).unwrap();
    let (root, data) = request(9001);
    c.transaction::<(), diesel::result::Error, _>(|c| {
        c.batch_execute(&root)?;
        c.batch_execute(&data)
    })
    .unwrap();
    c.batch_execute("INSERT INTO fx_rate_fact VALUES(9991,'USD','CNY',7,1,'MANUAL',NULL,NULL,1000); INSERT INTO fx_rate_fact VALUES(9992,'USD','CNY',7,1,'MANUAL',NULL,NULL,1001)").unwrap();
    let (without_provider, data2) = request(9002);
    let root2 = without_provider.replace(",10,11,1,2,", ",NULL,NULL,NULL,NULL,");
    assert_ne!(root2, without_provider);
    c.transaction::<(), diesel::result::Error, _>(|c| {
        c.batch_execute(&root2)?;
        c.batch_execute(&data2)
    })
    .unwrap();
    // Both referenced rows exist, so only the selected-Provider contract can
    // reject a tool on a request with no selected Provider.
    assert!(c.batch_execute("INSERT INTO request_record_tool VALUES(9002,21,NULL,NULL,NULL,'NOT_BILLABLE','UNRATED','NOT_BILLABLE','UNRATED','NOT_REQUIRED','NOT_REQUIRED',1)").unwrap_err().to_string().contains("tool provider mismatch"));
    // These rows probe SQL ownership/protection only; complete tool/JSON and
    // monetary reconciliation are the later Writer transaction's contract.
    c.batch_execute("INSERT INTO request_record_tool VALUES(9001,21,NULL,NULL,NULL,'NOT_BILLABLE','UNRATED','NOT_BILLABLE','UNRATED','NOT_REQUIRED','NOT_REQUIRED',1); INSERT INTO credit_adjustment_receipt VALUES('00000000-0000-0000-0000-000000000123',156124233170944,'ADD',1,1,10,'reason',1000)").unwrap();
    let bad = "INSERT INTO credit_transaction VALUES(9993,156124233170945,'MANUAL_ADD',1,'00000000-0000-0000-0000-000000000123',NULL,NULL,1000)";
    assert!(
        c.batch_execute(bad)
            .unwrap_err()
            .to_string()
            .contains("source owner mismatch")
    );
    c.batch_execute("INSERT INTO credit_transaction VALUES(9993,156124233170944,'MANUAL_ADD',1,'00000000-0000-0000-0000-000000000123',NULL,NULL,1000); INSERT INTO credit_replenishment_cycle VALUES(9994,156124233170944,713,'DAILY:2030-03-17',0,'SCHEDULED',1000)").unwrap();
    reject(
        &mut c,
        "INSERT INTO credit_transaction VALUES(9995,156124233170944,'MANUAL_ADD',1,'00000000-0000-0000-0000-000000000123',NULL,NULL,1001)",
    );
    reject(
        &mut c,
        "INSERT INTO credit_replenishment_cycle VALUES(9995,156124233170944,713,'DAILY:2030-03-17',0,'SCHEDULED',1000)",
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
        let field = target()["tables"][table]["columns"][0]["name"]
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
    reject(
        &mut c,
        "UPDATE credit_replenishment_plan SET user_id=999 WHERE user_id=156124233170944",
    );
    let artifact = format!(
        "INSERT INTO request_artifact VALUES(9001,'DOWNSTREAM_REQUEST','LOCAL','PRESENT',1000,1000,NULL,NULL,'JSON','IDENTITY',1,1,'{}','{}')",
        "a".repeat(64),
        "b".repeat(64)
    );
    c.batch_execute(&artifact).unwrap();
    c.batch_execute("UPDATE request_artifact SET object_state='MISSING',object_state_updated_at=1100 WHERE request_record_id=9001").unwrap();
    reject(
        &mut c,
        "UPDATE request_artifact SET content_sha256=lower(hex(zeroblob(32))) WHERE request_record_id=9001",
    );
    reject(
        &mut c,
        "UPDATE request_artifact SET object_state_updated_at=1200 WHERE request_record_id=9001",
    );
    reject(
        &mut c,
        "UPDATE request_artifact SET object_state='PRESENT',object_state_updated_at=1050 WHERE request_record_id=9001",
    );
    c.batch_execute("UPDATE request_artifact SET object_state='PRESENT',object_state_updated_at=1200 WHERE request_record_id=9001").unwrap();
    phase2::validate_target_sqlite(&mut c).unwrap();
    db.runtime().close_and_drain().await;
}
