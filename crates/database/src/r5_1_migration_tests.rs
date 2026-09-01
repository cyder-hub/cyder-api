use super::{
    POSTGRES_ARCHIVED_UPGRADE_VERSIONS, POSTGRES_CLEAN_BASELINE_MIGRATIONS,
    POSTGRES_UPGRADE_MIGRATIONS, SQLITE_ARCHIVED_UPGRADE_VERSIONS,
    SQLITE_CLEAN_BASELINE_MIGRATIONS, SQLITE_UPGRADE_MIGRATIONS, open_test_sqlite_connection,
    record_postgres_migration_versions, record_sqlite_migration_versions, run_postgres_migrations,
    run_sqlite_migrations,
};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    migration::Migration,
    pg::Pg,
    sql_types::{BigInt, Text},
    sqlite::Sqlite,
};
use diesel_migrations::MigrationHarness;
use std::{
    env,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
};

const R51_VERSION: &str = "20260830090000";
const R52_VERSION: &str = "20260830120000";
const POSTGRES_URL_ENV: &str = "CYDER_R51_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r51_migration_test";
const DIRECT_REQUEST_ID: &str = "51a00000-0000-4000-8000-000000000001";
const LOGICAL_REQUEST_ID: &str = "51a00000-0000-4000-8000-000000000002";
const INVALID_REQUEST_ID: &str = "51a00000-0000-4000-8000-000000000003";
const V11_DIGEST: &str = "51aa51aa51aa51aa51aa51aa51aa51aa51aa51aa51aa51aa51aa51aa51aa51aa";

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

fn count_sqlite(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("SQLite count query should succeed")
        .count
}

fn count_postgres(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("PostgreSQL count query should succeed")
        .count
}

fn migrate_sqlite_to_before_r51(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection
        .run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("SQLite clean baseline should run");
    record_sqlite_migration_versions(connection, SQLITE_ARCHIVED_UPGRADE_VERSIONS)
        .expect("SQLite archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(SQLITE_UPGRADE_MIGRATIONS)
        .expect("SQLite pending migrations should load");
    super::retain_pending_migrations_through(&mut pending, R52_VERSION);
    let r52 = pending.pop().expect("R5.2 SQLite migration should exist");
    assert_eq!(r52.name().version().to_string(), R52_VERSION);
    let r51 = pending.pop().expect("R5.1 SQLite migration should exist");
    assert_eq!(r51.name().version().to_string(), R51_VERSION);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R5.1 should run");
    r51
}

fn migrate_postgres_to_before_r51(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_CLEAN_BASELINE_MIGRATIONS)
        .expect("PostgreSQL clean baseline should run");
    record_postgres_migration_versions(connection, POSTGRES_ARCHIVED_UPGRADE_VERSIONS)
        .expect("PostgreSQL archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(POSTGRES_UPGRADE_MIGRATIONS)
        .expect("PostgreSQL pending migrations should load");
    super::retain_pending_migrations_through(&mut pending, R52_VERSION);
    let r52 = pending
        .pop()
        .expect("R5.2 PostgreSQL migration should exist");
    assert_eq!(r52.name().version().to_string(), R52_VERSION);
    let r51 = pending
        .pop()
        .expect("R5.1 PostgreSQL migration should exist");
    assert_eq!(r51.name().version().to_string(), R51_VERSION);
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R5.1 should run");
    r51
}

fn pre_r51_fixture_sql() -> String {
    format!(
        r#"
        INSERT INTO provider (
            id, provider_key, name, provider_api_key_mode, is_enabled, created_at, updated_at
        ) VALUES (20, 'r51-provider', 'R5.1 Provider', 'QUEUE', TRUE, 1, 1);
        INSERT INTO model (
            id, provider_id, model_name, real_model_name, model_kind,
            source_selection_mode, billing_mode, is_enabled, created_at, updated_at
        ) VALUES
            (30, 20, 'direct-model', 'direct-real', 'CHAT', 'EXPLICIT', 'METERED', TRUE, 1, 1),
            (31, 20, 'logical-target', 'logical-real', 'CHAT', 'EXPLICIT', 'METERED', TRUE, 1, 1);
        INSERT INTO api_key (
            id, api_key_hash, key_prefix, key_last4, name, default_action,
            is_enabled, created_at, updated_at
        ) VALUES (10, 'r51-key-hash', 'cyde', 'r051', 'R5.1 key', 'DENY', TRUE, 1, 1);
        INSERT INTO api_key_acl_rule (
            id, api_key_id, effect, scope, provider_id, model_id, priority,
            is_enabled, description, created_at, updated_at
        ) VALUES
            (40, 10, 'ALLOW', 'PROVIDER', 20, NULL, 0, TRUE, 'provider rule', 1, 1),
            (41, 10, 'DENY', 'MODEL', NULL, 30, 1, TRUE, 'model rule', 1, 1);
        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, upstream_outcome, actual_response_mode,
            downstream_http_status, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms
        ) VALUES (
            50, '{DIRECT_REQUEST_ID}', 10, 'R5.1 key', 'cyde', 'r051',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 'NOT_DISPATCHED',
            'NON_STREAMING', 200, 'SUCCESS', 'downstream_send', 'headers_committed',
            100, 110, 111, 10
        );
        INSERT INTO request_evidence_envelope_receipt (
            request_id, request_record_id, schema_version, content_sha256,
            diagnostic_event_count, artifact_count, usage_fact_present,
            cost_fact_present, credit_settlement_present, credit_transaction_count,
            persisted_at
        ) VALUES (
            '{DIRECT_REQUEST_ID}', 50, 11, '{V11_DIGEST}', 0, 0,
            FALSE, FALSE, FALSE, 0, 111
        );
        "#
    )
}

