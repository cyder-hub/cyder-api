use std::{
    env,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    time::Duration,
};

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    migration::Migration,
    pg::Pg,
    sql_types::{BigInt, Text},
    sqlite::Sqlite,
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
use tempfile::TempDir;

const SQLITE_MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations/sqlite");
const SQLITE_BASELINE: EmbeddedMigrations = embed_migrations!("migrations/sqlite_clean");
const POSTGRES_MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations/postgres");
const POSTGRES_BASELINE: EmbeddedMigrations = embed_migrations!("migrations/postgres_clean");
const R72_VERSION: &str = "20260823090000";
const R73_VERSION: &str = "20260823180000";
const R74_VERSION: &str = "20260824090000";
const R75_VERSION: &str = "20260825090000";
const R76_VERSION: &str = "20260825180000";
const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r72_migration_test";
const REQUEST_ID: &str = "72a20000-0000-4000-8000-000000000072";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const SQLITE_ARCHIVED: &[&str] = &[
    "20250320062357",
    "20250702140210",
    "20260128233111",
    "20260203230221",
    "20260408090000",
    "20260410120000",
    "20260414090000",
    "20260417100000",
    "20260417120000",
    "20260417130000",
    "20260420120000",
    "20260421090000",
    "20260422120000",
    "20260423120000",
];
const POSTGRES_ARCHIVED: &[&str] = &[
    "20250320062357",
    "20250702140210",
    "20250710221420",
    "20250923220412",
    "20260128233111",
    "20260203230221",
    "20260408083622",
    "20260410120000",
    "20260414090000",
    "20260417100000",
    "20260417120000",
    "20260417130000",
    "20260420120000",
    "20260421090000",
    "20260422120000",
    "20260423120000",
];

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

fn open_sqlite(file_name: &str) -> (TempDir, SqliteConnection, String) {
    let directory = tempfile::tempdir().expect("temporary directory should create");
    let path = directory.path().join(file_name);
    let url = path.to_string_lossy().into_owned();
    let mut connection =
        SqliteConnection::establish(&url).expect("SQLite connection should establish");
    connection
        .batch_execute("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")
        .expect("SQLite pragmas should apply");
    (directory, connection, url)
}

fn record_sqlite_versions(connection: &mut SqliteConnection, versions: &[&str]) {
    for version in versions {
        diesel::sql_query("INSERT OR IGNORE INTO __diesel_schema_migrations (version) VALUES (?)")
            .bind::<Text, _>(*version)
            .execute(connection)
            .expect("archived SQLite migration version should record");
    }
}

fn record_postgres_versions(connection: &mut PgConnection, versions: &[&str]) {
    for version in versions {
        diesel::sql_query(
            "INSERT INTO __diesel_schema_migrations (version) VALUES ($1)
             ON CONFLICT (version) DO NOTHING",
        )
        .bind::<Text, _>(*version)
        .execute(connection)
        .expect("archived PostgreSQL migration version should record");
    }
}

