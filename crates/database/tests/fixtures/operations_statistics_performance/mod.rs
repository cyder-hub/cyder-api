//! Fixed 100,000-request operations fixtures; no size override is accepted.
mod realtime;
pub mod rebuild;
mod seed;
pub mod verify;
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

pub const DAY_MS: i64 = 86_400_000;
pub const RECORD_BASE: i64 = 200_000;
pub const PERF_DATABASE: &str = "cyder_pre1_operations_statistics_performance_test";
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
        Backend::Sqlite => {
            TestDatabase::new_sqlite_default("pre1-operations-capacity.sqlite").await
        }
        Backend::Postgres => {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL")
                .expect("explicit dedicated PostgreSQL URL");
            let address = url
                .strip_prefix("postgres://")
                .or_else(|| url.strip_prefix("postgresql://"))
                .expect("explicit PostgreSQL URI scheme");
            let (authority, name) = address.split_once('/').expect("explicit database path");
            let (credential, host) = authority.rsplit_once('@').expect("explicit test user");
            assert!(
                credential == "postgres" || credential.starts_with("postgres:"),
                "postgres fixture user is required"
            );
            let port = host
                .strip_prefix("127.0.0.1:")
                .and_then(|port| port.parse::<u16>().ok());
            assert!(
                port.is_some_and(|port| port > 0),
                "capacity tests require an explicit loopback service owned by the task"
            );
            assert_eq!(
                name, expected_pg_name,
                "exact dedicated database name without URI overrides is required"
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
    assert_eq!(database.statistics_schema_epoch(), 3);
    assert_eq!(
        scalar(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM __diesel_schema_migrations"
        ),
        "26"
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
                opening_balance: ManagerAmountMicros::try_new(50_000_000).unwrap(),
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

#[derive(Clone, Copy, Debug)]
pub enum Scale {
    HundredThousand,
}
impl Scale {
    pub fn requests(self) -> i64 {
        match self {
            Self::HundredThousand => 100_000,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Fixture {
    pub users: [i64; 2],
    pub as_of_ms: i64,
    pub history_start: i64,
    pub scale: Scale,
}
impl Fixture {
    pub fn requests(&self) -> i64 {
        self.scale.requests()
    }
    pub fn step_ms(&self) -> i64 {
        90 * DAY_MS / self.requests()
    }
}
pub async fn seed(database: &TestDatabase, backend: Backend, scale: Scale) -> Fixture {
    let now = chrono::DateTime::parse_from_rfc3339("2026-10-31T15:59:59.999Z")
        .unwrap()
        .timestamp_millis();
    seed_at(database, backend, scale, now, VERIFIER).await
}
pub async fn seed_at(
    database: &TestDatabase,
    backend: Backend,
    scale: Scale,
    now: i64,
    password_verifier: &str,
) -> Fixture {
    let users = create_users(database, password_verifier, now).await;
    let fixture = Fixture {
        users,
        as_of_ms: now,
        history_start: now - 90 * DAY_MS,
        scale,
    };
    seed::resources(database, backend, &fixture).await;
    seed::requests(database, backend, &fixture).await;
    seed::channels(database, backend, &fixture).await;
    database.execute_batch(format!("UPDATE provider SET deleted_at={} WHERE id=1008; UPDATE model SET deleted_at={} WHERE id=4098; UPDATE logical_model SET deleted_at={} WHERE id=60006; UPDATE api_key SET deleted_at={} WHERE id=8004; UPDATE api_key_credential SET revoked_at={},api_key_hash=NULL WHERE api_key_id=8004; ANALYZE;",now,now,now,now,now)).await.unwrap();
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
        ),
        fixture.requests().to_string()
    );
    for (column, expected) in [
        ("downstream_protocol", 4),
        ("operation", 6),
        ("status", 3),
        ("api_key_id", 6),
        ("user_id", 2),
    ] {
        assert_eq!(
            scalar(
                database,
                &format!(
                    "SELECT CAST(COUNT(DISTINCT {column}) AS TEXT) AS value FROM request_record"
                )
            ),
            expected.to_string()
        );
    }
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(DISTINCT provider_id) AS TEXT) AS value FROM request_execution_component"
        ),
        "10"
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(DISTINCT model_id) AS TEXT) AS value FROM request_execution_component WHERE component_role='PRIMARY'"
        ),
        "100"
    );
    println!(
        "{}",
        serde_json::json!({"backend":backend.name(),"requests":fixture.requests(),"days":90,"users":2,"keys":6,"providers":10,"physical_models":100,"logical_models":6,"protocols":4,"operations":6,"statuses":3,"response_modes":3,"schema_steps":26,"statistics_epoch":3,"seed_finished":true})
    );
    fixture
}

pub fn resource_summary(database: &TestDatabase, backend: Backend, fixture: &Fixture, stage: &str) {
    let version = scalar(
        database,
        match backend {
            Backend::Sqlite => "SELECT sqlite_version() AS value",
            Backend::Postgres => "SELECT version() AS value",
        },
    );
    let bytes = match backend {
        Backend::Sqlite => {
            std::fs::metadata(database.database_url()).unwrap().len()
                + std::fs::metadata(format!("{}-wal", database.database_url()))
                    .map_or(0, |v| v.len())
        }
        Backend::Postgres => scalar(
            database,
            "SELECT CAST(pg_database_size(current_database()) AS TEXT) AS value",
        )
        .parse()
        .unwrap(),
    };
    let mut rows = serde_json::Map::new();
    let mut total = 0u64;
    for table in [
        "statistics_operations_key",
        "statistics_operations_request",
        "statistics_operations_usage",
        "statistics_operations_quantity",
        "statistics_operations_quality",
        "statistics_operations_histogram",
        "statistics_operations_money",
        "statistics_operations_money_state",
    ] {
        let count: u64 = scalar(
            database,
            &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table}"),
        )
        .parse()
        .unwrap();
        total += count;
        rows.insert(table.into(), count.into());
    }
    println!(
        "{}",
        serde_json::json!({"backend":backend.name(),"requests":fixture.requests(),"stage":stage,"database_version":version,"available_cpu_threads":std::thread::available_parallelism().unwrap().get(),"cpu_model":std::fs::read_to_string("/proc/cpuinfo").unwrap().lines().find(|v|v.starts_with("model name")),"host_memory":std::fs::read_to_string("/proc/meminfo").unwrap().lines().find(|v|v.starts_with("MemTotal:")),"database_bytes":bytes,"projection_rows":rows,"projection_rows_per_source":total as f64/fixture.requests() as f64,"peak_rss_kib":rebuild::peak_rss(),"caller_budget_ms":3000,"source_page_bound":500,"shared_read_slots":2})
    );
}
