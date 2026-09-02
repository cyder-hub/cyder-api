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

const R54_REQUEST_RECORD_VERSION: &str = "20260831120000";
const R54_COST_PROJECTION_V2_VERSION: &str = "20260831130000";
const R54_POSTGRES_URL_ENV: &str = "CYDER_R54_POSTGRES_URL";
const R54_POSTGRES_DATABASE: &str = "cyder_r54_contract";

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

#[derive(QueryableByName)]
struct QueryPlanRow {
    #[diesel(sql_type = Text, column_name = detail)]
    value: String,
}

#[derive(QueryableByName)]
struct PostgresQueryPlanRow {
    #[diesel(sql_type = Text)]
    #[diesel(column_name = "QUERY PLAN")]
    detail: String,
}

fn count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("R5.4 SQLite count query should succeed")
        .count
}

fn text(connection: &mut SqliteConnection, sql: &str) -> String {
    diesel::sql_query(sql)
        .get_result::<TextRow>(connection)
        .expect("R5.4 SQLite text query should succeed")
        .value
}

fn query_plan(connection: &mut SqliteConnection, sql: &str) -> String {
    diesel::sql_query(sql)
        .load::<QueryPlanRow>(connection)
        .expect("R5.4 SQLite query plan should succeed")
        .into_iter()
        .map(|row| row.value)
        .collect::<Vec<_>>()
        .join("\n")
}

fn migrate_to_before_r54(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection
        .run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("SQLite clean baseline should run");
    record_sqlite_migration_versions(connection, SQLITE_ARCHIVED_UPGRADE_VERSIONS)
        .expect("SQLite archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(SQLITE_UPGRADE_MIGRATIONS)
        .expect("SQLite pending migrations should load");
    let r54_index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R54_REQUEST_RECORD_VERSION)
        .expect("R5.4 RequestRecord SQLite migration should exist");
    let mut r54_and_later = pending.split_off(r54_index);
    let r54 = r54_and_later.remove(0);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R5.4 should run");
    r54
}

fn migrate_to_before_cost_projection_v2(
    connection: &mut SqliteConnection,
) -> Box<dyn Migration<Sqlite>> {
    connection
        .run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("SQLite clean baseline should run");
    record_sqlite_migration_versions(connection, SQLITE_ARCHIVED_UPGRADE_VERSIONS)
        .expect("SQLite archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(SQLITE_UPGRADE_MIGRATIONS)
        .expect("SQLite pending migrations should load");
    let cost_v2_index = pending
        .iter()
        .position(|migration| {
            migration.name().version().to_string() == R54_COST_PROJECTION_V2_VERSION
        })
        .expect("R5.4 Cost projection V2 SQLite migration should exist");
    let mut cost_v2_and_later = pending.split_off(cost_v2_index);
    let cost_v2 = cost_v2_and_later.remove(0);
    assert_eq!(
        cost_v2.name().version().to_string(),
        R54_COST_PROJECTION_V2_VERSION
    );
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before Cost projection V2 should run");
    cost_v2
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("R5.4 PostgreSQL count query should succeed")
        .count
}

fn postgres_text(connection: &mut PgConnection, sql: &str) -> String {
    diesel::sql_query(sql)
        .get_result::<TextRow>(connection)
        .expect("R5.4 PostgreSQL text query should succeed")
        .value
}

fn migrate_postgres_to_before_r54(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_CLEAN_BASELINE_MIGRATIONS)
        .expect("PostgreSQL clean baseline should run");
    record_postgres_migration_versions(connection, POSTGRES_ARCHIVED_UPGRADE_VERSIONS)
        .expect("PostgreSQL archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(POSTGRES_UPGRADE_MIGRATIONS)
        .expect("PostgreSQL pending migrations should load");
    let r54_index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R54_REQUEST_RECORD_VERSION)
        .expect("R5.4 RequestRecord PostgreSQL migration should exist");
    let mut r54_and_later = pending.split_off(r54_index);
    let r54 = r54_and_later.remove(0);
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R5.4 should run");
    r54
}

