//! Explicit source-schema and existing-schema fixtures. Production startup
//! always advances to the current schema; historical fixtures deliberately do not.

mod inspection;
pub mod phase2_preparation;
pub mod phase2_source28_postgres;
pub mod phase2_terminal;
pub mod phase2_terminal_read;
pub mod phase3_preparation;
pub mod phase3_terminal;
pub mod phase3_terminal_read;
pub mod provider_go_command;
pub mod source28;
pub mod source29;
pub mod source30;
pub mod v24_migration;
pub mod v24_terminal;
pub mod v24_terminal_read;
pub use inspection::SqliteFixtureConnection;

use std::sync::{Arc, OnceLock};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use tempfile::TempDir;

use crate::{
    DatabaseIoConfig,
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
    startup::StartupDatabaseConnection,
};

const DEFAULT_TEST_DATABASE_POOL_SIZE: u32 = 5;

fn historical_statistics_boundary(runtime: &DatabaseRuntime, url: &str) {
    #[derive(QueryableByName)]
    struct Version {
        #[diesel(sql_type = diesel::sql_types::Nullable<Text>)]
        value: Option<String>,
    }
    let query = "SELECT MAX(version) AS value FROM __diesel_schema_migrations";
    let version = if url.starts_with("postgres") {
        diesel::sql_query(query).get_result::<Version>(&mut PgConnection::establish(url).unwrap())
    } else {
        diesel::sql_query(query)
            .get_result::<Version>(&mut SqliteConnection::establish(url).unwrap())
    };
    let version = version
        .expect("test fixture migration boundary should be readable")
        .value;
    let historical = match version.as_deref() {
        Some(v) if v >= crate::bootstrap::facts_only::VERSION => 0,
        Some(v) if v < crate::bootstrap::SELF_STATISTICS_VERSION => 1,
        Some(v) if v < crate::bootstrap::OPERATIONS_STATISTICS_VERSION => 2,
        _ => crate::statistics::STATISTICS_SCHEMA_EPOCH,
    };
    runtime.set_historical_statistics_fixture(historical);
    runtime.set_historical_summary_available(
        version
            .as_deref()
            .is_some_and(|v| v == crate::bootstrap::statistics_summary::VERSION),
    );
}

pub(crate) fn test_id_generator() -> &'static Arc<cyder_domain::id::IdGenerator> {
    static GENERATOR: OnceLock<Arc<cyder_domain::id::IdGenerator>> = OnceLock::new();
    GENERATOR.get_or_init(|| Arc::new(cyder_domain::id::IdGenerator::new(0)))
}

pub fn process_peak_resident_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

struct TestDatabaseInner {
    _temp_dir: Option<TempDir>,
    db_url: String,
    runtime: Arc<DatabaseRuntime>,
}

#[derive(Clone)]
pub struct TestDatabase {
    inner: Arc<TestDatabaseInner>,
}

#[derive(QueryableByName)]
struct PostgresIdentityRow {
    #[diesel(sql_type = Text)]
    database_name: String,
    #[diesel(sql_type = Text)]
    user_name: String,
    #[diesel(sql_type = Text)]
    server_version_num: String,
}