fn valid_logical_request_sql() -> String {
    format!(
        r#"
        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, logical_model_id, logical_model_name_snapshot,
            logical_model_revision, upstream_outcome, actual_response_mode,
            downstream_http_status, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms
        ) VALUES (
            51, '{LOGICAL_REQUEST_ID}', 10, 'R5.1 key', 'cyde', 'r051',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 61, 'Public.Alias', 0,
            'NOT_DISPATCHED', 'NON_STREAMING', 200, 'SUCCESS', 'downstream_send',
            'headers_committed', 200, 210, 211, 10
        );
        "#
    )
}

fn invalid_partial_logical_request_sql() -> String {
    format!(
        r#"
        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, logical_model_id, upstream_outcome, actual_response_mode,
            downstream_http_status, status, terminal_stage, visibility,
            received_at, completed_at, persisted_at, total_duration_ms
        ) VALUES (
            52, '{INVALID_REQUEST_ID}', 10, 'R5.1 key', 'cyde', 'r051',
            'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET', 61,
            'NOT_DISPATCHED', 'NON_STREAMING', 200, 'SUCCESS', 'downstream_send',
            'headers_committed', 300, 310, 311, 10
        );
        "#
    )
}

fn exercise_r51_constraints(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(
            "UPDATE request_evidence_envelope_receipt SET schema_version = 12;
             UPDATE request_evidence_envelope_receipt SET schema_version = 11;",
        )
        .expect("R5.1 receipt constraint should admit both V11 and V12");
    assert!(
        connection
            .batch_execute("UPDATE request_evidence_envelope_receipt SET schema_version = 13;")
            .is_err(),
        "R5.1 receipt constraint must reject unknown schema versions"
    );

    connection
        .batch_execute(
            "INSERT INTO logical_model (
                id, name, description, model_kind, target_model_id,
                is_enabled, revision, created_at, updated_at
             ) VALUES (60, 'Public.Alias', 'public alias', 'CHAT', 31, FALSE, 0, 1, 1);",
        )
        .expect("valid disabled Logical Model should insert");
    assert!(
        connection
            .batch_execute(
                "INSERT INTO logical_model (
                    id, name, model_kind, target_model_id,
                    is_enabled, revision, created_at, updated_at
                 ) VALUES (61, 'Public.Alias', 'CHAT', 31, TRUE, 0, 1, 1);"
            )
            .is_err(),
        "disabled Logical Model must still occupy its active name"
    );
    assert!(
        connection
            .batch_execute(
                "INSERT INTO logical_model (
                    id, name, model_kind, target_model_id,
                    is_enabled, revision, created_at, updated_at
                 ) VALUES (62, 'bad/name', 'CHAT', 31, TRUE, 0, 1, 1);"
            )
            .is_err(),
        "invalid Logical Model name must be rejected"
    );
    connection
        .batch_execute(
            "UPDATE logical_model SET deleted_at = 2, updated_at = 2 WHERE id = 60;
             INSERT INTO logical_model (
                id, name, model_kind, target_model_id,
                is_enabled, revision, created_at, updated_at
             ) VALUES
                (61, 'Public.Alias', 'CHAT', 31, TRUE, 0, 2, 2),
                (62, 'public.Alias', 'CHAT', 31, TRUE, 0, 2, 2);",
        )
        .expect("soft deletion should release the exact case-sensitive name");
    assert!(
        connection
            .batch_execute(
                "INSERT INTO api_key_acl_rule (
                    id, api_key_id, effect, scope, provider_id, model_id,
                    logical_model_id, priority, is_enabled, created_at, updated_at
                 ) VALUES (42, 10, 'ALLOW', 'LOGICAL_MODEL', 20, NULL, 61, 2, TRUE, 2, 2);"
            )
            .is_err(),
        "Logical ACL must reject a provider_id"
    );
    connection
        .batch_execute(
            "INSERT INTO api_key_acl_rule (
                id, api_key_id, effect, scope, provider_id, model_id,
                logical_model_id, priority, is_enabled, created_at, updated_at
             ) VALUES (42, 10, 'ALLOW', 'LOGICAL_MODEL', NULL, NULL, 61, 2, TRUE, 2, 2);",
        )
        .expect("valid Logical ACL should insert");
    assert!(
        connection
            .batch_execute("DELETE FROM logical_model WHERE id = 61;")
            .is_err(),
        "Logical ACL foreign key must restrict deleting its Logical Model"
    );
    connection
        .batch_execute(&valid_logical_request_sql())
        .expect("all-present Logical snapshot should insert");
    assert!(
        connection
            .batch_execute(&invalid_partial_logical_request_sql())
            .is_err(),
        "partial Logical snapshot must be rejected"
    );
}