fn migrate_sqlite_to_before_r72(
    connection: &mut SqliteConnection,
) -> (
    Box<dyn Migration<Sqlite>>,
    Box<dyn Migration<Sqlite>>,
    Box<dyn Migration<Sqlite>>,
    Box<dyn Migration<Sqlite>>,
    Box<dyn Migration<Sqlite>>,
    Box<dyn Migration<Sqlite>>,
) {
    connection
        .run_pending_migrations(SQLITE_BASELINE)
        .expect("SQLite clean baseline should run");
    record_sqlite_versions(connection, SQLITE_ARCHIVED);
    let mut pending = connection
        .pending_migrations(SQLITE_MIGRATIONS)
        .expect("SQLite migrations should load");
    pending.retain(|migration| migration.name().version().to_string().as_str() <= "20260830120000");
    let r52 = pending.pop().expect("R5.2 SQLite migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending.pop().expect("R5.1 SQLite migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending.pop().expect("R7.6 SQLite migration should exist");
    assert_eq!(r76.name().version().to_string(), R76_VERSION);
    let r75 = pending.pop().expect("R7.5 SQLite migration should exist");
    assert_eq!(r75.name().version().to_string(), R75_VERSION);
    let r74 = pending.pop().expect("R7.4 SQLite migration should exist");
    assert_eq!(r74.name().version().to_string(), R74_VERSION);
    let r73 = pending.pop().expect("R7.3 SQLite migration should exist");
    assert_eq!(r73.name().version().to_string(), R73_VERSION);
    let r72 = pending.pop().expect("R7.2 SQLite migration should exist");
    assert_eq!(r72.name().version().to_string(), R72_VERSION);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R7.2 should run");
    (r72, r73, r74, r75, r76, r51)
}

fn migrate_postgres_to_before_r72(
    connection: &mut PgConnection,
) -> (
    Box<dyn Migration<Pg>>,
    Box<dyn Migration<Pg>>,
    Box<dyn Migration<Pg>>,
    Box<dyn Migration<Pg>>,
    Box<dyn Migration<Pg>>,
    Box<dyn Migration<Pg>>,
) {
    connection
        .run_pending_migrations(POSTGRES_BASELINE)
        .expect("PostgreSQL clean baseline should run");
    record_postgres_versions(connection, POSTGRES_ARCHIVED);
    let mut pending = connection
        .pending_migrations(POSTGRES_MIGRATIONS)
        .expect("PostgreSQL migrations should load");
    pending.retain(|migration| migration.name().version().to_string().as_str() <= "20260830120000");
    let r52 = pending
        .pop()
        .expect("R5.2 PostgreSQL migration should exist");
    assert_eq!(r52.name().version().to_string(), "20260830120000");
    let r51 = pending
        .pop()
        .expect("R5.1 PostgreSQL migration should exist");
    assert_eq!(r51.name().version().to_string(), "20260830090000");
    let r76 = pending
        .pop()
        .expect("R7.6 PostgreSQL migration should exist");
    assert_eq!(r76.name().version().to_string(), R76_VERSION);
    let r75 = pending
        .pop()
        .expect("R7.5 PostgreSQL migration should exist");
    assert_eq!(r75.name().version().to_string(), R75_VERSION);
    let r74 = pending
        .pop()
        .expect("R7.4 PostgreSQL migration should exist");
    assert_eq!(r74.name().version().to_string(), R74_VERSION);
    let r73 = pending
        .pop()
        .expect("R7.3 PostgreSQL migration should exist");
    assert_eq!(r73.name().version().to_string(), R73_VERSION);
    let r72 = pending
        .pop()
        .expect("R7.2 PostgreSQL migration should exist");
    assert_eq!(r72.name().version().to_string(), R72_VERSION);
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R7.2 should run");
    (r72, r73, r74, r75, r76, r51)
}

fn populated_r71_sql() -> String {
    format!(
        r#"
        INSERT INTO manager_credential (
            manager_id, manager_subject, password_verifier, credential_epoch,
            created_at, updated_at
        ) VALUES (
            0, 'admin', 'retired-verifier',
            '018fa7d8-6a00-7c9a-8f7e-720000000001', 1, 1
        );
        INSERT INTO api_key (
            id, api_key_hash, key_prefix, key_last4, name, default_action,
            is_enabled, created_at, updated_at
        ) VALUES (1, 'r72-hash', 'cyde', 'last', 'R7.2 key', 'ALLOW', TRUE, 1, 1);
        INSERT INTO api_key_rollup_daily (
            api_key_id, day_bucket, request_count, total_input_tokens,
            total_output_tokens, total_reasoning_tokens, total_tokens,
            last_request_at, created_at, updated_at
        ) VALUES (1, 0, 1, 3, 5, 2, 8, 100, 1, 1);
        INSERT INTO api_key_rollup_monthly (
            api_key_id, month_bucket, request_count, total_input_tokens,
            total_output_tokens, total_reasoning_tokens, total_tokens,
            last_request_at, created_at, updated_at
        ) VALUES (1, 0, 1, 3, 5, 2, 8, 100, 1, 1);
        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms,
            actual_response_mode, downstream_http_status
        ) VALUES (
            72, '{REQUEST_ID}', 1, 'R7.2 key', 'cyde', 'last',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'SUCCESS',
            'downstream_send', 'headers_committed', 100, 101, 102, 1,
            'NON_STREAMING', 200
        );
        INSERT INTO request_evidence_envelope_receipt (
            request_id, request_record_id, schema_version, content_sha256,
            diagnostic_event_count, artifact_count, persisted_at
        ) VALUES ('{REQUEST_ID}', 72, 8, '{DIGEST}', 0, 0, 102);
        INSERT INTO metric_ingested_request_record VALUES (72, 100, 101, 103);
        INSERT INTO metric_request_rollup_minute (
            bucket_start_ms, scope_type, scope_id, scope_label,
            request_count, success_count, error_count, cancelled_count,
            time_to_first_response_body_sum_ms,
            time_to_first_response_body_count, ttft_sum_ms, ttft_count,
            total_latency_sum_ms, total_latency_count,
            input_tokens, output_tokens, reasoning_tokens, total_tokens,
            created_at, updated_at
        ) VALUES (0, 'global', 'global', NULL, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1,
                  3, 5, 2, 8, 1, 1);
        INSERT INTO metric_http_status_rollup_minute VALUES
            (0, 'global', 'global', 200, 1, 1, 1);
        "#
    )
}