fn migrate_postgres_to_before_cost_projection_v2(
    connection: &mut PgConnection,
) -> Box<dyn Migration<Pg>> {
    let mut pending = connection
        .pending_migrations(POSTGRES_UPGRADE_MIGRATIONS)
        .expect("PostgreSQL pending migrations should load");
    let cost_index = pending
        .iter()
        .position(|migration| {
            migration.name().version().to_string() == R54_COST_PROJECTION_V2_VERSION
        })
        .expect("R5.4 Cost projection V2 PostgreSQL migration should exist");
    let cost_v2 = pending.remove(cost_index);
    pending.retain(|migration| {
        migration.name().version().to_string().as_str() < R54_COST_PROJECTION_V2_VERSION
    });
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before Cost projection V2 should run");
    cost_v2
}

fn assert_postgres_column_budget(connection: &mut PgConnection) {
    for (table, expected) in [
        ("request_record", 57),
        ("request_record_url_snapshot", 10),
        ("cost_analysis_request_projection", 48),
        ("cost_analysis_usage_projection", 25),
        ("metric_request_rollup_minute", 41),
    ] {
        assert_eq!(
            postgres_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM information_schema.columns
                     WHERE table_schema = 'public' AND table_name = '{table}'"
                ),
            ),
            expected,
            "unexpected PostgreSQL column count for {table}"
        );
    }
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM (
                 SELECT table_name FROM information_schema.columns
                 WHERE table_schema = 'public'
                 GROUP BY table_name HAVING COUNT(*) > 64
             ) AS oversized"
        ),
        0,
        "every physical PostgreSQL table must remain within Diesel 64"
    );
}

fn assert_postgres_request_record_r54(connection: &mut PgConnection) {
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = 'public' AND table_name = 'request_record'"
        ),
        57
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM information_schema.columns
             WHERE table_schema = 'public' AND table_name = 'request_record_url_snapshot'"
        ),
        10
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count
             FROM request_record r
             JOIN request_record_url_snapshot u ON u.request_record_id = r.record_id
             WHERE r.record_id = 5401 AND r.logical_model_id = 15
               AND r.logical_model_name_snapshot = 'public-chat'
               AND r.logical_model_revision = 7
               AND r.upstream_request_sent_after_ms = 10
               AND r.first_token_after_ms = 40
               AND r.error_code = 'upstream_error'
               AND r.error_summary = 'failure'
               AND u.downstream_request_url = 'down'
               AND u.downstream_request_url_original_bytes = 4
               AND u.source_base_url = 'source'
               AND u.source_base_url_original_bytes = 6
               AND u.upstream_request_url = 'up'
               AND u.upstream_request_url_original_bytes = 2"
        ),
        1
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM pg_indexes
             WHERE schemaname = 'public' AND indexname = 'idx_request_record_logical_model_time'"
        ),
        1
    );
    connection
        .batch_execute("SET enable_seqscan = off;")
        .expect("PostgreSQL test planner should disable sequential scans");
    let plan = diesel::sql_query(
        "EXPLAIN SELECT record_id FROM request_record
         WHERE logical_model_id = 15
         ORDER BY received_at DESC, record_id DESC LIMIT 50",
    )
    .load::<PostgresQueryPlanRow>(connection)
    .expect("PostgreSQL Logical keyset plan should load")
    .into_iter()
    .map(|row| row.detail)
    .collect::<Vec<_>>()
    .join("\n");
    connection
        .batch_execute("RESET enable_seqscan;")
        .expect("PostgreSQL planner setting should reset");
    assert!(
        plan.contains("idx_request_record_logical_model_time"),
        "Logical keyset query must use the dedicated R5.4 index: {plan}"
    );
}

fn assert_postgres_cost_facts_unchanged(connection: &mut PgConnection) {
    for (table, id_column) in [
        ("request_record", "record_id"),
        ("usage_fact", "request_record_id"),
        ("cost_fact", "request_record_id"),
        ("reported_cost_evidence", "request_record_id"),
        ("request_evidence_envelope_receipt", "request_record_id"),
    ] {
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table} WHERE {id_column} = 5402")
            ),
            1,
            "{table} must survive the rebuildable PostgreSQL projection migration"
        );
    }
    assert_eq!(
        postgres_text(
            connection,
            "SELECT content_sha256 || '|' ||
                    (SELECT input_fingerprint FROM cost_fact WHERE request_record_id = 5402)
             AS value
             FROM request_evidence_envelope_receipt WHERE request_record_id = 5402"
        ),
        "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee|\
         cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
    );
}

