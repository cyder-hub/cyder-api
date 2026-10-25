//! Test-owned PostgreSQL17 Source29; never uses future Current or real databases.
use super::super::{TestDatabase, test_id_generator};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, connection::SimpleConnection,
    sql_types::Text,
};
use serde_json::Value;
use std::collections::BTreeMap;

pub const DATABASE: &str = "cyder_database_refactor_phase3_test";
const AT: i64 = 1_800_000_000_000;
pub fn validate_url(url: &str) -> Result<(), String> {
    let prefix = url
        .strip_suffix(&format!("/{DATABASE}"))
        .ok_or_else(|| "phase3 requires its dedicated named database".to_owned())?;
    TestDatabase::validate_phase1_postgres_url(&format!(
        "{prefix}/cyder_database_refactor_phase1_test"
    ))
}
pub async fn empty(url: &str) -> TestDatabase {
    validate_url(url).expect("phase3 fixture URL must be dedicated loopback");
    TestDatabase::reset_dedicated_postgres17_schema(url, DATABASE, "postgres");
    let mut c = PgConnection::establish(url).expect("phase3 PostgreSQL connection");
    crate::bootstrap::database_refactor_phase1::postgres::apply(
        &mut c,
        test_id_generator(),
        cyder_domain::credit::AccountCurrency::Usd,
        AT,
        crate::Phase1MigrationFailure::None,
    )
    .expect("frozen Source29 chain");
    super::super::phase2_preparation::migrate_postgres(
        &mut c,
        AT,
        super::super::phase2_preparation::FailurePoint::None,
    )
    .expect("frozen Source29 chain");
    drop(c);
    TestDatabase::from_existing_postgres(url).await
}
pub async fn nonempty(url: &str) -> TestDatabase {
    let db = empty(url).await;
    let mut c = PgConnection::establish(url).unwrap();
    let data: BTreeMap<String, Value> = serde_json::from_str(include_str!("data.json")).unwrap();
    let catalog: Value = serde_json::from_str(include_str!("postgres-catalog.json")).unwrap();
    c.transaction::<(), diesel::result::Error, _>(|c| {
        // Every FK is re-added VALIDATED before commit; no replication-role
        // bypass, disabled protection or NOT VALID constraint survives restore.
        for p in catalog["protections"].as_array().unwrap() {
            c.batch_execute(&format!(
                "DROP TRIGGER {} ON {}",
                ident(p["name"].as_str().unwrap()),
                ident(p["table_name"].as_str().unwrap())
            ))?;
        }
        for f in catalog["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["kind"] == "f")
        {
            c.batch_execute(&format!(
                "ALTER TABLE {} DROP CONSTRAINT {}",
                ident(f["table_name"].as_str().unwrap()),
                ident(f["name"].as_str().unwrap())
            ))?;
        }
        for name in data.keys() {
            c.batch_execute(&format!("DELETE FROM {}", ident(name)))?;
        }
        for (table, t) in &data {
            let columns = t["columns"].as_array().unwrap();
            let names = columns
                .iter()
                .map(|v| ident(v.as_str().unwrap()))
                .collect::<Vec<_>>()
                .join(",");
            for row in t["rows"].as_array().unwrap() {
                let values = row
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(columns)
                    .map(|(v, col)| {
                        let boolean = catalog["columns"].as_array().unwrap().iter().any(|r| {
                            r["table_name"] == table.as_str()
                                && r["column_name"] == *col
                                && r["data_type"] == "boolean"
                        });
                        literal(v, boolean)
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                c.batch_execute(&format!(
                    "INSERT INTO {}({names}) VALUES({values})",
                    ident(table)
                ))?;
            }
        }
        for f in catalog["constraints"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["kind"] == "f")
        {
            c.batch_execute(&format!(
                "ALTER TABLE {} ADD CONSTRAINT {} {}",
                ident(f["table_name"].as_str().unwrap()),
                ident(f["name"].as_str().unwrap()),
                f["definition"].as_str().unwrap()
            ))?;
        }
        for p in catalog["protections"].as_array().unwrap() {
            c.batch_execute(p["definition"].as_str().unwrap())?;
        }
        Ok(())
    })
    .expect("frozen synthetic PostgreSQL data restore with validated constraints");
    crate::bootstrap::database_refactor_phase2::postgres::validate_target(&mut c).unwrap();
    db
}
fn ident(s: &str) -> String {
    assert!(
        s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    );
    format!("\"{s}\"")
}
fn literal(v: &Value, boolean: bool) -> String {
    if v.is_null() {
        return "NULL".into();
    }
    if boolean {
        return match v.as_i64() {
            Some(0) => "FALSE".into(),
            Some(1) => "TRUE".into(),
            _ => panic!("invalid frozen boolean"),
        };
    }
    match v {
        Value::Number(n) => {
            assert!(n.is_i64());
            n.to_string()
        }
        Value::String(s) => format!("'{}'", s.replace('\'', "''")),
        Value::Object(blob) => {
            let hex = blob["hex"].as_str().unwrap();
            assert!(hex.len().is_multiple_of(2) && hex.bytes().all(|b| b.is_ascii_hexdigit()));
            format!("decode('{hex}','hex')")
        }
        _ => panic!("unsupported frozen value"),
    }
}
#[derive(QueryableByName)]
struct JsonRow {
    #[diesel(sql_type=Text)]
    value: String,
}
pub fn rows(c: &mut PgConnection, sql: &str) -> Vec<Value> {
    diesel::sql_query(sql)
        .load::<JsonRow>(c)
        .unwrap()
        .into_iter()
        .map(|r| serde_json::from_str(&r.value).unwrap())
        .collect()
}
pub fn fingerprints(c: &mut PgConnection) -> BTreeMap<String, Value> {
    use sha2::{Digest, Sha256};
    let m: Value = serde_json::from_str(include_str!("schema-manifest.json")).unwrap();
    m["tables"].as_object().unwrap().iter().map(|(n,t)|{
        let columns=t["columns"].as_array().unwrap().iter().map(|c|format!("quote_nullable({}::text)",ident(c["name"].as_str().unwrap()))).collect::<Vec<_>>().join(",");
        let r=rows(c,&format!("SELECT json_build_array({columns})::text AS value FROM {} ORDER BY value",ident(n)));
        (n.clone(),serde_json::json!({"rows":r.len(),"sha256":format!("{:x}",Sha256::digest(serde_json::to_vec(&r).unwrap()))}))
    }).collect()
}
pub fn catalog(c: &mut PgConnection) -> Value {
    crate::bootstrap::database_refactor_phase1::postgres::catalog_for_test(c).unwrap()
}
/// A fixture corruption/seed hook confined to the dedicated synthetic database.
pub fn mutate(c: &mut PgConnection, sql: &str) {
    let identity = rows(
        c,
        "SELECT json_build_array(current_database(),current_user,current_setting('server_version_num')::integer/10000)::text AS value",
    );
    assert_eq!(
        identity,
        vec![serde_json::json!([DATABASE, "postgres", 17])]
    );
    let original = catalog(c);
    c.transaction::<(), diesel::result::Error, _>(|c| {
        for p in original["protections"].as_array().unwrap() {
            c.batch_execute(&format!(
                "DROP TRIGGER {} ON {}",
                ident(p["name"].as_str().unwrap()),
                ident(p["table_name"].as_str().unwrap())
            ))?;
        }
        c.batch_execute(sql)?;
        for p in original["protections"].as_array().unwrap() {
            c.batch_execute(p["definition"].as_str().unwrap())?;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(catalog(c), original);
}