fn sqlite_count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("SQLite count should query")
        .count
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("PostgreSQL count should query")
        .count
}

fn sqlite_business_tables(connection: &mut SqliteConnection) -> Vec<String> {
    diesel::sql_query(
        "SELECT name AS value FROM sqlite_master
         WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
           AND name <> '__diesel_schema_migrations' ORDER BY name",
    )
    .load::<TextRow>(connection)
    .expect("SQLite business table inventory should query")
    .into_iter()
    .map(|row| row.value)
    .collect()
}

fn assert_sqlite_final_schema(connection: &mut SqliteConnection) {
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('usage_fact')",
        ),
        25
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_record')
             WHERE name = 'upstream_outcome'",
        ),
        1
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_record')
             WHERE name IN (
                 'total_input_tokens', 'total_output_tokens', 'input_text_tokens',
                 'output_text_tokens', 'input_image_tokens', 'output_image_tokens',
                 'cache_read_tokens', 'cache_write_tokens', 'reasoning_tokens', 'total_tokens'
             )",
        ),
        0
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check",
        ),
        0
    );
}

fn assert_all_sqlite_business_rows_empty(connection: &mut SqliteConnection) {
    for table in sqlite_business_tables(connection) {
        let expected = i64::from(matches!(
            table.as_str(),
            "cost_analysis_projection_state" | "fx_rate_source_state"
        ));
        assert_eq!(
            sqlite_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM \"{table}\""),
            ),
            expected,
            "R7.2 must clear every business row from {table}; only later projection/source-state singletons are exempt"
        );
    }
}

fn parent_sql(record_id: i64, request_id: &str) -> String {
    format!(
        r#"
        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, provider_id, provider_key, provider_name,
            model_id, model_name, real_model_name, model_kind,
            source_id, source_profile_type, upstream_protocol,
            source_selection_reason, upstream_method, upstream_http_status,
            upstream_outcome, actual_response_mode, downstream_http_status,
            status, terminal_stage, visibility, received_at, completed_at,
            total_duration_ms, upstream_request_sent_after_ms
        ) VALUES (
            {record_id}, '{request_id}', 1, 'usage key', 'cyde', 'last',
            'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
            1, 'provider', 'Provider', 1, 'model', 'real-model', 'CHAT',
            1, 'OPENAI', 'OPENAI', 'protocol_match', 'POST', 200,
            'SUCCEEDED', 'NON_STREAMING', 200, 'SUCCESS', 'downstream_send',
            'headers_committed', 1000, 1001, 1, 0
        );
        "#
    )
}

fn fact_sql(record_id: i64, request_count: i64, output: i64, reasoning: i64) -> String {
    format!(
        r#"
        INSERT INTO usage_fact VALUES (
            {record_id}, 1, 1, 1, 1,
            7, 2, NULL, NULL, 3, 1, {output}, 1, {request_count}, 2,
            0, 2, 0, 2, {reasoning}, 1, NULL, NULL, NULL, NULL
        );
        "#
    )
}