fn assert_postgres_cost_projection_v2(connection: &mut PgConnection) {
    for (table, expected) in [
        ("cost_analysis_request_projection", 48),
        ("cost_analysis_usage_projection", 25),
        ("cost_analysis_gap_projection", 7),
    ] {
        assert_eq!(
            postgres_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM information_schema.columns
                     WHERE table_schema = 'public' AND table_name = '{table}'"
                )
            ),
            expected,
            "unexpected PostgreSQL column count for {table}"
        );
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "R5.4 migration must clear rebuildable {table} rows"
        );
    }
    assert_eq!(
        postgres_text(
            connection,
            "SELECT mode || '|' || health || '|' || last_safe_error_code AS value
             FROM cost_analysis_projection_state WHERE id = 1"
        ),
        "REBUILD_FAILED|DEGRADED|SCHEMA_UPGRADE_REBUILD_REQUIRED"
    );
    assert_postgres_cost_facts_unchanged(connection);
}

fn seed_pre_r54_request(connection: &mut impl SimpleConnection, false_value: &str) {
    connection
        .batch_execute(&format!(
            "INSERT INTO request_record (
                record_id, request_id, client_request_id,
                api_key_id, api_key_name, api_key_prefix, api_key_last4,
                client_ip, operation, downstream_protocol, stream_mode,
                downstream_method, downstream_request_url,
                downstream_request_url_truncated,
                downstream_request_url_original_bytes,
                requested_model_name, base_requested_model_name,
                resolved_patch_suffix, provider_id, provider_key, provider_name,
                model_id, model_name, real_model_name, model_kind,
                source_id, source_profile_type, source_base_url,
                source_base_url_truncated, source_base_url_original_bytes,
                upstream_protocol, source_selection_reason, provider_key_id,
                provider_key_prefix, provider_key_last4, upstream_method,
                upstream_request_url, upstream_request_url_truncated,
                upstream_request_url_original_bytes, upstream_http_status,
                upstream_outcome, status, terminal_stage, visibility,
                error_code, error_http_status, timeout_phase, retry_after_seconds,
                error_summary, error_summary_truncated,
                error_summary_original_bytes, received_at, completed_at,
                persisted_at, total_duration_ms, upstream_request_sent_after_ms,
                upstream_response_headers_after_ms,
                upstream_first_body_chunk_after_ms,
                first_response_body_after_ms, first_token_after_ms,
                max_upstream_response_idle_ms, actual_response_mode,
                downstream_http_status, logical_model_id,
                logical_model_name_snapshot, logical_model_revision
             ) VALUES (
                5401, '54000000-0000-4000-8000-000000000001', 'r54-client',
                54, 'R5.4 Key', 'cyder-r54', 'r054', '127.0.0.1',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'down', {false_value}, 4, 'public-chat-fast', 'public-chat', 'fast',
                11, 'provider', 'Provider', 12, 'physical-chat',
                'physical-chat-real', 'CHAT', 13, 'OPENAI', 'source', {false_value}, 6,
                'OPENAI', 'protocol_match', 14, 'pk-r54', 'r054', 'POST',
                'up', {false_value}, 2, 500, 'FAILED', 'ERROR', 'upstream_response',
                'not_visible', 'upstream_error', 502, NULL, NULL,
                'failure', {false_value}, 7, 1000, 1050, 1051, 50, 10, 20, 30, 30, 40, 5,
                'NOT_FORMED', NULL, 15, 'public-chat', 7
             );"
        ))
        .expect("pre-R5.4 RequestRecord should seed");
}

