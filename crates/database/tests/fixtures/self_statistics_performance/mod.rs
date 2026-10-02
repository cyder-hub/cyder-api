//! Fixed-scale fixtures shared by repository and production-router acceptance.
//! They always retain one million source requests and use the complete schema.

pub mod rebuild;
mod seed;
pub mod verify;

use std::sync::Arc;
use std::time::Duration;

use cyder_database::{
    TestDatabase,
    startup::StartupDatabaseConnection,
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
};
use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection, sql_types::Text,
};

pub const REQUESTS: i64 = 1_000_000;
pub const DAY_MS: i64 = 86_400_000;
pub const RECORD_BASE: i64 = 200_000;
pub const STEP_MS: i64 = 90 * DAY_MS / REQUESTS;
pub const PERF_DATABASE: &str = "cyder_pre1_self_statistics_performance_test";
#[allow(dead_code)]
pub const CAPACITY_DATABASE: &str = "cyder_pre1_self_statistics_capacity_test";
pub const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";

#[derive(Clone, Copy, Debug)]
pub enum Backend {
    Sqlite,
    Postgres,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Self::Sqlite => "sqlite",
            Self::Postgres => "postgres17",
        }
    }
    fn numbers(self, first: i64, last: i64) -> String {
        match self {
            Self::Sqlite => format!(
                "WITH RECURSIVE seq(n) AS (SELECT {first} UNION ALL SELECT n+1 FROM seq WHERE n<{last})"
            ),
            Self::Postgres => format!(
                "WITH seq(n) AS (SELECT generate_series(CAST({first} AS BIGINT),CAST({last} AS BIGINT)))"
            ),
        }
    }
    fn binary(self, value: &str) -> String {
        match self {
            Self::Sqlite => format!("CAST({value} AS BLOB)"),
            Self::Postgres => format!("convert_to({value},'UTF8')"),
        }
    }
    fn fingerprint(self) -> String {
        self.binary(match self {
            Self::Sqlite => "printf('%032d',n)",
            Self::Postgres => "lpad(CAST(n AS TEXT),32,'0')",
        })
    }
}

pub async fn current_database(backend: Backend, expected_pg_name: &str) -> TestDatabase {
    let database = match backend {
        Backend::Sqlite => TestDatabase::new_sqlite_default("pre1-million-current.sqlite").await,
        Backend::Postgres => {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL")
                .expect("explicit dedicated PostgreSQL URL");
            assert!(
                url.starts_with("postgres://postgres@127.0.0.1:")
                    || url.starts_with("postgresql://postgres@127.0.0.1:"),
                "capacity tests require an explicit loopback service owned by the task"
            );
            assert!(
                url.ends_with(&format!("/{expected_pg_name}")),
                "exact dedicated database name is required"
            );
            TestDatabase::reset_dedicated_postgres17_schema(&url, expected_pg_name, "postgres");
            TestDatabase::new_postgres(&url).await
        }
    };
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            Duration::from_secs(5),
            database.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    assert_eq!(database.statistics_schema_epoch(), 2);
    assert_eq!(
        scalar(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM __diesel_schema_migrations"
        ),
        "22"
    );
    database
}

pub async fn create_users(database: &TestDatabase, verifier: &str, now: i64) -> [i64; 2] {
    let now = now - 90 * DAY_MS - 1000;
    let mut ids = Vec::new();
    for (index, currency) in [AccountCurrency::Usd, AccountCurrency::Cny]
        .into_iter()
        .enumerate()
    {
        let user = UserAuthRepository::create_user(
            database,
            CreateAuthenticatedUserInput {
                username: format!("pre1_capacity_{index}"),
                nickname: format!("Capacity User {index}"),
                currency,
                opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
                password_verifier: verifier.into(),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now_ms: now,
                now_sec: now / 1000,
            },
        )
        .await
        .unwrap();
        ids.push(user.user_id);
    }
    ids.try_into().unwrap()
}

#[derive(Clone, Debug)]
pub struct Fixture {
    pub users: [i64; 2],
    pub as_of_ms: i64,
    pub history_start: i64,
}

pub async fn seed(
    database: &TestDatabase,
    backend: Backend,
    users: [i64; 2],
    as_of_ms: i64,
) -> Fixture {
    let fixture = Fixture {
        users,
        as_of_ms,
        history_start: as_of_ms - 90 * DAY_MS,
    };
    seed::resources(database, backend, &fixture).await;
    seed::requests(database, backend, &fixture).await;
    seed::projections(database, backend, &fixture).await;
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
        ),
        REQUESTS.to_string()
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(DISTINCT model_id) AS TEXT) AS value FROM request_execution_component WHERE component_role='PRIMARY'"
        ),
        "100"
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(DISTINCT user_id) AS TEXT) AS value FROM request_record"
        ),
        "2"
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(DISTINCT api_key_id) AS TEXT) AS value FROM request_record"
        ),
        "6"
    );
    println!(
        "{}",
        serde_json::json!({"backend":backend.name(),"schema_steps":22,"statistics_epoch":2,"requests":REQUESTS,"days":90,"users":2,"keys":6,"physical_models":100,"logical_models":6,"as_of_ms":as_of_ms,"seed_finished":true})
    );
    fixture
}

#[derive(QueryableByName)]
struct ValueRow {
    #[diesel(sql_type=Text)]
    value: String,
}

pub fn scalar(database: &TestDatabase, query: &str) -> String {
    let result = match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => diesel::sql_query(query)
            .get_result::<ValueRow>(
                &mut SqliteConnection::establish(database.database_url()).unwrap(),
            ),
        cyder_database::runtime::DatabaseBackendKind::Postgres => diesel::sql_query(query)
            .get_result::<ValueRow>(&mut PgConnection::establish(database.database_url()).unwrap()),
    };
    result.unwrap().value
}
