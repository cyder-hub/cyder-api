//! Frozen R10.1 inputs. These files must never be regenerated from current DDL
//! or current writers: later migrations must preserve this independent input.

use std::{collections::BTreeMap, path::PathBuf};

use cyder_database::{
    DatabaseIoConfig, TestDatabase, request_record::RequestRecordRepository,
    startup::StartupDatabaseConnection,
};
use cyder_domain::{
    channel::{ChannelConfig, ChannelType},
    request_evidence::history::channel_v15::DiagnosticTimelineV2,
};
use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection, connection::SimpleConnection,
    sql_types::Text,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/r103_upgrade")
}

fn file(name: &str) -> String {
    std::fs::read_to_string(root().join(name)).unwrap()
}

fn manifest() -> Value {
    serde_json::from_str(&file("manifest.json")).unwrap()
}

#[test]
fn frozen_r101_files_and_financial_terminal_golden_digests_are_independent() {
    assert_eq!(
        format!("{:x}", Sha256::digest(file("manifest.json").as_bytes())),
        "bded1aab6982632799ae496891218f57ef57afc0529dabfe4705a4b1a4a8f852"
    );
    let manifest = manifest();
    for (name, digest) in manifest["files"].as_object().unwrap() {
        let bytes = std::fs::read(root().join(name)).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(bytes)),
            digest.as_str().unwrap(),
            "{name}"
        );
    }
    for name in ["success", "failure", "cancelled"] {
        let golden: Value = serde_json::from_str(&file(&format!("{name}_v15.json"))).unwrap();
        assert_eq!(
            golden["request_record"]["request_id"],
            manifest["cases"][name]["request_id"]
        );
        assert_eq!(golden["schema_version"], 15);
        assert_eq!(golden["cost_fact"]["schema_version"], 3);
        assert_eq!(golden["rating_context"]["schema_version"], 2);
        assert_eq!(
            golden["cost_fact"]["input_fingerprint"],
            manifest["cases"][name]["rating_fingerprint"]
        );
        let amount = if name == "cancelled" {
            &golden["cost_fact"]["known_subtotal"]["amount_picos"]
        } else {
            &golden["cost_fact"]["calculated"]["amount_picos"]
        };
        assert_eq!(amount, &Value::from(21));
        assert_eq!(
            golden["usd_initial_capture"]["valuation"]["usd_amount_picos"],
            21
        );
        assert_eq!(golden["credit_settlement"]["converted_amount_picos"], 21);
        assert_eq!(golden["credit_transaction"]["amount_picos"], -21);
        assert_eq!(
            golden["artifact_initial_manifests"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        let timeline = DiagnosticTimelineV2::decode(
            2,
            golden["diagnostic_timeline_payload"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(
            timeline.digest().to_hex(),
            manifest["cases"][name]["timeline_digest"].as_str().unwrap()
        );
        assert!(timeline.events().len() >= 32);
    }
}

#[test]
fn all_eight_frozen_v1_provider_configurations_decode_without_new_policy_fields() {
    let configs: Vec<Value> = serde_json::from_str(&file("channel_configs_v1.json")).unwrap();
    assert_eq!(configs.len(), 8);
    for item in configs {
        let channel: ChannelType = serde_json::from_value(item["channel_type"].clone()).unwrap();
        let json = item["config_json"].as_str().unwrap();
        assert!(!json.contains("generation_api_policy"));
        let config = ChannelConfig::from_json(channel, 1, json).unwrap();
        assert_eq!(config.channel_type(), channel);
        assert_eq!(
            serde_json::to_value(config.generation_api_policy().default_api()).unwrap(),
            item["default_api"]
        );
        assert!(config.generation_api_policy().disabled_apis().is_empty());
        assert!(config.resolved_api_root().is_ok());
    }
}

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

fn preserved_rows(
    connection: &mut SqliteConnection,
    layout: &Value,
) -> BTreeMap<String, Vec<String>> {
    layout["tables"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(table, entry)| {
            let columns = entry["columns"]
                .as_object()
                .unwrap()
                .keys()
                .map(|column| format!("\"{column}\""))
                .collect::<Vec<_>>();
            let expression = columns
                .iter()
                .map(|column| format!("quote({column})"))
                .collect::<Vec<_>>()
                .join(" || ',' || ");
            let sql = format!(
                "SELECT {expression} AS value FROM \"{table}\" ORDER BY {}",
                columns.join(",")
            );
            let rows = diesel::sql_query(sql)
                .load::<TextRow>(connection)
                .unwrap()
                .into_iter()
                .map(|row| row.value)
                .collect();
            (table.clone(), rows)
        })
        .collect()
}

#[tokio::test]
async fn frozen_r101_success_failure_cancelled_graphs_survive_startup_restart_and_readers() {
    let layout: Value = serde_json::from_str(&file("r101_layout.json")).unwrap();
    let manifest = manifest();
    for name in ["success", "failure", "cancelled"] {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary
            .path()
            .join("frozen-r101.sqlite")
            .to_string_lossy()
            .into_owned();
        let mut connection = SqliteConnection::establish(&path).unwrap();
        connection.batch_execute("PRAGMA foreign_keys=ON;").unwrap();
        connection.batch_execute(&file("sqlite_r101.sql")).unwrap();
        connection.batch_execute("CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP); INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000');").unwrap();
        connection
            .batch_execute(&file(&format!("sqlite_{name}.sql")))
            .unwrap();
        let before = preserved_rows(&mut connection, &layout);
        for (table, expected) in manifest["cases"][name]["row_counts"].as_object().unwrap() {
            assert_eq!(
                before[table].len() as u64,
                expected.as_u64().unwrap(),
                "{name}/{table}"
            );
        }
        let database = TestDatabase::from_existing_sqlite(
            temporary,
            path.clone(),
            4,
            DatabaseIoConfig::default(),
        )
        .await;
        let record = RequestRecordRepository::get_by_request_id(
            database.runtime().as_ref(),
            manifest["cases"][name]["request_id"].as_str().unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(record.evidence_schema_version, 15);
        assert_eq!(
            serde_json::to_value(record.status).unwrap(),
            manifest["cases"][name]["status"]
        );
        assert_eq!(
            record
                .target
                .unwrap()
                .channel_api
                .unwrap()
                .identity
                .rules_version()
                .0,
            1
        );
        assert_eq!(
            before,
            preserved_rows(&mut connection, &layout),
            "{name}: startup must preserve all old columns, hashes and amounts"
        );
        // Exercise another real startup on the same retained database.
        let restarted =
            StartupDatabaseConnection::establish(&path, std::time::Duration::from_secs(5)).unwrap();
        drop(restarted);
        assert_eq!(
            before,
            preserved_rows(&mut connection, &layout),
            "{name}: restart"
        );
        database.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn frozen_r101_cost_projection_and_child_measure_survive_channel_constraint_expansion() {
    let layout: Value = serde_json::from_str(&file("r101_layout.json")).unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary
        .path()
        .join("frozen-r101-projection.sqlite")
        .to_string_lossy()
        .into_owned();
    let mut connection = SqliteConnection::establish(&path).unwrap();
    connection.batch_execute("PRAGMA foreign_keys=ON;").unwrap();
    connection.batch_execute(&file("sqlite_r101.sql")).unwrap();
    connection.batch_execute("CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP); INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000');").unwrap();
    connection
        .batch_execute(&file("sqlite_success.sql"))
        .unwrap();
    connection.batch_execute("INSERT INTO cost_analysis_request_projection(request_record_id,projection_epoch,source_presence_mask,source_fingerprint,source_changed_at,projected_at,cost_event_at,api_key_id,provider_id,model_id,requested_model_namespace,requested_model_variant,downstream_protocol,upstream_protocol,request_status,upstream_dispatched,rating_status,local_currency_code,channel_type,api_id) SELECT record_id,1,3,zeroblob(32),1,1,1,api_key_id,provider_id,model_id,'PHYSICAL','BASE','OPENAI','OPENAI','SUCCESS',1,'RATED','USD','OPENAI','chat_completions' FROM request_record; INSERT INTO cost_analysis_measure_projection(request_record_id,token_uncached_input_quantity,token_uncached_input_source,token_output_quantity,token_output_source,calculated_amount_picos,detail_schema_version,detail_sha256,detail_payload) SELECT record_id,1,1,2,1,3,1,zeroblob(32),'{}' FROM request_record;").unwrap();
    let before = preserved_rows(&mut connection, &layout);
    assert_eq!(before["cost_analysis_request_projection"].len(), 1);
    assert_eq!(before["cost_analysis_measure_projection"].len(), 1);
    let database =
        TestDatabase::from_existing_sqlite(temporary, path.clone(), 4, DatabaseIoConfig::default())
            .await;
    assert_eq!(before, preserved_rows(&mut connection, &layout));
    let _restarted =
        StartupDatabaseConnection::establish(&path, std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(before, preserved_rows(&mut connection, &layout));
    for channel in ["DEEPSEEK", "CLINEPASS"] {
        connection
            .batch_execute(&format!(
                "UPDATE cost_analysis_request_projection SET channel_type='{channel}';"
            ))
            .unwrap();
        assert_eq!(
            preserved_rows(&mut connection, &layout)["cost_analysis_measure_projection"],
            before["cost_analysis_measure_projection"]
        );
    }
    assert!(
        connection
            .batch_execute("UPDATE cost_analysis_request_projection SET channel_type='UNKNOWN';")
            .is_err()
    );
    assert!(
        connection
            .batch_execute("UPDATE cost_analysis_request_projection SET request_record_id=-1;")
            .is_err()
    );
    assert!(
        diesel::sql_query("PRAGMA foreign_key_check")
            .load::<TextRow>(&mut connection)
            .unwrap()
            .is_empty()
    );
    drop(database);
}