#[test]
fn sqlite_r7_2_clean_and_populated_upgrade_are_equivalent_and_purge_business_rows() {
    let (_clean_dir, mut clean, clean_url) = open_sqlite("r72-clean.sqlite");
    drop(clean);
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish(
            &clean_url,
            Duration::from_secs(5),
        )
        .expect("application clean startup migration should run"),
    );
    clean = SqliteConnection::establish(&clean_url).unwrap();
    assert_sqlite_final_schema(&mut clean);
    assert_all_sqlite_business_rows_empty(&mut clean);
    let clean_tables = sqlite_business_tables(&mut clean);

    let (_upgrade_dir, mut upgrade, _) = open_sqlite("r72-upgrade.sqlite");
    let (r72, r73, r74, r75, r76, r51) = migrate_sqlite_to_before_r72(&mut upgrade);
    let tables_before = sqlite_business_tables(&mut upgrade);
    let migration_sql =
        include_str!("../migrations/sqlite/2026-08-23-090000_r72_usage_fact/up.sql")
            .to_ascii_uppercase();
    for table in &tables_before {
        assert!(
            migration_sql.contains(&format!("DELETE FROM {}", table.to_ascii_uppercase())),
            "SQLite purge inventory is missing {table}"
        );
    }
    upgrade.batch_execute(&populated_r71_sql()).unwrap();
    let migration_count_before = sqlite_count(
        &mut upgrade,
        "SELECT COUNT(*) AS count FROM __diesel_schema_migrations",
    );
    upgrade.run_migration(r72.as_ref()).unwrap();
    assert_all_sqlite_business_rows_empty(&mut upgrade);
    upgrade.run_migration(r73.as_ref()).unwrap();
    upgrade.run_migration(r74.as_ref()).unwrap();
    upgrade.run_migration(r75.as_ref()).unwrap();
    upgrade.run_migration(r76.as_ref()).unwrap();
    upgrade.run_migration(r51.as_ref()).unwrap();
    upgrade
        .run_pending_migrations(SQLITE_MIGRATIONS)
        .expect("remaining current SQLite migrations should run");
    assert_sqlite_final_schema(&mut upgrade);
    assert_all_sqlite_business_rows_empty(&mut upgrade);
    assert_eq!(sqlite_business_tables(&mut upgrade), clean_tables);
    assert_eq!(
        sqlite_count(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations",
        ),
        migration_count_before + 12
    );

    upgrade
        .batch_execute(
            "INSERT INTO manager_credential (
                 manager_id, manager_subject, password_verifier, credential_epoch,
                 created_at, updated_at
             ) VALUES (
                 0, 'admin', 'bootstrap-verifier',
                 '018fa7d8-6a00-7c9a-8f7e-720000000002', 1000, 1000
             );",
        )
        .expect("first-run manager bootstrap row should insert after the purge");
}

