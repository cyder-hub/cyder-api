//! Bounded fixtures reuse the validated native/retained source constructors.
use cyder_database::{TestDatabase, terminal_v20::TerminalStoreV20};
pub mod benchmark;
pub mod driver;
pub mod native_benchmark;
pub mod observe;
pub mod resources;
mod seed;
pub mod verify;
pub use crate::source_fixture::baseline::accounting::snapshot::rows;
pub use seed::{populate, populate_pinned25, populate_with_template};
pub use seed::{terminal_dense32_diagnostic, terminal_diagnostic};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Dense,
    Sparse,
}

pub fn scalar(database: &TestDatabase, sql: &str) -> i64 {
    rows(
        database,
        &format!("SELECT CAST(value AS TEXT) AS value FROM ({sql}) scalar_value"),
    )[0]
    .parse()
    .unwrap()
}
pub fn ids(database: &TestDatabase) -> Vec<i64> {
    rows(database, "SELECT CAST(record_id AS TEXT) AS value FROM request_record ORDER BY received_at,record_id").into_iter().map(|id| id.parse().unwrap()).collect()
}

pub async fn fresh_database(sqlite: bool) -> TestDatabase {
    if sqlite {
        TestDatabase::new_sqlite_default("bounded.sqlite").await
    } else {
        let url = crate::source_fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
        TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
        TestDatabase::new_postgres(&url).await
    }
}

pub const NOW: i64 = 1_800_000_000_000;
pub const PG_DATABASE: &str = "cyder_pre1_operations_statistics_optimization_test";

pub async fn sqlite_source(name: &str) -> (TestDatabase, i64) {
    let database = TestDatabase::new_sqlite_default(name).await;
    source(database).await
}

pub async fn postgres_source() -> (TestDatabase, i64) {
    let url = crate::source_fixture::baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    source(TestDatabase::new_postgres(&url).await).await
}

async fn source(database: TestDatabase) -> (TestDatabase, i64) {
    let (database, input) = source_with_template(database).await;
    (database, input.record_id)
}

pub(super) async fn source_with_template(
    database: TestDatabase,
) -> (
    TestDatabase,
    cyder_database::terminal_v19::TerminalRequestInputV19,
) {
    source_with_template_boundary(database, false).await
}

async fn source_with_template_boundary(
    database: TestDatabase,
    pinned25: bool,
) -> (
    TestDatabase,
    cyder_database::terminal_v19::TerminalRequestInputV19,
) {
    let (_, sources) = crate::source_fixture::install_21(&database).await;
    if pinned25 {
        database
            .upgrade_to_notifications_boundary_for_test()
            .unwrap();
    } else {
        crate::source_fixture::start(&database).unwrap();
    }
    database.refresh_statistics_schema_boundary();
    database.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2)").await.unwrap();
    let mixed = sources.iter().find(|s| s.record_id == 1003).unwrap();
    let scheduled = sources.iter().find(|s| s.record_id == 1004).unwrap();
    let input =
        crate::source_fixture::transition::v19::mixed_input(&database, mixed, scheduled, 4200)
            .await;
    TerminalStoreV20::persist(
        &database,
        crate::source_fixture::native(input.clone(), &database),
    )
    .await
    .unwrap();
    (database, input)
}

pub fn facts(
    database: &TestDatabase,
) -> std::collections::BTreeMap<String, (Vec<String>, Vec<String>)> {
    crate::source_fixture::login::source_graph(database)
        .into_iter()
        .filter(|(table, _)| !table.starts_with("statistics_"))
        .collect()
}