fn assert_upstream_url_without_source_is_rejected(
    connection: &mut impl SimpleConnection,
    false_value: &str,
) {
    connection
        .batch_execute(&format!(
            "INSERT INTO request_record (
                record_id, request_id,
                api_key_id, api_key_name, api_key_prefix, api_key_last4,
                operation, downstream_protocol, stream_mode, downstream_method,
                upstream_outcome, actual_response_mode, status, terminal_stage,
                visibility, error_code, error_http_status, error_summary,
                error_summary_truncated, error_summary_original_bytes,
                received_at, completed_at, persisted_at, total_duration_ms
             ) VALUES (
                5499, '54990000-0000-4000-8000-000000000099',
                54, 'R5.4 Key', 'cyder-r54', 'r099',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                'NOT_DISPATCHED', 'NOT_FORMED', 'ERROR', 'capability',
                'not_visible', 'catalog_unavailable', 503, 'failure',
                {false_value}, 7, 2000, 2000, 2001, 0
             );"
        ))
        .expect("source-free RequestRecord should seed");

    assert!(
        connection
            .batch_execute(&format!(
                "INSERT INTO request_record_url_snapshot (
                    request_record_id,
                    upstream_request_url,
                    upstream_request_url_truncated,
                    upstream_request_url_original_bytes
                 ) VALUES (5499, 'up', {false_value}, 2);"
            ))
            .is_err(),
        "upstream URL evidence must require a source snapshot"
    );

    connection
        .batch_execute("DELETE FROM request_record WHERE record_id = 5499;")
        .expect("source-free RequestRecord test row should clean up");
}

fn assert_r54_schema(connection: &mut SqliteConnection) {
    assert_eq!(
        count(
            connection,
            "SELECT CAST(ncol AS BIGINT) AS count FROM pragma_table_list
             WHERE schema = 'main' AND name = 'request_record'"
        ),
        57
    );
    assert_eq!(
        count(
            connection,
            "SELECT CAST(ncol AS BIGINT) AS count FROM pragma_table_list
             WHERE schema = 'main' AND name = 'request_record_url_snapshot'"
        ),
        10
    );
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_list
             WHERE schema = 'main' AND type IN ('table', 'virtual')
               AND name NOT LIKE 'sqlite_%' AND ncol > 64"
        ),
        0,
        "every physical SQLite table must remain within Diesel 64"
    );
    assert_eq!(
        count(
            connection,
            "SELECT CAST(ncol AS BIGINT) AS count FROM pragma_table_list
             WHERE schema = 'main' AND name = 'metric_request_rollup_minute'"
        ),
        41
    );
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'index' AND name IN (
                'idx_request_record_received_keyset',
                'idx_request_record_client_request_time',
                'idx_request_record_api_key_time',
                'idx_request_record_provider_time',
                'idx_request_record_model_time',
                'idx_request_record_source_time',
                'idx_request_record_provider_key_time',
                'idx_request_record_logical_model_time',
                'idx_request_record_status_time',
                'idx_request_record_operation_time',
                'idx_request_record_terminal_stage_time',
                'idx_request_record_error_code_time',
                'uq_request_record_request_id_record_id'
             )"
        ),
        13
    );
    assert!(
        query_plan(
            connection,
            "EXPLAIN QUERY PLAN SELECT record_id FROM request_record
             WHERE logical_model_id = 15
             ORDER BY received_at DESC, record_id DESC LIMIT 50"
        )
        .contains("idx_request_record_logical_model_time"),
        "Logical keyset query must use the dedicated R5.4 index"
    );
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'trigger' AND name IN (
                'request_record_reject_update',
                'request_record_url_snapshot_reject_update',
                'request_record_url_snapshot_validate_source'
             )"
        ),
        3
    );
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check"
        ),
        0
    );
}

fn assert_r54_row(connection: &mut SqliteConnection) {
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count
             FROM request_record r
             JOIN request_record_url_snapshot u
               ON u.request_record_id = r.record_id
             WHERE r.record_id = 5401
               AND r.logical_model_id = 15
               AND r.logical_model_name_snapshot = 'public-chat'
               AND r.logical_model_revision = 7
               AND r.upstream_request_sent_after_ms = 10
               AND r.first_token_after_ms = 40
               AND r.error_code = 'upstream_error'
               AND r.error_summary = 'failure'
               AND u.downstream_request_url = 'down'
               AND u.downstream_request_url_original_bytes = 4
               AND u.source_base_url = 'source'
               AND u.source_base_url_original_bytes = 6
               AND u.upstream_request_url = 'up'
               AND u.upstream_request_url_original_bytes = 2"
        ),
        1
    );
}