#[test]
fn sqlite_r7_2_usage_fact_constraints_reject_invalid_or_mutable_rows() {
    let (_dir, mut connection, url) = open_sqlite("r72-constraints.sqlite");
    drop(connection);
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish(&url, Duration::from_secs(5))
            .unwrap(),
    );
    connection = SqliteConnection::establish(&url).unwrap();
    connection
        .batch_execute("PRAGMA foreign_keys = ON;")
        .unwrap();
    for id in 1..=8 {
        connection
            .batch_execute(&parent_sql(
                id,
                &format!("72a20000-0000-4000-8000-{id:012x}"),
            ))
            .unwrap();
    }

    connection.batch_execute(&fact_sql(1, 1, 5, 2)).unwrap();
    assert!(connection.batch_execute(&fact_sql(1, 1, 5, 2)).is_err());
    assert!(
        connection
            .batch_execute("UPDATE usage_fact SET finality = 0 WHERE request_record_id = 1")
            .is_err()
    );
    assert!(connection.batch_execute(&fact_sql(2, 2, 5, 2)).is_err());
    assert!(connection.batch_execute(&fact_sql(3, 1, -1, 0)).is_err());
    assert!(connection.batch_execute(&fact_sql(4, 1, 1, 2)).is_err());
    assert!(
        connection
            .batch_execute(&fact_sql(5, 1, 5, 2).replace("7, 2", "7, 9"))
            .is_err()
    );
    assert!(
        connection
            .batch_execute(
                &fact_sql(6, 1, 5, 2)
                    .replace("7, 2, NULL, NULL, 3, 1", "7, NULL, NULL, NULL, 3, 1"),
            )
            .is_err(),
        "a known quantity without an evidence source must be rejected",
    );
    assert!(
        connection
            .batch_execute(
                &fact_sql(7, 1, 5, 2)
                    .replace("7, 2, NULL, NULL, 3, 1", "NULL, 2, NULL, NULL, 3, 1"),
            )
            .is_err(),
        "a known evidence source without a quantity must be rejected",
    );
    assert!(
        connection
            .batch_execute(&fact_sql(8, 1, 5, 2).replace(
                "0, 2, 0, 2, 2, 1, NULL, NULL, NULL, NULL",
                "0, 2, 0, 2, 2, 1, 11, 2, NULL, NULL",
            ))
            .is_err(),
        "a nullable non-applicable token parent must not bypass the image-input sum",
    );
}

#[tokio::test]
async fn sqlite_r7_2_repository_decodes_and_eager_loads_usage_facts() {
    use cyder_database::{
        DatabaseIoConfig, runtime::DatabaseRuntime, usage_fact::UsageFactRepository,
    };
    use cyder_domain::usage::{
        UsageDetail, UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
        UsageProducerProfile,
    };

    let (_dir, mut connection, url) = open_sqlite("r72-repository.sqlite");
    drop(connection);
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish(&url, Duration::from_secs(5))
            .unwrap(),
    );
    connection = SqliteConnection::establish(&url).unwrap();
    connection
        .batch_execute("PRAGMA foreign_keys = ON;")
        .unwrap();
    connection
        .batch_execute(&parent_sql(41, "72a20000-0000-4000-8000-000000000041"))
        .unwrap();
    connection
        .batch_execute(&parent_sql(42, "72a20000-0000-4000-8000-000000000042"))
        .unwrap();
    connection.batch_execute(&fact_sql(41, 1, 5, 2)).unwrap();
    drop(connection);

    let runtime = DatabaseRuntime::connect(
        &url,
        1,
        DatabaseIoConfig::default(),
        std::sync::Arc::new(cyder_domain::id::IdGenerator::new(0)),
    )
    .await
    .unwrap();
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    for (meter, quantity, source) in [
        (
            UsageMeter::TokenUncachedInput,
            7,
            UsageEvidenceSource::DerivedExact,
        ),
        (
            UsageMeter::TokenCacheRead,
            3,
            UsageEvidenceSource::ProviderReported,
        ),
        (
            UsageMeter::TokenOutput,
            5,
            UsageEvidenceSource::ProviderReported,
        ),
        (
            UsageMeter::ImageInputCount,
            0,
            UsageEvidenceSource::DerivedExact,
        ),
        (
            UsageMeter::ImageOutputCount,
            0,
            UsageEvidenceSource::DerivedExact,
        ),
    ] {
        observation.observe_meter(meter, quantity, source).unwrap();
    }
    observation
        .observe_detail(
            UsageDetail::ReasoningOutputTokens,
            2,
            UsageEvidenceSource::ProviderReported,
        )
        .unwrap();
    let expected = UsageFact::freeze(observation, UsageFinality::Final)
        .unwrap()
        .fact;

    assert_eq!(
        UsageFactRepository::load_for_request_record(&runtime, 41)
            .await
            .unwrap(),
        Some(expected.clone())
    );
    let eager = UsageFactRepository::load_for_request_records(&runtime, &[41, 42])
        .await
        .unwrap();
    assert_eq!(eager.len(), 1);
    assert_eq!(eager.get(&41), Some(&expected));
    assert!(!eager.contains_key(&42));
}