fn assert_sqlite_preserved(connection: &mut SqliteConnection) {
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM api_key_acl_rule
             WHERE id IN (40, 41) AND scope IN ('PROVIDER', 'MODEL')"
        ),
        2
    );
    assert_eq!(
        count_sqlite(
            connection,
            &format!(
                "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt
                 WHERE request_id = '{DIRECT_REQUEST_ID}' AND request_record_id = 50
                   AND schema_version = 11 AND content_sha256 = '{V11_DIGEST}'"
            )
        ),
        1
    );
    assert_eq!(
        count_sqlite(
            connection,
            "SELECT COUNT(*) AS count FROM request_record
             WHERE record_id = 50 AND logical_model_id IS NULL
               AND logical_model_name_snapshot IS NULL AND logical_model_revision IS NULL"
        ),
        1
    );
}

fn assert_postgres_preserved(connection: &mut PgConnection) {
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM api_key_acl_rule
             WHERE id IN (40, 41) AND scope IN ('PROVIDER', 'MODEL')"
        ),
        2
    );
    assert_eq!(
        count_postgres(
            connection,
            &format!(
                "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt
                 WHERE request_id = '{DIRECT_REQUEST_ID}' AND request_record_id = 50
                   AND schema_version = 11 AND content_sha256 = '{V11_DIGEST}'"
            )
        ),
        1
    );
    assert_eq!(
        count_postgres(
            connection,
            "SELECT COUNT(*) AS count FROM request_record
             WHERE record_id = 50 AND logical_model_id IS NULL
               AND logical_model_name_snapshot IS NULL AND logical_model_revision IS NULL"
        ),
        1
    );
}

