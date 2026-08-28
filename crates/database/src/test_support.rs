use std::sync::{Arc, OnceLock};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Integer, Text},
};
use tempfile::TempDir;

use crate::DatabaseIoConfig;
use crate::request_diagnostic::{
    RequestDiagnosticAclRow, RequestDiagnosticBillingRow, RequestDiagnosticEventRow,
    RequestDiagnosticGovernanceRow, RequestDiagnosticPatchConflictRow,
    RequestDiagnosticPatchEvaluationRow, RequestDiagnosticPatchLayerRow,
    RequestDiagnosticPatchRuleRow, RequestDiagnosticProviderKeyRow, RequestDiagnosticSourceRow,
    RequestDiagnosticTransformIssueRow, RequestDiagnosticTransformSegmentRow,
    RequestDiagnosticTruncationRow, RequestDiagnosticUsageRow,
};
use cyder_domain::enums::{
    DownstreamProtocol, ExecutionStage, RequestPatchOperation, RequestPatchPlacement,
};

use super::{
    runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
    startup::{StartupDatabaseBackend, StartupDatabaseConnection},
};

const DEFAULT_TEST_DATABASE_POOL_SIZE: u32 = 5;

macro_rules! diagnostic_test_view {
    ($view:ident, $stored:ty, { $($field:ident: $field_type:ty),+ $(,)? }) => {
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $view {
            $(pub $field: $field_type),+
        }

        impl From<$stored> for $view {
            fn from(stored: $stored) -> Self {
                Self {
                    $($field: stored.$field),+
                }
            }
        }
    };
}