fn seed_pre_cost_projection_v2(
    connection: &mut impl SimpleConnection,
    false_value: &str,
    true_value: &str,
) {
    connection
        .batch_execute(&format!(
            "INSERT INTO request_record (
                record_id, request_id, client_request_id,
                api_key_id, api_key_name, api_key_prefix, api_key_last4,
                client_ip, operation, downstream_protocol, stream_mode,
                downstream_method, requested_model_name, base_requested_model_name,
                resolved_patch_suffix, logical_model_id,
                logical_model_name_snapshot, logical_model_revision,
                provider_id, provider_key, provider_name, model_id, model_name,
                real_model_name, model_kind, source_id, source_profile_type,
                upstream_protocol, source_selection_reason, provider_key_id,
                provider_key_prefix, provider_key_last4, upstream_method,
                upstream_http_status, upstream_outcome, actual_response_mode,
                downstream_http_status, status, terminal_stage, visibility,
                error_code, error_http_status, timeout_phase, retry_after_seconds,
                error_summary, error_summary_truncated,
                error_summary_original_bytes, received_at, completed_at,
                persisted_at, total_duration_ms, upstream_request_sent_after_ms,
                upstream_response_headers_after_ms,
                upstream_first_body_chunk_after_ms,
                first_response_body_after_ms, first_token_after_ms,
                max_upstream_response_idle_ms
             ) VALUES (
                5402, '54000000-0000-4000-8000-000000000002', 'r54-cost-v2',
                54, 'R5.4 Key', 'cyder-r54', 'r054', '127.0.0.1',
                'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
                'public-chat-fast', 'public-chat', 'fast', 15,
                'public-chat', 7, 11, 'provider', 'Provider', 12,
                'physical-chat', 'physical-chat-real', 'CHAT', 13,
                'OPENAI', 'OPENAI', 'protocol_match', 14, 'pk-r54', 'r054',
                'POST', 500, 'FAILED', 'NOT_FORMED', NULL, 'ERROR',
                'upstream_response', 'not_visible', 'upstream_error', 502,
                NULL, NULL, 'failure', {false_value}, 7, 1000, 1050, 1051, 50,
                10, 20, 30, 30, 40, 5
             );
             INSERT INTO request_record_url_snapshot (
                request_record_id,
                downstream_request_url, downstream_request_url_truncated,
                downstream_request_url_original_bytes,
                source_base_url, source_base_url_truncated,
                source_base_url_original_bytes,
                upstream_request_url, upstream_request_url_truncated,
                upstream_request_url_original_bytes
             ) VALUES (5402, 'down', {false_value}, 4, 'source', {false_value}, 6, 'up', {false_value}, 2);
             INSERT INTO usage_fact (
                request_record_id, schema_version, billability, completeness,
                finality, request_count_quantity, request_count_source
             ) VALUES (5402, 1, 1, 1, 1, 1, 2);
             INSERT INTO cost_fact (
                id, request_record_id, billing_mode, non_billable_reason,
                status, schema_version, engine_version, input_fingerprint,
                created_at
             ) VALUES (
                5402, 5402, 'METERED', 'COUNT_TOKENS', 'NOT_BILLABLE',
                2, 1,
                'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc',
                1052
             );
             INSERT INTO reported_cost_evidence (
                request_record_id, profile, state, amount_picos, raw_scalar,
                json_path, details_json, details_original_size_bytes,
                details_sha256, details_truncated, error_code, observed_at
             ) VALUES (
                5402, 'NONE', 'ABSENT', NULL, NULL, NULL, NULL, NULL,
                NULL, {false_value}, NULL, 1050
             );
             INSERT INTO request_evidence_envelope_receipt (
                request_id, request_record_id, schema_version, content_sha256,
                diagnostic_event_count, artifact_count, usage_fact_present,
                cost_fact_present, credit_settlement_present,
                credit_transaction_count, persisted_at
             ) VALUES (
                '54000000-0000-4000-8000-000000000002', 5402, 11,
                'eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee',
                0, 0, {true_value}, {true_value}, {false_value}, 0, 1051
             );
             INSERT INTO cost_analysis_request_projection (
                request_record_id, projection_epoch, source_fingerprint,
                source_changed_at, projected_at, request_id, api_key_id,
                api_key_name, api_key_prefix, api_key_last4,
                downstream_protocol, request_status, upstream_dispatched,
                received_at, completed_at, cost_event_at,
                reported_profile, reported_state
             ) VALUES (
                5402, 1,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                1052, 1060, '54000000-0000-4000-8000-000000000002',
                54, 'R5.4 Key', 'cyder-r54', 'r054', 'OPENAI', 'ERROR', {true_value},
                1000, 1050, 1010, 'NONE', 'ABSENT'
             );
             INSERT INTO cost_analysis_gap_projection (
                request_record_id, ordinal, projection_epoch, code, meter,
                rule_id, safe_message
             ) VALUES (
                5402, 0, 1, 'USAGE_EVIDENCE_MISSING', NULL, NULL, NULL
             );"
        ))
        .expect("pre-V2 Cost projection aggregate and facts should seed");
}

