//! Current29 financial facts and price configuration, independent of read DTOs.
//! Every selected column comes from the approved manifest. JSON arrays preserve
//! NULL and exact integer text; Artifact lifecycle has a separate runtime owner.

use cyder_database::{TestDatabase, runtime::DatabaseBackendKind};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection, sql_types::Text,
};
use serde_json::{Value, json};

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = Text)]
    value: String,
}

pub fn rows(database: &TestDatabase, sql: &str) -> Vec<String> {
    let rows = match database.backend() {
        DatabaseBackendKind::Sqlite => diesel::sql_query(sql)
            .load::<Row>(&mut SqliteConnection::establish(database.database_url()).unwrap())
            .unwrap(),
        DatabaseBackendKind::Postgres => diesel::sql_query(sql)
            .load::<Row>(&mut PgConnection::establish(database.database_url()).unwrap())
            .unwrap(),
    };
    rows.into_iter().map(|row| row.value).collect()
}

pub fn finance(database: &TestDatabase) -> Value {
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../crates/database/tests/fixtures/database_refactor_phase2/target-manifest.json"
    ))
    .unwrap();
    let mut snapshot = json!({});
    for table in [
        "request_record",
        "request_record_data",
        "request_record_tool",
        "credit_account",
        "credit_transaction",
        "credit_adjustment_receipt",
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "fx_rate_fact",
        "rate_card",
        "rate_card_version",
        "pricing_schedule",
        "pricing_schedule_version",
        "model_billing_profile_version",
        "model",
    ] {
        let columns = manifest["tables"][table]["columns"].as_array().unwrap();
        let expressions = columns
            .iter()
            .map(|column| {
                let name = column["name"].as_str().unwrap();
                let quoted = format!("\"{name}\"");
                match (database.backend(), column["sqlite_type"].as_str().unwrap()) {
                    (DatabaseBackendKind::Sqlite, "BLOB") => format!(
                        "CASE WHEN {quoted} IS NULL THEN NULL ELSE lower(hex({quoted})) END"
                    ),
                    (DatabaseBackendKind::Postgres, "BLOB") => format!("encode({quoted},'hex')"),
                    _ => quoted,
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        let mut keys = columns
            .iter()
            .filter_map(|column| {
                let position = column["pk_position"].as_u64().unwrap();
                (position > 0).then(|| (position, column["name"].as_str().unwrap()))
            })
            .collect::<Vec<_>>();
        keys.sort_by_key(|key| key.0);
        assert!(
            !keys.is_empty(),
            "snapshot requires a stable key for {table}"
        );
        let order = keys
            .iter()
            .map(|(_, name)| format!("\"{name}\""))
            .collect::<Vec<_>>()
            .join(",");
        let array = match database.backend() {
            DatabaseBackendKind::Sqlite => "json_array",
            DatabaseBackendKind::Postgres => "json_build_array",
        };
        snapshot[table] = json!(rows(
            database,
            &format!(
                "SELECT CAST({array}({expressions}) AS TEXT) AS value FROM \"{table}\" ORDER BY {order}"
            )
        ));
    }
    snapshot
}
