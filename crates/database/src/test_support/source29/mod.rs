//! Frozen, synthetic step-29 migration source. Never follows production Current.
//!
//! Schema initialization uses the registered historical chain and frozen phase-one/phase-two
//! conversion. The snapshot restores data only, inside a test-owned temporary DB.
use super::TestDatabase;
use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection, connection::SimpleConnection,
    sql_types::Text,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub mod postgres;

pub const VERSION: &str = "20261020120000";
pub const SCHEMA_MANIFEST: &str = include_str!("schema-manifest.json");
pub const SQLITE_CATALOG: &str = include_str!("sqlite-catalog.json");
pub const POSTGRES_CATALOG: &str = include_str!("postgres-catalog.json");
const DATA: &str = include_str!("data.json");
const AT: i64 = 1_800_000_000_000;

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

pub fn rows(db: &TestDatabase, statement: &str) -> Vec<String> {
    assert!(
        db.inner._temp_dir.is_some(),
        "Source29 requires a temporary DB"
    );
    diesel::sql_query(statement)
        .load::<TextRow>(&mut SqliteConnection::establish(db.database_url()).unwrap())
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}

/// A real empty Source29, independent of any future production schema switch.
pub async fn empty_sqlite(file_name: &str) -> TestDatabase {
    let db = TestDatabase::new_sqlite_facts_only27(file_name).await;
    db.apply_phase1_sqlite_for_test(AT, crate::Phase1MigrationFailure::None)
        .unwrap();
    super::phase2_preparation::migrate_sqlite(
        &mut SqliteConnection::establish(db.database_url()).unwrap(),
        AT,
        super::phase2_preparation::FailurePoint::None,
    )
    .unwrap();
    assert_boundary(&db);
    db
}

pub fn assert_boundary(db: &TestDatabase) {
    let versions = rows(
        db,
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    );
    assert_eq!(versions.len(), 29);
    assert_eq!(versions.last().unwrap(), VERSION);
    assert!(
        !super::phase2_preparation::migrate_sqlite(
            &mut SqliteConnection::establish(db.database_url()).unwrap(),
            AT,
            super::phase2_preparation::FailurePoint::None,
        )
        .unwrap()
        .applied
    );
}

/// Restores only reviewed, synthetic rows. This is not a product import API.
pub async fn nonempty_sqlite(file_name: &str) -> TestDatabase {
    let db = empty_sqlite(file_name).await;
    let mut connection = SqliteConnection::establish(db.database_url()).unwrap();
    connection.batch_execute("PRAGMA foreign_keys=ON").unwrap();
    let catalog: Vec<Value> = serde_json::from_str(SQLITE_CATALOG).unwrap();
    let data: BTreeMap<String, Value> = serde_json::from_str(DATA).unwrap();
    connection
        .immediate_transaction::<_, diesel::result::Error, _>(|tx| {
            // Immutable/publication triggers protect application writes. Fixture
            // restore disables only their test-local copies and restores the exact
            // definitions before checking every FK and committing. DDL rolls back
            // with the data on any error; foreign_keys is never disabled.
            tx.batch_execute("PRAGMA defer_foreign_keys=ON")?;
            for object in catalog.iter().filter(|o| o["type"] == "trigger") {
                tx.batch_execute(&format!(
                    "DROP TRIGGER {}",
                    quote_ident(object["name"].as_str().unwrap())
                ))?;
            }
            for name in data.keys() {
                tx.batch_execute(&format!("DELETE FROM {}", quote_ident(name)))?;
            }
            for (name, table) in &data {
                let columns = table["columns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| quote_ident(v.as_str().unwrap()))
                    .collect::<Vec<_>>()
                    .join(",");
                for row in table["rows"].as_array().unwrap() {
                    let values = row
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(sql_value)
                        .collect::<Vec<_>>()
                        .join(",");
                    tx.batch_execute(&format!(
                        "INSERT INTO {}({columns}) VALUES({values})",
                        quote_ident(name)
                    ))?;
                }
            }
            for object in catalog.iter().filter(|o| o["type"] == "trigger") {
                tx.batch_execute(object["sql"].as_str().unwrap())?;
            }
            let violations = diesel::sql_query(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_check",
            )
            .get_result::<TextRow>(tx)?;
            assert_eq!(
                violations.value, "0",
                "frozen Source29 has invalid references"
            );
            Ok(())
        })
        .unwrap();
    assert_boundary(&db);
    db
}

fn quote_ident(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}
fn sql_value(value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Number(n) => {
            assert!(n.is_i64());
            n.to_string()
        }
        Value::String(s) => format!("'{}'", s.replace('\'', "''")),
        Value::Object(blob) => {
            let hex = blob["hex"].as_str().unwrap();
            assert!(hex.len().is_multiple_of(2) && hex.bytes().all(|b| b.is_ascii_hexdigit()));
            format!("X'{hex}'")
        }
        _ => panic!("unsupported frozen SQL value"),
    }
}

/// Evidence contains counts/column names/digests, never fixture credentials or payloads.
pub fn fingerprints(db: &TestDatabase) -> BTreeMap<String, Value> {
    let manifest: Value = serde_json::from_str(SCHEMA_MANIFEST).unwrap();
    manifest["tables"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, table)| {
            let columns = table["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["name"].as_str().unwrap())
                .collect::<Vec<_>>();
            let values = columns
                .iter()
                .map(|c| format!("quote({})", quote_ident(c)))
                .collect::<Vec<_>>()
                .join(",");
            let records = rows(
                db,
                &format!(
                    "SELECT json_array({values}) AS value FROM {} ORDER BY value",
                    quote_ident(name)
                ),
            );
            let digest = format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&records).unwrap())
            );
            (
                name.clone(),
                json!({"columns":columns,"rows":records.len(),"sha256":digest}),
            )
        })
        .collect()
}