fn assert_cost_projection_facts_unchanged(connection: &mut SqliteConnection) {
    for (table, id_column) in [
        ("request_record", "record_id"),
        ("usage_fact", "request_record_id"),
        ("cost_fact", "request_record_id"),
        ("reported_cost_evidence", "request_record_id"),
        ("request_evidence_envelope_receipt", "request_record_id"),
    ] {
        assert_eq!(
            count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table} WHERE {id_column} = 5402")
            ),
            1,
            "{table} must survive the rebuildable projection migration"
        );
    }
    assert_eq!(
        text(
            connection,
            "SELECT content_sha256 || '|' ||
                    (SELECT input_fingerprint FROM cost_fact WHERE request_record_id = 5402)
             AS value
             FROM request_evidence_envelope_receipt WHERE request_record_id = 5402"
        ),
        "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee|\
         cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
    );
}

fn assert_cost_projection_v2_upgrade_state(connection: &mut SqliteConnection) {
    assert_eq!(
        count(
            connection,
            "SELECT CAST(ncol AS BIGINT) AS count FROM pragma_table_list
             WHERE schema = 'main' AND name = 'cost_analysis_request_projection'"
        ),
        48
    );
    assert_eq!(
        count(
            connection,
            "SELECT CAST(ncol AS BIGINT) AS count FROM pragma_table_list
             WHERE schema = 'main' AND name = 'cost_analysis_usage_projection'"
        ),
        25
    );
    assert_eq!(
        count(
            connection,
            "SELECT CAST(ncol AS BIGINT) AS count FROM pragma_table_list
             WHERE schema = 'main' AND name = 'cost_analysis_gap_projection'"
        ),
        7
    );
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count FROM cost_analysis_request_projection"
        ),
        0
    );
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count FROM cost_analysis_usage_projection"
        ),
        0
    );
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count FROM cost_analysis_gap_projection"
        ),
        0
    );
    assert_eq!(
        text(
            connection,
            "SELECT mode || '|' || health || '|' || last_safe_error_code AS value
             FROM cost_analysis_projection_state WHERE id = 1"
        ),
        "REBUILD_FAILED|DEGRADED|SCHEMA_UPGRADE_REBUILD_REQUIRED"
    );
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_table_list
             WHERE schema = 'main' AND type IN ('table', 'virtual')
               AND name NOT LIKE 'sqlite_%' AND ncol > 64"
        ),
        0
    );
    assert_eq!(
        count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check"
        ),
        0
    );
    assert_cost_projection_facts_unchanged(connection);
}