#[test]
fn sqlite_r51_clean_upgrade_and_populated_up_down_up_are_lossless() {
    let (_clean_dir, mut clean) = open_test_sqlite_connection("r51-clean.sqlite");
    run_sqlite_migrations(&mut clean).expect("clean SQLite R5.1 chain should run");
    assert_eq!(
        count_sqlite(
            &mut clean,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'table' AND name = 'logical_model'"
        ),
        1
    );

    let (_upgrade_dir, mut upgrade) = open_test_sqlite_connection("r51-upgrade.sqlite");
    let r51 = migrate_sqlite_to_before_r51(&mut upgrade);
    upgrade
        .batch_execute(&pre_r51_fixture_sql())
        .expect("populated SQLite pre-R5.1 fixture should seed");
    upgrade
        .run_migration(r51.as_ref())
        .expect("R5.1 SQLite migration should run");
    assert_sqlite_preserved(&mut upgrade);
    exercise_r51_constraints(&mut upgrade);

    upgrade
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R5.1 SQLite migration should revert");
    assert_eq!(
        count_sqlite(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM api_key_acl_rule WHERE id IN (40, 41)"
        ),
        2
    );
    assert_eq!(
        count_sqlite(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt
             WHERE schema_version = 11"
        ),
        1
    );
    assert_eq!(
        count_sqlite(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM pragma_table_info('request_record')
             WHERE name LIKE 'logical_model%'"
        ),
        0
    );

    upgrade
        .run_migration(r51.as_ref())
        .expect("R5.1 SQLite migration should run again");
    assert_sqlite_preserved(&mut upgrade);
}

#[test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_R51_POSTGRES_URL database"]
fn postgres_r51_clean_upgrade_and_populated_up_down_up_are_lossless() {
    let database_url = env::var(POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R5.1 database should be reachable");
    let database_name = diesel::sql_query("SELECT current_database()::text AS value")
        .get_result::<TextRow>(&mut connection)
        .expect("PostgreSQL database name should query")
        .value;
    assert_eq!(database_name, POSTGRES_DATABASE);
    let version = diesel::sql_query("SELECT current_setting('server_version_num') AS value")
        .get_result::<TextRow>(&mut connection)
        .expect("PostgreSQL version should query")
        .value
        .parse::<u32>()
        .expect("PostgreSQL version should be numeric");
    assert!(
        (170_000..180_000).contains(&version),
        "PostgreSQL 17 required"
    );

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should reset");
    let result = catch_unwind(AssertUnwindSafe(|| {
        run_postgres_migrations(&mut connection).expect("clean PostgreSQL R5.1 chain should run");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.tables
                 WHERE table_schema = current_schema() AND table_name = 'logical_model'"
            ),
            1
        );

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL populated phase should reset");
        let r51 = migrate_postgres_to_before_r51(&mut connection);
        connection
            .batch_execute(&pre_r51_fixture_sql())
            .expect("populated PostgreSQL pre-R5.1 fixture should seed");
        connection
            .run_migration(r51.as_ref())
            .expect("R5.1 PostgreSQL migration should run");
        assert_postgres_preserved(&mut connection);
        exercise_r51_constraints(&mut connection);

        connection
            .revert_last_migration(POSTGRES_UPGRADE_MIGRATIONS)
            .expect("R5.1 PostgreSQL migration should revert");
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM api_key_acl_rule WHERE id IN (40, 41)"
            ),
            2
        );
        assert_eq!(
            count_postgres(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_evidence_envelope_receipt
                 WHERE schema_version = 11"
            ),
            1
        );
        connection
            .run_migration(r51.as_ref())
            .expect("R5.1 PostgreSQL migration should run again");
        assert_postgres_preserved(&mut connection);
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