impl TestDatabase {
    pub fn upgrade_to_current_boundary_for_test(&self) -> Result<(), String> {
        match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut conn =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                conn.batch_execute("PRAGMA foreign_keys=ON")
                    .map_err(|e| e.to_string())?;
                crate::bootstrap::run_sqlite_migrations_with_generator_and_currency(
                    &mut conn,
                    self.runtime().id_generator(),
                    cyder_domain::credit::AccountCurrency::Usd,
                )
                .map_err(|e| e.to_string())
            }
            DatabaseBackendKind::Postgres => {
                if Self::validate_phase1_postgres_url(self.database_url()).is_err() {
                    phase2_source28_postgres::validate_url(self.database_url())?;
                }
                let mut conn =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                crate::bootstrap::run_postgres_migrations_with_generator_and_currency(
                    &mut conn,
                    self.runtime().id_generator(),
                    cyder_domain::credit::AccountCurrency::Usd,
                )
                .map_err(|e| e.to_string())
            }
        }
    }
    /// Frozen28 startup boundary for historical acceptance only.
    pub fn upgrade_to_phase1_boundary_for_test(&self) -> Result<(), String> {
        match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut conn =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                conn.batch_execute("PRAGMA foreign_keys=ON")
                    .map_err(|e| e.to_string())?;
                crate::bootstrap::database_refactor_phase1::sqlite::apply(
                    &mut conn,
                    self.runtime().id_generator(),
                    cyder_domain::credit::AccountCurrency::Usd,
                    chrono::Utc::now().timestamp_millis(),
                    crate::Phase1MigrationFailure::None,
                )
                .map(|_| ())
                .map_err(|e| e.to_string())
            }
            DatabaseBackendKind::Postgres => {
                Self::validate_phase1_postgres_url(self.database_url())?;
                let mut conn =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                crate::bootstrap::database_refactor_phase1::postgres::apply(
                    &mut conn,
                    self.runtime().id_generator(),
                    cyder_domain::credit::AccountCurrency::Usd,
                    chrono::Utc::now().timestamp_millis(),
                    crate::Phase1MigrationFailure::None,
                )
                .map(|_| ())
                .map_err(|e| e.to_string())
            }
        }
    }
    pub fn phase1_postgres_catalog_for_test(&self) -> Result<serde_json::Value, String> {
        Self::validate_phase1_postgres_url(self.database_url())?;
        let mut conn = PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
        crate::bootstrap::database_refactor_phase1::postgres::catalog_for_test(&mut conn)
            .map_err(|e| e.to_string())
    }
    pub fn apply_phase1_postgres_for_test(
        &self,
        now_ms: i64,
        fault: crate::Phase1MigrationFailure,
    ) -> Result<bool, String> {
        let expected_database = if Self::validate_phase1_postgres_url(self.database_url()).is_ok() {
            "cyder_database_refactor_phase1_test"
        } else {
            phase2_source28_postgres::validate_url(self.database_url())?;
            phase2_source28_postgres::DATABASE
        };
        let mut conn = PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
        let identity=diesel::sql_query("SELECT current_database()::text AS database_name,current_user::text AS user_name,current_setting('server_version_num')::text AS server_version_num").get_result::<PostgresIdentityRow>(&mut conn).map_err(|e|e.to_string())?;
        if identity.database_name != expected_database
            || identity.user_name != "postgres"
            || identity
                .server_version_num
                .parse::<u32>()
                .map_err(|e| e.to_string())?
                / 10000
                != 17
        {
            return Err("phase1 fixture PostgreSQL identity mismatch".into());
        }
        crate::bootstrap::database_refactor_phase1::postgres::apply(
            &mut conn,
            self.runtime().id_generator(),
            cyder_domain::credit::AccountCurrency::Usd,
            now_ms,
            fault,
        )
        .map_err(|e| e.to_string())
    }

    pub async fn new_postgres_phase1_for_test(database_url: &str, now_ms: i64) -> Self {
        Self::validate_phase1_postgres_url(database_url).unwrap();
        Self::reset_dedicated_postgres17_schema(
            database_url,
            "cyder_database_refactor_phase1_test",
            "postgres",
        );
        let mut conn = PgConnection::establish(database_url).unwrap();
        crate::bootstrap::database_refactor_phase1::postgres::apply(
            &mut conn,
            test_id_generator(),
            cyder_domain::credit::AccountCurrency::Usd,
            now_ms,
            crate::Phase1MigrationFailure::None,
        )
        .unwrap();
        drop(conn);
        Self::from_existing_postgres(database_url).await
    }

    pub fn apply_phase1_sqlite_for_test(
        &self,
        now_ms: i64,
        fault: crate::Phase1MigrationFailure,
    ) -> Result<bool, String> {
        if self.backend() != DatabaseBackendKind::Sqlite {
            return Err("SQLite phase1 fixture requires SQLite".into());
        }
        let mut conn =
            SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
        conn.batch_execute(
            "PRAGMA foreign_keys=ON; PRAGMA legacy_alter_table=ON; PRAGMA temp_store=MEMORY;",
        )
        .map_err(|e| e.to_string())?;
        let result = crate::bootstrap::database_refactor_phase1::sqlite::apply(
            &mut conn,
            self.runtime().id_generator(),
            cyder_domain::credit::AccountCurrency::Usd,
            now_ms,
            fault,
        )
        .map_err(|e| e.to_string());
        #[derive(QueryableByName)]
        struct State {
            #[diesel(sql_type=BigInt)]
            value: i64,
        }
        for (name, expected) in [
            ("foreign_keys", 1),
            ("legacy_alter_table", 1),
            ("temp_store", 2),
        ] {
            let actual = diesel::sql_query(format!("SELECT {name} AS value FROM pragma_{name}"))
                .get_result::<State>(&mut conn)
                .map_err(|e| e.to_string())?
                .value;
            if actual != expected {
                return Err(format!("phase1 leaked connection PRAGMA {name}"));
            }
        }
        let temporary = diesel::sql_query(
            "SELECT COUNT(*) AS value FROM sqlite_temp_master WHERE name LIKE 'phase1_%'",
        )
        .get_result::<State>(&mut conn)
        .map_err(|e| e.to_string())?
        .value;
        if temporary != 0 {
            return Err("phase1 leaked temporary objects on owned connection".into());
        }
        result
    }

    pub async fn new_sqlite_phase1_for_test(file_name: &str, now_ms: i64) -> Self {
        let temp_dir = tempfile::tempdir().unwrap();
        let db_url = temp_dir
            .path()
            .join(file_name)
            .to_string_lossy()
            .into_owned();
        let mut conn = SqliteConnection::establish(&db_url).unwrap();
        crate::bootstrap::database_refactor_phase1::sqlite::apply(
            &mut conn,
            test_id_generator(),
            cyder_domain::credit::AccountCurrency::Usd,
            now_ms,
            crate::Phase1MigrationFailure::None,
        )
        .unwrap();
        drop(conn);
        Self::from_existing_sqlite(
            temp_dir,
            db_url,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }
    /// Isolated source27 preparation with no business writes or migration registration.
    pub fn prepare_phase1_for_test(
        &self,
        now_ms: i64,
        fault: crate::Phase1MigrationFailure,
        id_override: Option<i64>,
    ) -> Result<serde_json::Value, String> {
        use crate::bootstrap::database_refactor_phase1::{
            prepare,
            schema_contract::TARGET_COLUMNS,
            source::{SourceConnection, on_source},
        };
        #[derive(QueryableByName)]
        struct ReportRow {
            #[diesel(sql_type=Text)]
            value: String,
        }
        let prepare=|source:&mut SourceConnection<'_>|->crate::bootstrap::MigrationBootstrapResult<serde_json::Value> {
            let marker=on_source!(source,conn,{diesel::sql_query("SELECT MAX(version) AS value FROM __diesel_schema_migrations").get_result::<ReportRow>(*conn)})?;
            if marker.value!="20261012090000" {return Err("phase1 preparation requires pinned27".into());}
            let mut new_id=||id_override.unwrap_or_else(||self.runtime().id_generator().generate_id());
            let prepared=prepare::prepare(source,now_ms,&mut new_id,fault)?;
            let queries=[
                ("admission","SELECT CAST(user_id AS TEXT)||':'||COALESCE(CAST(rate_limit_rpm AS TEXT),'~')||':'||COALESCE(CAST(max_concurrent_requests AS TEXT),'~')||':'||CAST(revision AS TEXT)||':'||CAST(created_at AS TEXT)||':'||CAST(updated_at AS TEXT) AS value FROM phase1_keep_user_admission_policy ORDER BY user_id"),
                ("sessions","SELECT CAST(id AS TEXT)||':'||CAST(created_at AS TEXT)||':'||CAST(last_rotated_at AS TEXT)||':'||CAST(idle_expires_at AS TEXT)||':'||CAST(absolute_expires_at AS TEXT)||':'||COALESCE(CAST(revoked_at AS TEXT),'~')||':'||CAST(refresh_generation AS TEXT) AS value FROM phase1_keep_user_auth_session ORDER BY id"),
                ("totp","SELECT CAST(user_id AS TEXT)||':'||CAST(enabled_at AS TEXT)||':'||CAST(last_accepted_step AS TEXT)||':'||binding_version AS value FROM phase1_keep_user_totp ORDER BY user_id"),
                ("settings","SELECT setting_key||':'||value_json||':'||CAST(schema_version AS TEXT)||':'||CAST(revision AS TEXT)||':'||CAST(updated_at AS TEXT) AS value FROM phase1_keep_system_setting ORDER BY setting_key"),
                ("key_masks","SELECT CAST(id AS TEXT)||':'||key_mask||':'||COALESCE(CAST(revoked_at AS TEXT),'~') AS value FROM phase1_keep_api_key_credential ORDER BY id"),
                ("provider_masks","SELECT CAST(id AS TEXT)||':'||key_mask||':'||CAST(revision AS TEXT) AS value FROM phase1_keep_provider_credential ORDER BY id"),
                ("profiles","SELECT CAST(v.profile_id AS TEXT)||':'||CAST(v.model_id AS TEXT)||':'||p.billing_scene||':'||v.accounting_mode||':'||COALESCE(CAST(v.rate_card_id AS TEXT),'~')||':'||CAST(v.created_at AS TEXT)||':'||CAST(p.revision AS TEXT) AS value FROM phase1_keep_model_billing_profile_version v JOIN phase1_keep_model_billing_profile p ON p.id=v.profile_id ORDER BY v.model_id,p.billing_scene"),
                ("balances","SELECT CAST(credit_account_id AS TEXT)||':'||CAST(revision AS TEXT)||':'||CAST(available_amount_picos AS TEXT)||':'||CAST(consumed_amount_picos AS TEXT)||':'||CAST(unknown_exposure_count AS TEXT)||':'||CAST(updated_at AS TEXT) AS value FROM phase1_keep_credit_balance_projection ORDER BY credit_account_id"),
                ("plans","SELECT CAST(id AS TEXT)||':'||CASE WHEN enabled THEN '1' ELSE '0' END||':'||COALESCE(CAST(next_scheduled_at AS TEXT),'~')||':'||CAST(revision AS TEXT)||':'||CAST(updated_at AS TEXT) AS value FROM phase1_keep_credit_replenishment_plan ORDER BY id"),
            ];
            let temp_sql=match source {
                SourceConnection::Sqlite(_)=>"SELECT COUNT(*) AS value FROM sqlite_temp_master WHERE type='table' AND name LIKE 'phase1_%'",
                SourceConnection::Postgres(_)=>"SELECT COUNT(*) AS value FROM pg_class WHERE relnamespace=pg_my_temp_schema() AND relkind='r' AND relname LIKE 'phase1_%'",
            };
            let temp_count=source.count(temp_sql)?;
            let mut report=serde_json::json!({"now_ms":prepared.now_ms,"cleanup":prepared.catalog.cleanup,"conversion":prepared.conversion,"temporary_tables":temp_count,"protections":prepared.catalog.protections.iter().filter(|p|prepare::RESET_TABLES.contains(&p.table_name.as_str()) || p.table_name=="model_billing_profile_version").map(|p|format!("{}:{}",p.table_name,p.name)).collect::<Vec<_>>()});
            for (name,sql) in queries {report[name]=serde_json::json!(source.query::<ReportRow>(sql)?.into_iter().map(|r|r.value).collect::<Vec<_>>());}
            let secret_tables=[("users",&["password_verifier","credential_epoch","credential_revision"][..],"id"),("user_totp",&["secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","binding_version","last_accepted_step"][..],"user_id"),("api_key_credential",&["api_key_hash","secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint"][..],"id"),("provider_credential",&["secret_ciphertext","secret_nonce","secret_format_version","secret_key_fingerprint","secret_hmac"][..],"id")];
            for (table,columns,pk) in secret_tables {
                let changed=columns.iter().map(|c|source.distinct(&format!("s.{c}"),&format!("t.{c}"))).collect::<Vec<_>>().join(" OR ");
                if source.count(&format!("SELECT COUNT(*) AS value FROM {table} s JOIN phase1_keep_{table} t ON t.{pk}=s.{pk} WHERE {changed}"))?!=0 {return Err("phase1 opaque preservation mismatch".into());}
            }
            let mut retained_counts=serde_json::Map::new();
            for &(table,_) in TARGET_COLUMNS {
                if prepare::RESET_TABLES.contains(&table) {continue;}
                retained_counts.insert(table.into(),serde_json::json!(source.count(&format!("SELECT COUNT(*) AS value FROM phase1_keep_{table}"))?));
            }
            report["retained_counts"]=serde_json::Value::Object(retained_counts);
            report["opaque_preservation_mismatches"]=serde_json::json!(0);
            prepared.discard_staging(source)?;
            Ok(report)
        };
        let result = match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut conn =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                conn.batch_execute("PRAGMA foreign_keys=ON; PRAGMA temp_store=FILE;")
                    .map_err(|e| e.to_string())?;
                conn.transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
                    prepare(&mut SourceConnection::Sqlite(conn))
                })
            }
            DatabaseBackendKind::Postgres => {
                Self::validate_phase1_postgres_url(self.database_url())?;
                let mut conn =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                conn.transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
                    prepare(&mut SourceConnection::Postgres(conn))
                })
            }
        };
        result.map_err(|e| e.to_string())
    }
    /// Sync preparation only; validates and removes transaction-local staging.
    /// Returns identifiers/actions/counts, never price or authentication payloads.
    pub fn prepare_phase1_prices_for_test(&self, now_ms: i64) -> Result<serde_json::Value, String> {
        use crate::bootstrap::database_refactor_phase1::{
            convert,
            source::{SourceConnection, on_source},
        };
        #[derive(QueryableByName)]
        struct ReportRow {
            #[diesel(sql_type=Text)]
            value: String,
        }
        let prepare=|source:&mut SourceConnection<'_>|->crate::bootstrap::MigrationBootstrapResult<serde_json::Value> {
            let marker=on_source!(source,conn,{
                diesel::sql_query("SELECT MAX(version) AS value FROM __diesel_schema_migrations").get_result::<ReportRow>(*conn)
            })?;
            if marker.value!="20261012090000" {return Err("phase1 conversion requires pinned27".into());}
            let summary=convert::prepare(source,now_ms)?;
            let hex:fn(&str)->String=match source {SourceConnection::Sqlite(_)=>|column:&str|format!("lower(hex({column}))"),SourceConnection::Postgres(_)=>|column:&str|format!("encode({column},'hex')")};
            let calendar_hashes=source.load::<ReportRow>(&format!("SELECT CAST(p.id AS TEXT)||':'||{}||':'||{} AS value FROM phase1_schedule_version p JOIN pricing_schedule_version v ON v.id=p.id WHERE p.id>$1 ORDER BY p.id",hex("v.canonical_sha256"),hex("p.canonical_sha256")),0)?.into_iter().map(|r|r.value).collect::<Vec<_>>();
            let price_hashes=source.load::<ReportRow>(&format!("SELECT CAST(p.id AS TEXT)||':'||{}||':'||{} AS value FROM phase1_rate_version p JOIN rate_card_version v ON v.id=p.id WHERE p.id>$1 ORDER BY p.id",hex("v.canonical_sha256"),hex("p.canonical_sha256")),0)?.into_iter().map(|r|r.value).collect::<Vec<_>>();
            let versions=source.load::<ReportRow>("SELECT CAST(id AS TEXT)||':'||action||':'||COALESCE(reason,'~') AS value FROM phase1_rate_version_report WHERE id>$1 ORDER BY id",0)?.into_iter().map(|r|r.value).collect::<Vec<_>>();
            let roots=source.load::<ReportRow>("SELECT CAST(id AS TEXT)||':'||action||':'||CASE WHEN has_effective_price THEN '1' ELSE '0' END AS value FROM phase1_rate_card_report WHERE id>$1 ORDER BY id",0)?.into_iter().map(|r|r.value).collect::<Vec<_>>();
            on_source!(source,conn,{
                conn.batch_execute("DROP TABLE phase1_rate_card_report; DROP TABLE phase1_rate_version_report; DROP TABLE phase1_rate_version; DROP TABLE phase1_schedule_version;")
            })?;
            Ok(serde_json::json!({"summary":summary,"versions":versions,"roots":roots,"calendar_hashes":calendar_hashes,"price_hashes":price_hashes}))
        };
        let result = match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut conn =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                conn.transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
                    prepare(&mut SourceConnection::Sqlite(conn))
                })
            }
            DatabaseBackendKind::Postgres => {
                let mut conn =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                conn.transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|conn| {
                    prepare(&mut SourceConnection::Postgres(conn))
                })
            }
        };
        result.map_err(|e| e.to_string())
    }

    /// Pinned step 27. This never follows a later production Current target.
    pub fn upgrade_to_facts_only27_boundary_for_test(&self) -> Result<(), String> {
        match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut connection =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                crate::bootstrap::run_sqlite_facts_only27_boundary_for_test(
                    &mut connection,
                    self.runtime().id_generator(),
                )
                .map_err(|e| e.to_string())?;
            }
            DatabaseBackendKind::Postgres => {
                let mut connection =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                crate::bootstrap::run_postgres_facts_only27_boundary_for_test(
                    &mut connection,
                    self.runtime().id_generator(),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        self.refresh_statistics_schema_boundary();
        Ok(())
    }

    pub async fn new_sqlite_facts_only27(file_name: &str) -> Self {
        let database = Self::new_sqlite_source16_default(file_name).await;
        database
            .upgrade_to_facts_only27_boundary_for_test()
            .unwrap();
        database
    }

    /// Guard URL before establishing any connection or resetting the schema.
    pub fn validate_phase1_postgres_url(database_url: &str) -> Result<(), String> {
        let authority = database_url
            .strip_prefix("postgresql://")
            .or_else(|| database_url.strip_prefix("postgres://"))
            .ok_or("phase1 fixture requires a PostgreSQL URL")?;
        let (credentials, address) = authority
            .rsplit_once('@')
            .ok_or("phase1 fixture requires an explicit postgres user")?;
        if credentials.split(':').next() != Some("postgres") {
            return Err("phase1 fixture requires the postgres user".into());
        }
        let (host_port, database) = address
            .split_once('/')
            .ok_or("phase1 fixture requires an explicit database")?;
        if database != "cyder_database_refactor_phase1_test" {
            return Err("phase1 fixture requires the dedicated database and no URL options".into());
        }
        let port = if let Some(port) = host_port.strip_prefix("127.0.0.1:") {
            Some(port)
        } else if let Some(port) = host_port.strip_prefix("localhost:") {
            Some(port)
        } else {
            host_port.strip_prefix("[::1]:")
        };
        let valid = match port {
            Some(port) => port.parse::<u16>().is_ok_and(|p| p > 0),
            None => matches!(host_port, "127.0.0.1" | "localhost" | "[::1]"),
        };
        if !valid {
            return Err("phase1 fixture requires a literal loopback host".into());
        }
        Ok(())
    }

    pub async fn new_postgres_facts_only27(database_url: &str) -> Self {
        Self::validate_phase1_postgres_url(database_url).unwrap();
        Self::reset_dedicated_postgres17_schema(
            database_url,
            "cyder_database_refactor_phase1_test",
            "postgres",
        );
        let database = Self::new_postgres_source16(database_url).await;
        database
            .upgrade_to_facts_only27_boundary_for_test()
            .unwrap();
        database
    }

    /// Exact approved retirement whitelist for upgrade preservation assertions.
    pub fn is_retired_derived_table_for_test(name: &str) -> bool {
        crate::bootstrap::facts_only::is_retired_table(name)
    }

    pub fn apply_candidate_user_login(
        &self,
        currency: cyder_domain::credit::AccountCurrency,
        now_ms: i64,
        failure: crate::CandidateFailure,
    ) -> Result<bool, String> {
        crate::bootstrap::user_login::apply(
            &self.inner.db_url,
            self.backend(),
            currency,
            now_ms,
            self.inner.runtime.id_generator().as_ref(),
            failure,
        )
    }

    /// Installs a deliberately pre-current SQLite fixture without running the
    /// startup migration chain. Cross-layer migration acceptance tests use
    /// this boundary instead of opening a raw Diesel connection themselves.
    pub fn install_unmigrated_sqlite_fixture(db_url: &str, statements: &[&str]) {
        let mut connection =
            SqliteConnection::establish(db_url).expect("unmigrated SQLite fixture should connect");
        connection
            .batch_execute("PRAGMA foreign_keys=ON;")
            .expect("unmigrated SQLite fixture foreign keys should enable");
        for statement in statements {
            connection
                .batch_execute(statement)
                .expect("unmigrated SQLite fixture statement should install");
        }
    }

    pub fn reset_dedicated_postgres_schema(database_url: &str, expected_database_name: &str) {
        let mut connection = PgConnection::establish(database_url)
            .expect("dedicated PostgreSQL boundary database should be reachable");
        let identity = diesel::sql_query(
            "SELECT current_database()::text AS database_name, current_user::text AS user_name, current_setting('server_version_num')::text AS server_version_num",
        )
        .get_result::<PostgresIdentityRow>(&mut connection)
        .expect("dedicated PostgreSQL identity should query");
        assert_eq!(identity.database_name, expected_database_name);
        assert_eq!(
            identity.server_version_num.parse::<u32>().unwrap() / 10_000,
            17
        );
        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL schema should reset");
    }

    pub fn reset_dedicated_postgres17_schema(
        database_url: &str,
        expected_database_name: &str,
        expected_user_name: &str,
    ) -> String {
        let mut connection = PgConnection::establish(database_url)
            .expect("dedicated PostgreSQL 17 boundary database should be reachable");
        let identity = diesel::sql_query(
            "SELECT current_database()::text AS database_name, current_user::text AS user_name, current_setting('server_version_num')::text AS server_version_num",
        )
        .get_result::<PostgresIdentityRow>(&mut connection)
        .expect("dedicated PostgreSQL identity should query");
        assert_eq!(identity.database_name, expected_database_name);
        assert_eq!(identity.user_name, expected_user_name);
        assert_eq!(
            identity.server_version_num.parse::<u32>().unwrap() / 10_000,
            17
        );
        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL schema should reset");
        identity.server_version_num
    }

    pub async fn new_sqlite(file_name: &str, pool_size: u32, config: DatabaseIoConfig) -> Self {
        let temp_dir = tempfile::tempdir().expect("test database directory should create");
        let db_url = temp_dir
            .path()
            .join(file_name)
            .to_string_lossy()
            .into_owned();
        drop(
            StartupDatabaseConnection::establish(&db_url, config.sqlite_busy_timeout())
                .expect("test startup database should establish"),
        );
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("test database runtime should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), &db_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: Some(temp_dir),
                db_url,
                runtime,
            }),
        }
    }

    /// Frozen historical16 constructor; never follows Current.
    pub async fn new_sqlite_source16(
        file_name: &str,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> Self {
        let temp_dir = tempfile::tempdir().expect("test database directory should create");
        let db_url = temp_dir
            .path()
            .join(file_name)
            .to_string_lossy()
            .into_owned();
        drop(
            StartupDatabaseConnection::establish_source_for_test(
                &db_url,
                config.sqlite_busy_timeout(),
            )
            .expect("test startup database should establish"),
        );
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("test database runtime should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), &db_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: Some(temp_dir),
                db_url,
                runtime,
            }),
        }
    }

    pub async fn new_sqlite_default(file_name: &str) -> Self {
        Self::new_sqlite(
            file_name,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }

    pub async fn new_sqlite_source16_default(file_name: &str) -> Self {
        Self::new_sqlite_source16(
            file_name,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }

    pub async fn from_existing_sqlite(
        temp_dir: TempDir,
        db_url: String,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> Self {
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("existing SQLite test database should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), &db_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: Some(temp_dir),
                db_url,
                runtime,
            }),
        }
    }

    pub async fn new_postgres_with_config(
        database_url: &str,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> Self {
        drop(
            StartupDatabaseConnection::establish(database_url, config.sqlite_busy_timeout())
                .expect("test PostgreSQL startup database should establish"),
        );
        let runtime = Arc::new(
            DatabaseRuntime::connect(
                database_url,
                pool_size,
                config,
                Arc::clone(test_id_generator()),
            )
            .await
            .expect("test PostgreSQL runtime should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), database_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: None,
                db_url: database_url.to_string(),
                runtime,
            }),
        }
    }

    pub async fn new_postgres(database_url: &str) -> Self {
        Self::new_postgres_with_config(
            database_url,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }

    /// Frozen historical16 PostgreSQL constructor; no Current bootstrap.
    pub async fn new_postgres_source16_with_config(
        database_url: &str,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> Self {
        drop(
            StartupDatabaseConnection::establish_source_for_test(
                database_url,
                config.sqlite_busy_timeout(),
            )
            .expect("test PostgreSQL startup database should establish"),
        );
        let runtime = Arc::new(
            DatabaseRuntime::connect(
                database_url,
                pool_size,
                config,
                Arc::clone(test_id_generator()),
            )
            .await
            .expect("test PostgreSQL runtime should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), database_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: None,
                db_url: database_url.to_string(),
                runtime,
            }),
        }
    }

    pub async fn new_postgres_source16(database_url: &str) -> Self {
        Self::new_postgres_source16_with_config(
            database_url,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }

    /// Migration fixtures can open a deliberately older, explicitly installed
    /// prefix without letting startup advance it before retained data is seeded.
    pub async fn from_existing_postgres(database_url: &str) -> Self {
        let runtime = Arc::new(
            DatabaseRuntime::connect(
                database_url,
                DEFAULT_TEST_DATABASE_POOL_SIZE,
                DatabaseIoConfig::default(),
                Arc::clone(test_id_generator()),
            )
            .await
            .expect("existing PostgreSQL test database should connect"),
        );
        historical_statistics_boundary(runtime.as_ref(), database_url);
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: None,
                db_url: database_url.to_owned(),
                runtime,
            }),
        }
    }

    /// Instance-owned sync Diesel probe of the real startup runner; only
    /// statement categories/counts are retained, never SQL or bind values.
    pub fn restart_statistics_schema_for_test(
        &self,
    ) -> Result<crate::statistics::StatisticsSummaryStartupProbe, String> {
        self.restart_statistics_schema_at_boundary_for_test(false)
    }

    pub fn restart_facts_only27_schema_for_test(
        &self,
    ) -> Result<crate::statistics::StatisticsSummaryStartupProbe, String> {
        self.restart_statistics_schema_at_boundary_for_test(true)
    }

    fn restart_statistics_schema_at_boundary_for_test(
        &self,
        pinned27: bool,
    ) -> Result<crate::statistics::StatisticsSummaryStartupProbe, String> {
        use diesel::connection::InstrumentationEvent;
        let probe = Arc::new(std::sync::Mutex::new(
            crate::statistics::StatisticsSummaryStartupProbe::default(),
        ));
        let instrument = |probe: Arc<
            std::sync::Mutex<crate::statistics::StatisticsSummaryStartupProbe>,
        >| {
            move |event: InstrumentationEvent<'_>| {
                let mut value = probe.lock().unwrap();
                match event {
                    InstrumentationEvent::StartQuery { query, .. } => {
                        let sql = query.to_string();
                        if sql.trim_start().starts_with("SELECT") {
                            value.source_scan_queries += u64::from(
                                sql.contains("FROM statistics_ingest_state")
                                    || sql.contains("FROM statistics_operations_money_state"),
                            );
                            value.control_reads += u64::from(
                                sql.contains("FROM statistics_projection_summary_control"),
                            );
                            value.shard_reads +=
                                u64::from(sql.contains("FROM statistics_projection_summary_shard"));
                        }
                    }
                    InstrumentationEvent::FinishQuery { error, .. } => {
                        value.query_errors += u64::from(error.is_some())
                    }
                    _ => {}
                }
            }
        };
        match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut connection =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                connection.set_instrumentation(instrument(probe.clone()));
                if pinned27 {
                    crate::bootstrap::run_sqlite_facts_only27_boundary_for_test(
                        &mut connection,
                        self.runtime().id_generator(),
                    )
                } else {
                    crate::bootstrap::run_sqlite_migrations_with_generator_and_currency(
                        &mut connection,
                        self.runtime().id_generator(),
                        cyder_domain::credit::AccountCurrency::Usd,
                    )
                }
                .map_err(|e| e.to_string())?;
            }
            DatabaseBackendKind::Postgres => {
                let mut connection =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                connection.set_instrumentation(instrument(probe.clone()));
                if pinned27 {
                    crate::bootstrap::run_postgres_facts_only27_boundary_for_test(
                        &mut connection,
                        self.runtime().id_generator(),
                    )
                } else {
                    crate::bootstrap::run_postgres_migrations_with_generator_and_currency(
                        &mut connection,
                        self.runtime().id_generator(),
                        cyder_domain::credit::AccountCurrency::Usd,
                    )
                }
                .map_err(|e| e.to_string())?;
            }
        }
        self.refresh_statistics_schema_boundary();
        let result = probe.lock().unwrap().clone();
        Ok(result)
    }

    /// Explicit historical25 fixture through the same production migration
    /// runner, stopping before the separately registered summary step.
    pub fn upgrade_to_notifications_boundary_for_test(&self) -> Result<(), String> {
        match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut connection =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                crate::bootstrap::run_sqlite_notifications_boundary_for_test(
                    &mut connection,
                    self.runtime().id_generator(),
                )
                .map_err(|e| e.to_string())?;
            }
            DatabaseBackendKind::Postgres => {
                let mut connection =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                crate::bootstrap::run_postgres_notifications_boundary_for_test(
                    &mut connection,
                    self.runtime().id_generator(),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        self.refresh_statistics_schema_boundary();
        Ok(())
    }

    /// Frozen historical26 boundary for upgrade preservation tests.
    pub fn upgrade_to_summary_boundary_for_test(&self) -> Result<(), String> {
        match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut connection =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                crate::bootstrap::run_sqlite_summary_boundary_for_test(
                    &mut connection,
                    self.runtime().id_generator(),
                )
                .map_err(|e| e.to_string())?;
            }
            DatabaseBackendKind::Postgres => {
                let mut connection =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                crate::bootstrap::run_postgres_summary_boundary_for_test(
                    &mut connection,
                    self.runtime().id_generator(),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        self.refresh_statistics_schema_boundary();
        Ok(())
    }

    /// Explicit candidate fixture only; normal startup stays on the registered
    /// chain until the separate production activation task.
    pub fn apply_candidate_statistics_summary(
        &self,
        options: crate::statistics::StatisticsSummaryTestOptions,
    ) -> Result<crate::statistics::StatisticsSummaryInitialization, String> {
        self.apply_candidate_statistics_summary_inner(options, false)
    }

    /// The fixture owns a deferred FK table, producing an actual commit error.
    pub fn apply_candidate_statistics_summary_commit_failure_for_test(
        &self,
        options: crate::statistics::StatisticsSummaryTestOptions,
    ) -> Result<crate::statistics::StatisticsSummaryInitialization, String> {
        self.apply_candidate_statistics_summary_inner(options, true)
    }

    fn apply_candidate_statistics_summary_inner(
        &self,
        options: crate::statistics::StatisticsSummaryTestOptions,
        force_commit_failure: bool,
    ) -> Result<crate::statistics::StatisticsSummaryInitialization, String> {
        let options = crate::bootstrap::statistics_summary::InitializeOptions { test: options };
        let result = match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut connection =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                connection
                    .batch_execute("PRAGMA foreign_keys=ON;")
                    .map_err(|e| e.to_string())?;
                connection
                    .immediate_transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|tx| {
                        let report=crate::bootstrap::statistics_summary::apply_sqlite(tx, &options)?;
                        if force_commit_failure {tx.batch_execute("INSERT INTO optimization_summary_commit_failure(id,request_record_id) VALUES(1,-1);")?;}
                        Ok(report)
                    })
                    .map_err(|e| e.to_string())
            }
            DatabaseBackendKind::Postgres => {
                let mut connection =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                connection
                    .transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|tx| {
                        let report=crate::bootstrap::statistics_summary::apply_postgres(tx, &options)?;
                        if force_commit_failure {tx.batch_execute("INSERT INTO optimization_summary_commit_failure(id,request_record_id) VALUES(1,-1);")?;}
                        Ok(report)
                    })
                    .map_err(|e| e.to_string())
            }
        };
        if result.is_ok() {
            self.refresh_statistics_schema_boundary();
        }
        result
    }

    /// Uses the production startup repair helper, including page failures.
    /// Only the optional deferred FK injection belongs to this fixture adapter.
    pub fn repair_statistics_summary_for_test(
        &self,
        options: crate::statistics::StatisticsSummaryTestOptions,
        force_commit_failure: bool,
    ) -> Result<crate::statistics::StatisticsSummaryInitialization, String> {
        let options = crate::bootstrap::statistics_summary::InitializeOptions { test: options };
        let result = match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut connection =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                connection
                    .batch_execute("PRAGMA foreign_keys=ON;")
                    .map_err(|e| e.to_string())?;
                connection.immediate_transaction::<_,Box<dyn std::error::Error+Send+Sync>,_>(|tx| {
                    let report=crate::bootstrap::statistics_summary::repair_sqlite(tx,&options)?;
                    if force_commit_failure {tx.batch_execute("INSERT INTO optimization_summary_commit_failure(id,request_record_id) VALUES(1,-1);")?;}
                    Ok(report)
                }).map_err(|e| e.to_string())
            }
            DatabaseBackendKind::Postgres => {
                let mut connection =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                connection.transaction::<_,Box<dyn std::error::Error+Send+Sync>,_>(|tx| {
                    let report=crate::bootstrap::statistics_summary::repair_postgres(tx,&options)?;
                    if force_commit_failure {tx.batch_execute("INSERT INTO optimization_summary_commit_failure(id,request_record_id) VALUES(1,-1);")?;}
                    Ok(report)
                }).map_err(|e| e.to_string())
            }
        };
        if result.is_ok() {
            self.refresh_statistics_schema_boundary();
        }
        result
    }

    pub fn runtime(&self) -> Arc<DatabaseRuntime> {
        Arc::clone(&self.inner.runtime)
    }

    pub fn database_url(&self) -> &str {
        &self.inner.db_url
    }

    /// Historical source fixtures deliberately keep their original statistics
    /// contract. A freshly opened current-schema fixture uses the product epoch.
    pub fn statistics_schema_epoch(&self) -> i64 {
        crate::statistics::statistics_epoch(self.inner.runtime.as_ref())
    }

    /// Explicit migration fixtures call this after advancing their installed
    /// prefix. It never changes Schema, markers, or persistent projection data.
    pub fn refresh_statistics_schema_boundary(&self) {
        historical_statistics_boundary(self.inner.runtime.as_ref(), &self.inner.db_url);
    }

    /// Explicit adjunct fixtures may install current projection DDL while
    /// retaining a frozen authentication source prefix. Use its persisted
    /// epoch without fabricating migration markers or upgrading source tables.
    pub fn use_installed_statistics_epoch_for_test(&self) {
        #[derive(QueryableByName)]
        struct Epoch {
            #[diesel(sql_type = BigInt)]
            value: i64,
        }
        let sql = "SELECT schema_epoch AS value FROM statistics_rebuild_state WHERE id=1";
        let epoch = if self.database_url().starts_with("postgres") {
            diesel::sql_query(sql)
                .get_result::<Epoch>(&mut PgConnection::establish(self.database_url()).unwrap())
        } else {
            diesel::sql_query(sql)
                .get_result::<Epoch>(&mut SqliteConnection::establish(self.database_url()).unwrap())
        }
        .expect("installed statistics projection fixture")
        .value;
        assert_eq!(epoch, crate::statistics::STATISTICS_SCHEMA_EPOCH);
        self.inner.runtime.set_historical_statistics_fixture(epoch);
    }

    /// Current summary adjunct for tests retaining a frozen source/auth prefix.
    /// Reuse production DDL and initialization without registering migrations or
    /// changing source, financial facts, or existing projection rows.
    pub fn install_statistics_summary_adjunct_for_test(
        &self,
    ) -> Result<crate::statistics::StatisticsSummaryInitialization, String> {
        let options = crate::bootstrap::statistics_summary::InitializeOptions::default();
        let report = match self.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut connection =
                    SqliteConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                connection
                    .batch_execute("PRAGMA foreign_keys=ON;")
                    .map_err(|e| e.to_string())?;
                connection
                    .immediate_transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|tx| {
                        tx.batch_execute(include_str!(
                            "../migrations/sqlite_r102/2026-10-08-100000_operations_statistics_summary/up.sql"
                        ))?;
                        crate::bootstrap::statistics_summary::initialize_sqlite(tx, &options)
                    })
                    .map_err(|e| e.to_string())?
            }
            DatabaseBackendKind::Postgres => {
                let mut connection =
                    PgConnection::establish(self.database_url()).map_err(|e| e.to_string())?;
                connection
                    .transaction::<_, Box<dyn std::error::Error + Send + Sync>, _>(|tx| {
                        tx.batch_execute(include_str!(
                            "../migrations/postgres_r102/2026-10-08-100000_operations_statistics_summary/up.sql"
                        ))?;
                        crate::bootstrap::statistics_summary::initialize_postgres(tx, &options)
                    })
                    .map_err(|e| e.to_string())?
            }
        };
        self.inner.runtime.set_historical_summary_available(true);
        Ok(report)
    }

    pub async fn execute_batch(&self, statement: impl Into<String>) -> crate::DbResult<()> {
        let statement = statement.into();
        self.inner
            .runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    match connection {
                        RuntimeConnection::Postgres(connection) => {
                            diesel_async::SimpleAsyncConnection::batch_execute(
                                &mut **connection,
                                &statement,
                            )
                            .await
                            .map_err(crate::error::PersistenceError::from)
                        }
                        RuntimeConnection::Sqlite(connection) => {
                            diesel_async::SimpleAsyncConnection::batch_execute(
                                &mut **connection,
                                &statement,
                            )
                            .await
                            .map_err(crate::error::PersistenceError::from)
                        }
                    }
                })
            })
            .await
    }

    /// Execute fixture statements under the real writer transaction, with rollback on error.
    pub async fn execute_transactional_fixture_batch(
        &self,
        statement: impl Into<String>,
    ) -> crate::DbResult<()> {
        use crate::error::PersistenceError;
        use crate::runtime::db_execute;
        let statement = statement.into();
        self.inner
            .runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(PersistenceError),
                        async move |conn| {
                            diesel_async::SimpleAsyncConnection::batch_execute(
                                &mut *conn, &statement,
                            )
                            .await
                            .map_err(PersistenceError::from)
                        }
                    )
                })
            })
            .await
    }

    pub async fn execute_unbounded_fixture_batch(
        &self,
        statement: impl Into<String>,
    ) -> crate::DbResult<()> {
        self.execute_batch(statement).await
    }

    pub fn startup_connection(&self) -> StartupDatabaseConnection {
        StartupDatabaseConnection::establish_source_for_test(
            &self.inner.db_url,
            DatabaseIoConfig::default().sqlite_busy_timeout(),
        )
        .expect("test startup connection should establish")
    }

    pub async fn seed_terminal_evidence_identity_fixture(&self) {
        // R10.2 terminal tests create their explicit versioned catalog and key
        // identities. The shared hook remains as the stable setup boundary.
    }

    pub fn postgres_public_schema_size_bytes(&self) -> u64 {
        #[derive(QueryableByName)]
        struct SizeRow {
            #[diesel(sql_type = BigInt)]
            size_bytes: i64,
        }
        let mut connection = PgConnection::establish(&self.inner.db_url)
            .expect("PostgreSQL size connection should establish");
        diesel::sql_query("SELECT pg_total_relation_size(c.oid)::bigint AS size_bytes FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public'")
            .load::<SizeRow>(&mut connection)
            .expect("PostgreSQL schema size should query")
            .into_iter()
            .map(|row| row.size_bytes)
            .sum::<i64>()
            .try_into()
            .expect("PostgreSQL public schema size should be non-negative")
    }

    pub async fn execute_sqlite_batch(&self, statement: impl Into<String>) -> crate::DbResult<()> {
        if self.inner.runtime.backend() != crate::runtime::DatabaseBackendKind::Sqlite {
            return Err(crate::error::PersistenceError::ParamInvalid(Some(
                "SQLite fixture used with a non-SQLite runtime".to_string(),
            )));
        }
        self.execute_batch(statement).await
    }

    pub fn sqlite_query_plan(&self, query: &str) -> Vec<String> {
        #[derive(QueryableByName)]
        struct PlanRow {
            #[diesel(sql_type = diesel::sql_types::Integer)]
            #[diesel(column_name = id)]
            _id: i32,
            #[diesel(sql_type = diesel::sql_types::Integer)]
            #[diesel(column_name = parent)]
            _parent: i32,
            #[diesel(sql_type = diesel::sql_types::Integer)]
            #[diesel(column_name = notused)]
            _not_used: i32,
            #[diesel(sql_type = Text)]
            detail: String,
        }
        let mut connection = SqliteConnection::establish(&self.inner.db_url).unwrap();
        diesel::sql_query(format!("EXPLAIN QUERY PLAN {query}"))
            .load::<PlanRow>(&mut connection)
            .unwrap()
            .into_iter()
            .map(|row| row.detail)
            .collect()
    }
}