#[test]
fn r7_2_migration_is_explicitly_irreversible_without_backfill() {
    for (name, sql) in [
        (
            "SQLite",
            include_str!("../migrations/sqlite/2026-08-23-090000_r72_usage_fact/up.sql"),
        ),
        (
            "PostgreSQL",
            include_str!("../migrations/postgres/2026-08-23-090000_r72_usage_fact/up.sql"),
        ),
    ] {
        let upper = sql.to_ascii_uppercase();
        for required in [
            "USAGE_FACT",
            "UPSTREAM_OUTCOME",
            "REQUEST_COUNT_QUANTITY",
            "TOKEN_USAGE_GAP_COUNT",
        ] {
            assert!(
                upper.contains(required),
                "{name} migration misses {required}"
            );
        }
        assert!(!upper.contains("INSERT INTO USAGE_FACT SELECT"));
        assert!(!upper.contains("UPDATE USAGE_FACT"));
        for stem in [
            "TOKEN_UNCACHED_INPUT",
            "TOKEN_CACHE_WRITE",
            "TOKEN_CACHE_READ",
            "TOKEN_OUTPUT",
            "IMAGE_INPUT_COUNT",
            "IMAGE_OUTPUT_COUNT",
            "REASONING_OUTPUT_TOKENS",
            "IMAGE_INPUT_TOKENS",
            "IMAGE_OUTPUT_TOKENS",
        ] {
            assert!(
                upper.contains(&format!("{stem}_QUANTITY IS NOT NULL")),
                "{name} migration must make the known {stem} quantity branch boolean",
            );
            assert!(
                upper.contains(&format!("{stem}_SOURCE IS NOT NULL")),
                "{name} migration must require evidence for known {stem}",
            );
        }
        for parent in [
            "TOKEN_UNCACHED_INPUT_SOURCE",
            "TOKEN_CACHE_WRITE_SOURCE",
            "TOKEN_CACHE_READ_SOURCE",
        ] {
            assert!(
                upper.contains(&format!("COALESCE({parent} = 0, FALSE)")),
                "{name} image-input parent check must make nullable sources boolean",
            );
        }
    }
    assert!(
        !std::path::Path::new("migrations/sqlite/2026-08-23-090000_r72_usage_fact/down.sql")
            .exists()
    );
    assert!(
        !std::path::Path::new("migrations/postgres/2026-08-23-090000_r72_usage_fact/down.sql")
            .exists()
    );
}

#[test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
fn postgres_r7_2_clean_and_populated_upgrade_are_equivalent_and_purge_business_rows() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url).unwrap();
    let database_name = diesel::sql_query("SELECT current_database()::text AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value;
    assert_eq!(database_name, POSTGRES_DATABASE);
    let version = diesel::sql_query("SELECT current_setting('server_version_num') AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value
        .parse::<u32>()
        .unwrap();
    assert!((170_000..180_000).contains(&version));

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .unwrap();
    let result = catch_unwind(AssertUnwindSafe(|| {
        connection
            .run_pending_migrations(POSTGRES_BASELINE)
            .unwrap();
        record_postgres_versions(&mut connection, POSTGRES_ARCHIVED);
        connection
            .run_pending_migrations(POSTGRES_MIGRATIONS)
            .unwrap();
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = 'usage_fact'",
            ),
            25
        );

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .unwrap();
        let (r72, r73, r74, r75, r76, r51) = migrate_postgres_to_before_r72(&mut connection);
        connection.batch_execute(&populated_r71_sql()).unwrap();
        connection.run_migration(r72.as_ref()).unwrap();
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_record",
            ),
            0
        );
        connection.run_migration(r73.as_ref()).unwrap();
        connection.run_migration(r74.as_ref()).unwrap();
        connection.run_migration(r75.as_ref()).unwrap();
        connection.run_migration(r76.as_ref()).unwrap();
        connection.run_migration(r51.as_ref()).unwrap();
        assert_eq!(
            postgres_count(&mut connection, "SELECT COUNT(*) AS count FROM rate_card",),
            0
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM manager_credential",
            ),
            0
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM cost_analysis_request_projection",
            ),
            0
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM cost_analysis_projection_state",
            ),
            1
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM fx_rate_source_state",
            ),
            1
        );
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .unwrap();
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