diagnostic_test_view!(TestRequestDiagnosticEvent, RequestDiagnosticEventRow, {
    event_id: i64,
    request_id: String,
    request_record_id: i64,
    sequence: i32,
    scope: String,
    stage: ExecutionStage,
    kind: String,
    event_schema_version: i32,
    occurred_after_ms: i64,
    summary: String,
    summary_truncated: bool,
    summary_original_bytes: i64,
});
diagnostic_test_view!(TestRequestDiagnosticSource, RequestDiagnosticSourceRow, {
    event_id: i64,
    selected: bool,
    selection_mode: String,
    downstream_protocol: DownstreamProtocol,
    selection_reason: Option<String>,
    selection_failure: Option<String>,
    source_id: Option<i64>,
    total_count: i64,
    eligible_count: i64,
    protocol_match_count: i64,
});
diagnostic_test_view!(TestRequestDiagnosticAcl, RequestDiagnosticAclRow, {
    event_id: i64,
    allowed: bool,
    decision_origin: String,
    effect: String,
    rule_id: Option<i64>,
    rule_scope: Option<String>,
});
diagnostic_test_view!(TestRequestDiagnosticGovernance, RequestDiagnosticGovernanceRow, {
    event_id: i64,
    decision: String,
    dimension: Option<String>,
    limit_value: Option<i64>,
    observed_value: Option<i64>,
    retry_after_ms: Option<i64>,
    failure_kind: Option<String>,
});
diagnostic_test_view!(TestRequestDiagnosticUsage, RequestDiagnosticUsageRow, {
    event_id: i64,
    reason: String,
    affected_fields: i64,
});
diagnostic_test_view!(TestRequestDiagnosticBilling, RequestDiagnosticBillingRow, {
    event_id: i64,
    reason: String,
});
diagnostic_test_view!(
    TestRequestDiagnosticProviderKey,
    RequestDiagnosticProviderKeyRow,
    {
        event_id: i64,
        selected: bool,
        strategy: String,
        eligible_count: i64,
        provider_key_id: Option<i64>,
        failure_kind: Option<String>,
    }
);
diagnostic_test_view!(
    TestRequestDiagnosticPatchEvaluation,
    RequestDiagnosticPatchEvaluationRow,
    {
        event_id: i64,
        source_id: i64,
        model_id: Option<i64>,
        suffix: Option<String>,
        suffix_truncated: Option<bool>,
        suffix_original_bytes: Option<i64>,
        executable: bool,
        relevant_layer_count: i64,
        applied_count: i64,
        overridden_count: i64,
        conflict_count: i64,
        failure_kind: Option<String>,
    }
);
diagnostic_test_view!(
    TestRequestDiagnosticPatchLayer,
    RequestDiagnosticPatchLayerRow,
    {
        event_id: i64,
        variant_id: i64,
        origin: String,
        status: String,
        rule_count: i64,
        enabled: bool,
        tombstone: bool,
    }
);
diagnostic_test_view!(TestRequestDiagnosticPatchRule, RequestDiagnosticPatchRuleRow, {
    event_id: i64,
    disposition: String,
    variant_id: i64,
    rule_id: i64,
    origin: String,
    placement: RequestPatchPlacement,
    target: String,
    target_truncated: bool,
    target_original_bytes: i64,
    action: RequestPatchOperation,
    application_order: Option<i64>,
    effective_rule_id: Option<i64>,
});
diagnostic_test_view!(
    TestRequestDiagnosticPatchConflict,
    RequestDiagnosticPatchConflictRow,
    {
        event_id: i64,
        lower_variant_id: i64,
        lower_rule_id: i64,
        lower_origin: String,
        higher_variant_id: i64,
        higher_rule_id: i64,
        higher_origin: String,
        placement: RequestPatchPlacement,
        lower_target: String,
        lower_target_truncated: bool,
        lower_target_original_bytes: i64,
        higher_target: String,
        higher_target_truncated: bool,
        higher_target_original_bytes: i64,
        target_relation: String,
    }
);
diagnostic_test_view!(
    TestRequestDiagnosticTransformSegment,
    RequestDiagnosticTransformSegmentRow,
    {
        event_id: i64,
        segment: String,
        total_fact_count: i64,
        internal_retained_count: i64,
        internal_dropped_count: i64,
        issue_group_retained_count: i64,
        omitted_fatal_issue_fact_count: i64,
        omitted_reject_issue_fact_count: i64,
        omitted_major_loss_issue_fact_count: i64,
        omitted_observation_degraded_issue_fact_count: i64,
        omitted_minor_loss_issue_fact_count: i64,
        passthrough_count: i64,
        lossless_count: i64,
        controlled_loss_minor_count: i64,
        controlled_loss_major_count: i64,
        explicit_reject_count: i64,
        fatal_error_count: i64,
        observation_degraded_count: i64,
        highest_outcome: String,
    }
);
diagnostic_test_view!(
    TestRequestDiagnosticTransformIssue,
    RequestDiagnosticTransformIssueRow,
    {
        event_id: i64,
        segment: String,
        phase: String,
        semantic_unit: String,
        outcome: String,
        action: String,
        reason_code: String,
        occurrence_count: i64,
        first_internal_sequence: i64,
        failure_origin: Option<String>,
    }
);
diagnostic_test_view!(
    TestRequestDiagnosticTruncation,
    RequestDiagnosticTruncationRow,
    {
        event_id: i64,
        event_limit: i64,
        observed: i64,
        recorded: i64,
        omitted: i64,
        omitted_applied: i64,
        omitted_overridden: i64,
        omitted_conflict: i64,
    }
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequestDiagnosticRows {
    pub events: Vec<TestRequestDiagnosticEvent>,
    pub sources: Vec<TestRequestDiagnosticSource>,
    pub acls: Vec<TestRequestDiagnosticAcl>,
    pub governance: Vec<TestRequestDiagnosticGovernance>,
    pub usage: Vec<TestRequestDiagnosticUsage>,
    pub billing: Vec<TestRequestDiagnosticBilling>,
    pub provider_keys: Vec<TestRequestDiagnosticProviderKey>,
    pub patch_evaluations: Vec<TestRequestDiagnosticPatchEvaluation>,
    pub patch_layers: Vec<TestRequestDiagnosticPatchLayer>,
    pub patch_rules: Vec<TestRequestDiagnosticPatchRule>,
    pub patch_conflicts: Vec<TestRequestDiagnosticPatchConflict>,
    pub transform_segments: Vec<TestRequestDiagnosticTransformSegment>,
    pub transform_issues: Vec<TestRequestDiagnosticTransformIssue>,
    pub truncations: Vec<TestRequestDiagnosticTruncation>,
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

#[derive(QueryableByName)]
struct DatabaseNameRow {
    #[diesel(sql_type = Text)]
    name: String,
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

#[derive(QueryableByName)]
struct SqliteQueryPlanRow {
    #[diesel(sql_type = Integer)]
    #[diesel(column_name = id)]
    _id: i32,
    #[diesel(sql_type = Integer)]
    #[diesel(column_name = parent)]
    _parent: i32,
    #[diesel(sql_type = Integer)]
    #[diesel(column_name = notused)]
    _not_used: i32,
    #[diesel(sql_type = Text)]
    detail: String,
}

#[derive(QueryableByName)]
struct PostgresQueryPlanRow {
    #[diesel(sql_type = Text)]
    #[diesel(column_name = "QUERY PLAN")]
    detail: String,
}

#[derive(QueryableByName)]
struct PostgresDatabaseSizeRow {
    #[diesel(sql_type = BigInt)]
    bytes: i64,
}

#[derive(Clone)]
pub struct TestDatabase {
    inner: Arc<TestDatabaseInner>,
}

pub struct TestPostgresAdvisoryLock {
    release: Option<std::sync::mpsc::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl TestPostgresAdvisoryLock {
    pub async fn acquire(database_url: String, lock_id: i64) -> Self {
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let task = tokio::task::spawn_blocking(move || {
            let mut connection = PgConnection::establish(&database_url)
                .expect("PostgreSQL test advisory lock connection should establish");
            connection
                .batch_execute(&format!("SELECT pg_advisory_lock({lock_id});"))
                .expect("PostgreSQL test advisory lock should acquire");
            let _ = started_tx.send(());
            release_rx
                .recv()
                .expect("PostgreSQL test advisory lock release should arrive");
            connection
                .batch_execute(&format!("SELECT pg_advisory_unlock({lock_id});"))
                .expect("PostgreSQL test advisory lock should release");
        });
        started_rx
            .await
            .expect("PostgreSQL test advisory lock holder should start");
        Self {
            release: Some(release_tx),
            task,
        }
    }

    pub async fn release(mut self) {
        self.release
            .take()
            .expect("PostgreSQL test advisory lock release should be single-use")
            .send(())
            .expect("PostgreSQL test advisory lock holder should remain alive");
        self.task
            .await
            .expect("PostgreSQL test advisory lock task should join");
    }
}

impl TestDatabase {
    pub fn reset_dedicated_postgres_schema(database_url: &str, expected_database_name: &str) {
        let mut connection = PgConnection::establish(database_url)
            .expect("dedicated postgres smoke database should be reachable");
        let database_name = diesel::sql_query("SELECT current_database()::text AS name")
            .get_result::<DatabaseNameRow>(&mut connection)
            .expect("postgres database name should query")
            .name;
        assert_eq!(database_name, expected_database_name);
        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("postgres smoke schema should reset");
    }

    pub fn reset_dedicated_postgres17_schema(
        database_url: &str,
        expected_database_name: &str,
        expected_user_name: &str,
    ) -> String {
        let mut connection = PgConnection::establish(database_url)
            .expect("dedicated PostgreSQL 17 boundary database should be reachable");
        let identity = diesel::sql_query(
            "SELECT current_database()::text AS database_name, \
                    current_user::text AS user_name, \
                    current_setting('server_version_num')::text AS server_version_num",
        )
        .get_result::<PostgresIdentityRow>(&mut connection)
        .expect("dedicated PostgreSQL 17 boundary identity should query");
        assert_eq!(identity.database_name, expected_database_name);
        assert_eq!(identity.user_name, expected_user_name);
        let version_number = identity
            .server_version_num
            .parse::<u32>()
            .expect("PostgreSQL server_version_num should be numeric");
        assert_eq!(
            version_number / 10_000,
            17,
            "boundary database must be PG17"
        );
        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL 17 boundary schema should reset");
        identity.server_version_num
    }

    pub async fn new_sqlite(file_name: &str, pool_size: u32, config: DatabaseIoConfig) -> Self {
        let temp_dir = tempfile::tempdir().expect("async test database directory should create");
        let db_url = temp_dir
            .path()
            .join(file_name)
            .to_string_lossy()
            .into_owned();
        let startup = StartupDatabaseConnection::establish(&db_url, config.sqlite_busy_timeout())
            .expect("async test startup database should establish");
        drop(startup);
        let runtime = Arc::new(
            DatabaseRuntime::connect(&db_url, pool_size, config, Arc::clone(test_id_generator()))
                .await
                .expect("async test database runtime should connect"),
        );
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

    pub async fn new_postgres(database_url: &str) -> Self {
        Self::new_postgres_with_config(
            database_url,
            DEFAULT_TEST_DATABASE_POOL_SIZE,
            DatabaseIoConfig::default(),
        )
        .await
    }

    pub async fn new_postgres_with_config(
        database_url: &str,
        pool_size: u32,
        config: DatabaseIoConfig,
    ) -> Self {
        let startup =
            StartupDatabaseConnection::establish(database_url, config.sqlite_busy_timeout())
                .expect("test PostgreSQL startup database should establish");
        drop(startup);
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
        Self {
            inner: Arc::new(TestDatabaseInner {
                _temp_dir: None,
                db_url: database_url.to_string(),
                runtime,
            }),
        }
    }

    pub fn runtime(&self) -> Arc<DatabaseRuntime> {
        Arc::clone(&self.inner.runtime)
    }

    pub fn database_url(&self) -> &str {
        &self.inner.db_url
    }

    pub fn startup_connection(&self) -> StartupDatabaseConnection {
        StartupDatabaseConnection::establish(
            &self.inner.db_url,
            DatabaseIoConfig::default().sqlite_busy_timeout(),
        )
        .unwrap_or_else(|error| panic!("test startup connection should establish: {error}"))
    }

    pub async fn execute_unbounded_fixture_batch(&self, statement: impl Into<String>) {
        let database_url = self.inner.db_url.clone();
        let statement = statement.into();
        tokio::task::spawn_blocking(move || {
            let mut connection = StartupDatabaseConnection::establish(
                &database_url,
                DatabaseIoConfig::default().sqlite_busy_timeout(),
            )
            .expect("scale fixture startup connection should establish");
            match connection.backend_mut() {
                StartupDatabaseBackend::Postgres(connection) => connection
                    .batch_execute(&statement)
                    .expect("PostgreSQL scale fixture should load"),
                StartupDatabaseBackend::Sqlite(connection) => connection
                    .batch_execute(&statement)
                    .expect("SQLite scale fixture should load"),
            }
        })
        .await
        .expect("scale fixture blocking task should join");
    }

    pub async fn execute_sqlite_batch(&self, statement: impl Into<String>) -> crate::DbResult<()> {
        let statement = statement.into();
        self.inner
            .runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let RuntimeConnection::Sqlite(connection) = connection else {
                        return Err(crate::error::PersistenceError::InternalServerError(Some(
                            "SQLite test fixture used with a non-SQLite runtime".to_string(),
                        )));
                    };
                    diesel_async::SimpleAsyncConnection::batch_execute(
                        &mut **connection,
                        &statement,
                    )
                    .await
                    .map_err(|error| {
                        crate::error::PersistenceError::DatabaseFatal(Some(format!(
                            "SQLite test fixture statement failed: {error}"
                        )))
                    })
                })
            })
            .await
    }

    pub async fn insert_request_record_fixture(&self, record_id: i64) {
        assert!(record_id > 0 && record_id <= 0xffff_ffff_ffff);
        let statement = format!(
            "INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, upstream_outcome, status, terminal_stage,
                visibility, error_code, error_http_status, error_summary,
                error_summary_truncated, error_summary_original_bytes,
                received_at, completed_at, total_duration_ms,
                actual_response_mode
             ) VALUES (
                {record_id}, '00000000-0000-0000-0000-{record_id:012x}',
                1, 'test-key', 'cyde', 'last', 'GENERATION', 'OPENAI',
                'UNKNOWN', 'POST', 'NOT_DISPATCHED', 'ERROR', 'parse',
                'not_visible', 'invalid_request_error', 400, 'invalid',
                FALSE, 7, 100, 110, 10, 'NOT_FORMED'
             )"
        );
        self.inner
            .runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    match connection {
                        RuntimeConnection::Postgres(connection) => {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query(statement),
                                &mut **connection,
                            )
                            .await
                            .map(|_| ())
                            .map_err(crate::error::PersistenceError::from)
                        }
                        RuntimeConnection::Sqlite(connection) => {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query(statement),
                                &mut **connection,
                            )
                            .await
                            .map(|_| ())
                            .map_err(crate::error::PersistenceError::from)
                        }
                    }
                })
            })
            .await
            .expect("RequestRecord repository fixture should insert");
    }

    pub async fn insert_model_rate_card_binding_fixture(&self, model_id: i64, rate_card_id: i64) {
        assert!(model_id > 0);
        assert!(rate_card_id > 0);
        self.execute_batch(format!(
            "INSERT INTO model_rate_card_binding (
                model_id, rate_card_id, revision, created_at, updated_at
             ) VALUES ({model_id}, {rate_card_id}, 0, 1, 1)"
        ))
        .await
        .expect("model Rate Card binding fixture should insert");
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

    pub fn sqlite_query_plan(&self, query: &str) -> Vec<String> {
        let mut connection = SqliteConnection::establish(&self.inner.db_url)
            .expect("SQLite query-plan connection should establish");
        diesel::sql_query(format!("EXPLAIN QUERY PLAN {query}"))
            .load::<SqliteQueryPlanRow>(&mut connection)
            .expect("SQLite query plan should load")
            .into_iter()
            .map(|row| row.detail)
            .collect()
    }

    pub fn postgres_query_plan(&self, query: &str) -> Vec<String> {
        let mut connection = PgConnection::establish(&self.inner.db_url)
            .expect("PostgreSQL query-plan connection should establish");
        diesel::sql_query(format!("EXPLAIN {query}"))
            .load::<PostgresQueryPlanRow>(&mut connection)
            .expect("PostgreSQL query plan should load")
            .into_iter()
            .map(|row| row.detail)
            .collect()
    }

    pub fn postgres_database_size_bytes(&self) -> u64 {
        let mut connection = PgConnection::establish(&self.inner.db_url)
            .expect("PostgreSQL database-size connection should establish");
        let bytes =
            diesel::sql_query("SELECT pg_database_size(current_database())::bigint AS bytes")
                .get_result::<PostgresDatabaseSizeRow>(&mut connection)
                .expect("PostgreSQL database size should query")
                .bytes;
        u64::try_from(bytes).expect("PostgreSQL database size should be non-negative")
    }
}

impl std::ops::Deref for TestDatabase {
    type Target = DatabaseRuntime;

    fn deref(&self) -> &Self::Target {
        self.inner.runtime.as_ref()
    }
}