impl std::ops::Deref for TestDatabase {
    type Target = DatabaseRuntime;

    fn deref(&self) -> &Self::Target {
        self.inner.runtime.as_ref()
    }
}

/// Opaque envelope inspection for archived cipher fixtures and Current keys.
/// This helper never supplies a business name, revision, owner, or version ID.
pub async fn load_key_cipher_envelope_for_fixture(
    database: &crate::runtime::DatabaseRuntime,
    id: i64,
) -> crate::DbResult<crate::StoredSecretEnvelope> {
    #[derive(diesel::QueryableByName)]
    struct Envelope {
        #[diesel(sql_type = diesel::sql_types::Binary)]
        secret_ciphertext: Vec<u8>,
        #[diesel(sql_type = diesel::sql_types::Binary)]
        secret_nonce: Vec<u8>,
        #[diesel(sql_type = diesel::sql_types::Integer)]
        secret_format_version: i32,
        #[diesel(sql_type = diesel::sql_types::Text)]
        secret_key_fingerprint: String,
    }
    database.run_db(crate::runtime::DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
        match connection {
            crate::runtime::RuntimeConnection::Postgres(conn) => {
            let row = diesel_async::RunQueryDsl::get_result::<Envelope>(diesel::sql_query("SELECT secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint FROM api_key_credential WHERE api_key_id=$1 AND revoked_at IS NULL").bind::<diesel::sql_types::BigInt,_>(id), &mut **conn).await.map_err(crate::error::PersistenceError::from)?;
            Ok(crate::StoredSecretEnvelope::new(row.secret_ciphertext, row.secret_nonce, row.secret_format_version, row.secret_key_fingerprint))
            },
            crate::runtime::RuntimeConnection::Sqlite(conn) => {
            let row = diesel_async::RunQueryDsl::get_result::<Envelope>(diesel::sql_query("SELECT secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint FROM api_key_credential WHERE api_key_id=$1 AND revoked_at IS NULL").bind::<diesel::sql_types::BigInt,_>(id), &mut **conn).await.map_err(crate::error::PersistenceError::from)?;
            Ok(crate::StoredSecretEnvelope::new(row.secret_ciphertext, row.secret_nonce, row.secret_format_version, row.secret_key_fingerprint))
            },
        }
    })).await
}