#[test]
fn r54_sqlite_request_record_url_snapshot_clean_and_up_down_up_are_lossless() {
    let (_clean_dir, mut clean) = open_test_sqlite_connection("r54-clean.sqlite");
    run_sqlite_migrations(&mut clean).expect("clean SQLite R5.4 chain should run");
    assert_r54_schema(&mut clean);
    assert_upstream_url_without_source_is_rejected(&mut clean, "0");

    let (_upgrade_dir, mut upgrade) = open_test_sqlite_connection("r54-upgrade.sqlite");
    let r54 = migrate_to_before_r54(&mut upgrade);
    seed_pre_r54_request(&mut upgrade, "0");

    upgrade
        .run_migration(r54.as_ref())
        .expect("R5.4 SQLite migration should run");
    assert_r54_schema(&mut upgrade);
    assert_r54_row(&mut upgrade);
    assert_upstream_url_without_source_is_rejected(&mut upgrade, "0");
    assert!(
        upgrade
            .batch_execute(
                "UPDATE request_record_url_snapshot
                 SET downstream_request_url = 'changed'
                 WHERE request_record_id = 5401;"
            )
            .is_err(),
        "URL snapshot must reject UPDATE"
    );

    upgrade
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R5.4 SQLite migration should revert");
    assert_eq!(
        count(
            &mut upgrade,
            "SELECT CAST(ncol AS BIGINT) AS count FROM pragma_table_list
             WHERE schema = 'main' AND name = 'request_record'"
        ),
        66
    );
    assert_eq!(
        count(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'table' AND name = 'request_record_url_snapshot'"
        ),
        0
    );
    assert_eq!(
        text(
            &mut upgrade,
            "SELECT downstream_request_url || '|' || source_base_url || '|'
                    || upstream_request_url || '|' || error_summary AS value
             FROM request_record WHERE record_id = 5401"
        ),
        "down|source|up|failure"
    );
    assert_eq!(
        count(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM request_record
             WHERE record_id = 5401 AND upstream_request_sent_after_ms = 10
               AND first_token_after_ms = 40 AND logical_model_id = 15"
        ),
        1
    );

    upgrade
        .run_migration(r54.as_ref())
        .expect("R5.4 SQLite migration should run again");
    assert_r54_schema(&mut upgrade);
    assert_r54_row(&mut upgrade);
    upgrade
        .batch_execute("DELETE FROM request_record WHERE record_id = 5401;")
        .expect("retention-style parent delete should succeed");
    assert_eq!(
        count(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM request_record_url_snapshot
             WHERE request_record_id = 5401"
        ),
        0,
        "parent delete must cascade to URL snapshot"
    );
}

#[test]
fn r54_sqlite_cost_projection_v2_up_down_up_clears_only_rebuildable_rows() {
    let (_upgrade_dir, mut upgrade) = open_test_sqlite_connection("r54-cost-projection-v2.sqlite");
    let cost_v2 = migrate_to_before_cost_projection_v2(&mut upgrade);
    seed_pre_cost_projection_v2(&mut upgrade, "0", "1");
    assert_cost_projection_facts_unchanged(&mut upgrade);
    assert_eq!(
        count(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM cost_analysis_request_projection"
        ),
        1
    );
    assert_eq!(
        count(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM cost_analysis_gap_projection"
        ),
        1
    );

    upgrade
        .run_migration(cost_v2.as_ref())
        .expect("R5.4 Cost projection V2 SQLite migration should run");
    assert_cost_projection_v2_upgrade_state(&mut upgrade);

    upgrade
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R5.4 Cost projection V2 SQLite migration should revert");
    assert_eq!(
        count(
            &mut upgrade,
            "SELECT CAST(ncol AS BIGINT) AS count FROM pragma_table_list
             WHERE schema = 'main' AND name = 'cost_analysis_request_projection'"
        ),
        63
    );
    assert_eq!(
        count(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'table' AND name = 'cost_analysis_usage_projection'"
        ),
        0
    );
    assert_eq!(
        count(
            &mut upgrade,
            "SELECT COUNT(*) AS count FROM cost_analysis_request_projection"
        ),
        0
    );
    assert_cost_projection_facts_unchanged(&mut upgrade);

    upgrade
        .run_migration(cost_v2.as_ref())
        .expect("R5.4 Cost projection V2 SQLite migration should retry");
    assert_cost_projection_v2_upgrade_state(&mut upgrade);
}

#[test]
#[ignore = "requires a destructive dedicated PostgreSQL 17 CYDER_R54_POSTGRES_URL database"]
fn r54_postgres_contract() {
    let database_url = env::var(R54_POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{R54_POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R5.4 database should be reachable");
    assert_eq!(
        postgres_text(&mut connection, "SELECT current_database()::text AS value"),
        R54_POSTGRES_DATABASE
    );
    let version = postgres_text(
        &mut connection,
        "SELECT current_setting('server_version_num') AS value",
    )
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
        run_postgres_migrations(&mut connection)
            .expect("clean PostgreSQL R5.4 migration chain should run");
        assert_postgres_column_budget(&mut connection);
        assert_upstream_url_without_source_is_rejected(&mut connection, "FALSE");

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL RequestRecord phase should reset");
        let r54 = migrate_postgres_to_before_r54(&mut connection);
        seed_pre_r54_request(&mut connection, "FALSE");
        connection
            .run_migration(r54.as_ref())
            .expect("R5.4 PostgreSQL RequestRecord migration should run");
        assert_postgres_request_record_r54(&mut connection);
        assert_upstream_url_without_source_is_rejected(&mut connection, "FALSE");
        assert!(
            connection
                .batch_execute(
                    "UPDATE request_record_url_snapshot
                     SET downstream_request_url = 'changed'
                     WHERE request_record_id = 5401;"
                )
                .is_err(),
            "PostgreSQL URL snapshot must reject UPDATE"
        );

        connection
            .revert_last_migration(POSTGRES_UPGRADE_MIGRATIONS)
            .expect("R5.4 PostgreSQL RequestRecord migration should revert");
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = 'public' AND table_name = 'request_record'"
            ),
            66
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.tables
                 WHERE table_schema = 'public'
                   AND table_name = 'request_record_url_snapshot'"
            ),
            0
        );
        assert_eq!(
            postgres_text(
                &mut connection,
                "SELECT downstream_request_url || '|' || source_base_url || '|'
                        || upstream_request_url || '|' || error_summary AS value
                 FROM request_record WHERE record_id = 5401"
            ),
            "down|source|up|failure"
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_record
                 WHERE record_id = 5401 AND upstream_request_sent_after_ms = 10
                   AND first_token_after_ms = 40 AND logical_model_id = 15"
            ),
            1
        );

        connection
            .run_migration(r54.as_ref())
            .expect("R5.4 PostgreSQL RequestRecord migration should retry");
        assert_postgres_request_record_r54(&mut connection);
        connection
            .batch_execute("DELETE FROM request_record WHERE record_id = 5401;")
            .expect("retention-style PostgreSQL parent delete should succeed");
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_record_url_snapshot
                 WHERE request_record_id = 5401"
            ),
            0,
            "PostgreSQL parent delete must cascade to URL snapshot"
        );

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL Cost projection phase should reset");
        let r54 = migrate_postgres_to_before_r54(&mut connection);
        connection
            .run_migration(r54.as_ref())
            .expect("R5.4 PostgreSQL RequestRecord migration should prepare Cost phase");
        let cost_v2 = migrate_postgres_to_before_cost_projection_v2(&mut connection);
        seed_pre_cost_projection_v2(&mut connection, "FALSE", "TRUE");
        assert_postgres_cost_facts_unchanged(&mut connection);
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM cost_analysis_request_projection"
            ),
            1
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM cost_analysis_gap_projection"
            ),
            1
        );

        connection
            .run_migration(cost_v2.as_ref())
            .expect("R5.4 Cost projection V2 PostgreSQL migration should run");
        assert_postgres_cost_projection_v2(&mut connection);
        connection
            .revert_last_migration(POSTGRES_UPGRADE_MIGRATIONS)
            .expect("R5.4 Cost projection V2 PostgreSQL migration should revert");
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = 'public'
                   AND table_name = 'cost_analysis_request_projection'"
            ),
            63
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.tables
                 WHERE table_schema = 'public'
                   AND table_name = 'cost_analysis_usage_projection'"
            ),
            0
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM cost_analysis_request_projection"
            ),
            0
        );
        assert_postgres_cost_facts_unchanged(&mut connection);

        connection
            .run_migration(cost_v2.as_ref())
            .expect("R5.4 Cost projection V2 PostgreSQL migration should retry");
        assert_postgres_cost_projection_v2(&mut connection);
        assert_postgres_column_budget(&mut connection);
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
