use std::env;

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
const R75_VERSION: &str = "20260825090000";
const R76_VERSION: &str = "20260825180000";
const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r75_migration_test";
const PROJECTION_SECONDARY_INDEX_COUNT: i64 = 17;
const REQUEST_ID: &str = "75a50000-0000-4000-8000-000000000075";
const CASCADE_REQUEST_ID: &str = "75a50000-0000-4000-8000-000000000076";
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

const PROJECTION_TABLES: &[&str] = &[
    "cost_analysis_request_projection",
    "cost_analysis_gap_projection",
    "cost_analysis_projection_state",
];
const RESET_TABLES: &[&str] = &[
    "request_diagnostic_source",
    "request_diagnostic_acl",
    "request_diagnostic_governance",
    "request_diagnostic_provider_key",
    "request_diagnostic_patch_evaluation",
    "request_diagnostic_patch_layer",
    "request_diagnostic_patch_rule",
    "request_diagnostic_patch_conflict",
    "request_diagnostic_transform_segment",
    "request_diagnostic_transform_issue",
    "request_diagnostic_truncation",
    "request_diagnostic_usage",
    "request_artifact",
    "request_evidence_envelope_receipt",
    "request_diagnostic_event",
    "usage_fact",
    "cost_fact_issue",
    "cost_fact_line",
    "cost_fact",
    "reported_cost_evidence",
    "metric_ingested_request_record",
    "metric_request_rollup_minute",
    "metric_http_status_rollup_minute",
    "api_key_rollup_daily",
    "api_key_rollup_monthly",
    "request_record",
];
const RETAINED_TABLES: &[&str] = &[
    "provider",
    "upstream_source",
    "model",
    "model_source_binding",
    "provider_api_key",
    "api_key",
    "api_key_acl_rule",
    "rate_card",
    "rate_card_version",
    "rate_card_price_band",
    "rate_card_price_item",
    "rate_card_tou_window",
    "model_rate_card_binding",
    "promotion",
    "manager_credential",
    "manager_totp_recovery_code",
    "manager_auth_instance",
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

fn open_sqlite(name: &str) -> (TempDir, SqliteConnection) {
    let directory = tempfile::tempdir().expect("temporary directory should create");
    let path = directory.path().join(name);
    let mut connection = SqliteConnection::establish(path.to_str().unwrap()).unwrap();
    connection
        .batch_execute("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")
        .unwrap();
    (directory, connection)
}

fn sqlite_count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .unwrap()
        .count
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .unwrap()
        .count
}

fn record_sqlite_versions(connection: &mut SqliteConnection) {
    for version in SQLITE_ARCHIVED {
        diesel::sql_query("INSERT OR IGNORE INTO __diesel_schema_migrations (version) VALUES (?)")
            .bind::<Text, _>(*version)
            .execute(connection)
            .unwrap();
    }
}

fn record_postgres_versions(connection: &mut PgConnection) {
    for version in POSTGRES_ARCHIVED {
        diesel::sql_query(
            "INSERT INTO __diesel_schema_migrations (version) VALUES ($1)
             ON CONFLICT (version) DO NOTHING",
        )
        .bind::<Text, _>(*version)
        .execute(connection)
        .unwrap();
    }
}

fn sqlite_to_r74(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection.run_pending_migrations(SQLITE_BASELINE).unwrap();
    record_sqlite_versions(connection);
    let mut pending = connection.pending_migrations(SQLITE_MIGRATIONS).unwrap();
    let r76_index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R76_VERSION)
        .expect("R7.6 SQLite migration should exist");
    pending.remove(r76_index);
    let index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R75_VERSION)
        .expect("R7.5 SQLite migration should exist");
    let r75 = pending.remove(index);
    pending.retain(|migration| migration.name().version().to_string().as_str() < R75_VERSION);
    connection.run_migrations(&pending).unwrap();
    r75
}

fn postgres_to_r74(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_BASELINE)
        .unwrap();
    record_postgres_versions(connection);
    let mut pending = connection.pending_migrations(POSTGRES_MIGRATIONS).unwrap();
    let r76_index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R76_VERSION)
        .expect("R7.6 PostgreSQL migration should exist");
    pending.remove(r76_index);
    let index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R75_VERSION)
        .expect("R7.5 PostgreSQL migration should exist");
    let r75 = pending.remove(index);
    pending.retain(|migration| migration.name().version().to_string().as_str() < R75_VERSION);
    connection.run_migrations(&pending).unwrap();
    r75
}

fn seed_retained_sql() -> String {
    format!(
        r#"
        INSERT INTO provider (
            id, provider_key, name, provider_api_key_mode,
            is_enabled, created_at, updated_at
        ) VALUES (10, 'r75-provider', 'R7.5 Provider', 'QUEUE', TRUE, 1, 1);
        INSERT INTO upstream_source (
            id, provider_id, profile_type, reported_cost_profile, base_url, use_proxy,
            chat_completions_enabled, embeddings_enabled, rerank_enabled,
            is_enabled, is_default, created_at, updated_at
        ) VALUES (11, 10, 'OPENAI_COMPATIBLE', 'NONE', 'https://r75.example/v1', FALSE,
                  TRUE, TRUE, FALSE, TRUE, TRUE, 1, 1);
        INSERT INTO model (
            id, provider_id, model_name, real_model_name, model_kind,
            source_selection_mode, is_enabled, created_at, updated_at
        ) VALUES (12, 10, 'r75-model', 'r75-real-model', 'CHAT',
                  'EXPLICIT', TRUE, 1, 1);
        INSERT INTO model_source_binding
            (model_id, source_id, is_default, created_at, updated_at)
        VALUES (12, 11, TRUE, 1, 1);
        INSERT INTO provider_api_key (
            id, provider_id, description, key_prefix, key_last4,
            deleted_at, is_enabled, created_at, updated_at
        ) VALUES (13, 10, 'retained tombstone', 'old', 'last', 1, FALSE, 1, 1);
        INSERT INTO api_key (
            id, api_key_hash, key_prefix, key_last4, name, default_action,
            is_enabled, created_at, updated_at
        ) VALUES (14, 'r75-hash', 'cyde', 'last', 'R7.5 key', 'ALLOW', TRUE, 1, 1);
        INSERT INTO api_key_acl_rule (
            id, api_key_id, effect, scope, provider_id, model_id,
            priority, is_enabled, created_at, updated_at
        ) VALUES (15, 14, 'ALLOW', 'MODEL', 10, 12, 0, TRUE, 1, 1);

        INSERT INTO rate_card VALUES
            (16, 'R7.5 retained card', 'r7.5 retained card', NULL,
             'CHAT', 'USD', 'ACTIVE', 0, 1, 1);
        INSERT INTO rate_card_version VALUES
            (17, 16, 1, 'PUBLISHED', 0, 100, 1, 1);
        INSERT INTO rate_card_price_band VALUES (18, 17, 0, 1, 1);
        INSERT INTO rate_card_price_item VALUES
            (19, 18, 'request.count', 5, 1, 'UPSTREAM_DISPATCHED', 1, 1);
        INSERT INTO rate_card_tou_window VALUES
            (20, 17, 1, 0, 60, 1000000, 1, 1);
        INSERT INTO model_rate_card_binding VALUES (12, 16, 0, 1, 1);
        INSERT INTO promotion VALUES
            (21, 'R7.5 promotion', NULL, 'PROVIDER', 10, NULL,
             900000, 1, 1000, 0, NULL, NULL, 1, 1);

        INSERT INTO manager_credential (
            manager_id, manager_subject, password_verifier, credential_epoch,
            created_at, updated_at
        ) VALUES (0, 'admin', 'retained-verifier', '{REQUEST_ID}', 1, 1);
        INSERT INTO manager_totp_recovery_code VALUES
            ('r750', 0, 'retained-code-verifier', 1);
        INSERT INTO manager_auth_instance (
            id, manager_id, manager_subject, current_refresh_jti,
            refresh_generation, session_version, signing_key_id, credential_epoch,
            created_at, last_rotated_at, idle_expires_at, absolute_expires_at
        ) VALUES (
            1, 0, 'admin', 'r75-refresh-jti', 1, 1, '{DIGEST}', '{REQUEST_ID}',
            1, 1, 2, 3
        );
        "#
    )
}

fn seed_request_derived_sql() -> String {
    format!(
        r#"
        INSERT INTO api_key_rollup_daily VALUES (14, 0, 1, 1, 0, 100, 1, 1);
        INSERT INTO api_key_rollup_monthly VALUES (14, 0, 1, 1, 0, 100, 1, 1);
        INSERT INTO request_record (
            record_id, request_id, api_key_id, api_key_name, api_key_prefix,
            api_key_last4, operation, downstream_protocol, stream_mode,
            downstream_method, provider_id, provider_key, provider_name,
            model_id, model_name, real_model_name, model_kind,
            source_id, source_profile_type, upstream_protocol,
            source_selection_reason, upstream_method, upstream_http_status,
            upstream_outcome, actual_response_mode, downstream_http_status,
            status, terminal_stage, visibility, received_at, completed_at,
            persisted_at, total_duration_ms, upstream_request_sent_after_ms
        ) VALUES (
            75, '{REQUEST_ID}', 14, 'R7.5 key', 'cyde', 'last',
            'GENERATION', 'OPENAI', 'NON_STREAMING', 'POST',
            10, 'r75-provider', 'R7.5 Provider',
            12, 'r75-model', 'r75-real-model', 'CHAT',
            11, 'OPENAI_COMPATIBLE', 'OPENAI', 'protocol_match', 'POST', 200,
            'SUCCEEDED', 'NON_STREAMING', 200, 'SUCCESS',
            'downstream_send', 'headers_committed', 100, 110, 111, 10, 1
        );
        INSERT INTO usage_fact (
            request_record_id, schema_version, billability, completeness, finality,
            request_count_quantity, request_count_source
        ) VALUES (75, 1, 1, 1, 1, 1, 2);
        INSERT INTO request_diagnostic_event VALUES
            (7501, '{REQUEST_ID}', 75, 1, 'USAGE', 'upstream_response',
             'USAGE_OBSERVATION_DEGRADED', 3, 1, 'safe', FALSE, 4);
        INSERT INTO request_diagnostic_usage VALUES (7501, 'MALFORMED_VALUE', 1);
        INSERT INTO request_artifact (
            request_record_id, artifact_kind, capture_outcome, partial_reason,
            failure_code, body_representation, storage_format, content_type,
            content_encoding, original_size_bytes, stored_size_bytes,
            content_sha256, object_sha256, storage_backend, object_key,
            object_state, captured_at, object_state_updated_at, last_verified_at
        ) VALUES (
            75, 'DOWNSTREAM_REQUEST', 'COMPLETE', NULL, NULL,
            'EXACT_APPLICATION_BODY_V1', 'GZIP_V1', 'JSON', 'IDENTITY',
            0, 20, '{DIGEST}', '{DIGEST}', 'LOCAL',
            'objects/v1/75/a5/{REQUEST_ID}/downstream-request.body.gz',
            'PRESENT', 105, 105, NULL
        );
        INSERT INTO request_evidence_envelope_receipt VALUES
            ('{REQUEST_ID}', 75, 10, '{DIGEST}', 1, 1, TRUE, 111);
        INSERT INTO metric_ingested_request_record VALUES (75, 100, 110, 112);
        INSERT INTO metric_request_rollup_minute (
            bucket_start_ms, scope_type, scope_id, scope_label,
            request_count, success_count, error_count, cancelled_count,
            time_to_first_response_body_sum_ms, time_to_first_response_body_count,
            ttft_sum_ms, ttft_count, total_latency_sum_ms, total_latency_count,
            token_uncached_input_sum, token_uncached_input_known_count,
            token_cache_write_sum, token_cache_write_known_count,
            token_cache_read_sum, token_cache_read_known_count,
            token_output_sum, token_output_known_count,
            request_meter_sum, request_meter_known_count,
            image_input_count_sum, image_input_count_known_count,
            image_output_count_sum, image_output_count_known_count,
            reasoning_output_tokens_sum, reasoning_output_tokens_known_count,
            image_input_tokens_sum, image_input_tokens_known_count,
            image_output_tokens_sum, image_output_tokens_known_count,
            usage_fact_count, usage_complete_count, usage_partial_count,
            usage_non_final_count, token_usage_gap_count, created_at, updated_at
        ) VALUES (
            0, 'global', 'global', NULL, 1, 1, 0, 0,
            0, 0, 0, 0, 10, 1,
            0, 0, 0, 0, 0, 0, 0, 0, 1, 1,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            1, 1, 0, 0, 0, 1, 1
        );
        INSERT INTO metric_http_status_rollup_minute VALUES
            (0, 'global', 'global', 200, 1, 1, 1);

        INSERT INTO cost_fact (
            id, request_record_id, revision, trigger, status,
            schema_version, engine_version, input_fingerprint, created_at
        ) VALUES (75, 75, 1, 'INITIAL', 'NOT_BILLABLE', 1, 1, '{DIGEST}', 112);
        INSERT INTO cost_fact_line VALUES (
            75, 0, 'request.count', 1, 'DERIVED_EXACT', 0, FALSE,
            5, 1, 'UPSTREAM_DISPATCHED', TRUE,
            NULL, NULL, NULL, 1000000, 1000000, 'USD', 5
        );
        INSERT INTO cost_fact_issue VALUES
            (75, 0, 'MISSING_USAGE', 'token.output', NULL, 'safe');
        INSERT INTO reported_cost_evidence (
            request_record_id, profile, state, details_truncated, observed_at
        ) VALUES (75, 'NONE', 'ABSENT', FALSE, 112);
        "#
    )
}

fn insert_projection_source(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(&format!(
            r#"
            INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, upstream_outcome, actual_response_mode,
                downstream_http_status, status, terminal_stage, visibility,
                received_at, completed_at, persisted_at, total_duration_ms
            ) VALUES (
                76, '{CASCADE_REQUEST_ID}', 14, 'R7.5 key', 'cyde', 'last',
                'MODELS_LIST', 'OPENAI', 'NON_STREAMING', 'GET',
                'NOT_DISPATCHED', 'NON_STREAMING', 200, 'SUCCESS',
                'downstream_send', 'headers_committed', 200, 201, 202, 1
            );
            INSERT INTO cost_analysis_request_projection (
                request_record_id, projection_epoch, source_fingerprint,
                source_cost_fact_revision, source_changed_at, projected_at,
                request_id, api_key_id, api_key_name, api_key_prefix, api_key_last4,
                downstream_protocol, request_status, upstream_dispatched,
                received_at, completed_at, cost_event_at,
                reported_profile, reported_state
            ) VALUES (
                76, 1, '{DIGEST}', 0, 202, 203,
                '{CASCADE_REQUEST_ID}', 14, 'R7.5 key', 'cyde', 'last',
                'OPENAI', 'SUCCESS', FALSE, 200, 201, 200, 'NONE', 'ABSENT'
            );
            INSERT INTO cost_analysis_gap_projection VALUES
                (76, 0, 1, 0, 'RATING_EVIDENCE_MISSING', NULL, NULL, 'safe');
            "#
        ))
        .unwrap();
}

fn assert_sqlite_schema(connection: &mut SqliteConnection) {
    for table in PROJECTION_TABLES {
        assert_eq!(
            sqlite_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM sqlite_master
                     WHERE type = 'table' AND name = '{table}'"
                ),
            ),
            1,
            "missing SQLite table {table}"
        );
    }
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM cost_analysis_projection_state
             WHERE id = 1 AND active_epoch = 1 AND mode = 'READY' AND health = 'HEALTHY'",
        ),
        1
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type = 'index' AND name LIKE 'idx_cost_analysis_%'",
        ),
        PROJECTION_SECONDARY_INDEX_COUNT
    );
    assert_eq!(
        sqlite_count(
            connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check"
        ),
        0
    );
}

fn assert_postgres_schema(connection: &mut PgConnection) {
    for table in PROJECTION_TABLES {
        assert_eq!(
            postgres_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM information_schema.tables
                     WHERE table_schema = current_schema() AND table_name = '{table}'"
                ),
            ),
            1,
            "missing PostgreSQL table {table}"
        );
    }
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM cost_analysis_projection_state
             WHERE id = 1 AND active_epoch = 1 AND mode = 'READY' AND health = 'HEALTHY'",
        ),
        1
    );
    assert_eq!(
        postgres_count(
            connection,
            "SELECT COUNT(*) AS count FROM pg_indexes
             WHERE schemaname = current_schema() AND indexname LIKE 'idx_cost_analysis_%'",
        ),
        PROJECTION_SECONDARY_INDEX_COUNT
    );
}

fn assert_sqlite_reset_and_retained(connection: &mut SqliteConnection) {
    for table in RESET_TABLES {
        assert_eq!(
            sqlite_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "R7.5 must reset SQLite {table}"
        );
    }
    for table in RETAINED_TABLES {
        assert_eq!(
            sqlite_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "R7.5 must retain SQLite {table}"
        );
    }
}

fn assert_postgres_reset_and_retained(connection: &mut PgConnection) {
    for table in RESET_TABLES {
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "R7.5 must reset PostgreSQL {table}"
        );
    }
    for table in RETAINED_TABLES {
        assert_eq!(
            postgres_count(
                connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            1,
            "R7.5 must retain PostgreSQL {table}"
        );
    }
}

fn assert_sqlite_append_only(connection: &mut SqliteConnection) {
    connection
        .batch_execute(&seed_request_derived_sql())
        .unwrap();
    for mutation in [
        "UPDATE cost_fact SET created_at = 113 WHERE id = 75",
        "DELETE FROM cost_fact WHERE id = 75",
        "UPDATE cost_fact_line SET amount_picos = 6 WHERE cost_fact_id = 75",
        "DELETE FROM cost_fact_line WHERE cost_fact_id = 75",
        "UPDATE cost_fact_issue SET safe_message = 'changed' WHERE cost_fact_id = 75",
        "DELETE FROM cost_fact_issue WHERE cost_fact_id = 75",
        "UPDATE reported_cost_evidence SET observed_at = 113 WHERE request_record_id = 75",
        "DELETE FROM reported_cost_evidence WHERE request_record_id = 75",
    ] {
        assert!(
            connection.batch_execute(mutation).is_err(),
            "SQLite append-only mutation succeeded: {mutation}"
        );
    }
}

fn assert_postgres_append_only(connection: &mut PgConnection) {
    connection
        .batch_execute(&seed_request_derived_sql())
        .unwrap();
    for mutation in [
        "UPDATE cost_fact SET created_at = 113 WHERE id = 75",
        "DELETE FROM cost_fact WHERE id = 75",
        "UPDATE cost_fact_line SET amount_picos = 6 WHERE cost_fact_id = 75",
        "DELETE FROM cost_fact_line WHERE cost_fact_id = 75",
        "UPDATE cost_fact_issue SET safe_message = 'changed' WHERE cost_fact_id = 75",
        "DELETE FROM cost_fact_issue WHERE cost_fact_id = 75",
        "UPDATE reported_cost_evidence SET observed_at = 113 WHERE request_record_id = 75",
        "DELETE FROM reported_cost_evidence WHERE request_record_id = 75",
    ] {
        assert!(
            connection
                .transaction::<(), diesel::result::Error, _>(|connection| {
                    connection.batch_execute(mutation)?;
                    Ok(())
                })
                .is_err(),
            "PostgreSQL append-only mutation succeeded: {mutation}"
        );
    }
}

#[test]
fn sqlite_r7_5_clean_populated_up_down_up_and_projection_contract() {
    let (_clean_dir, mut clean) = open_sqlite("r75-clean.sqlite");
    let clean_r75 = sqlite_to_r74(&mut clean);
    clean.run_migration(clean_r75.as_ref()).unwrap();
    assert_sqlite_schema(&mut clean);

    clean.revert_last_migration(SQLITE_MIGRATIONS).unwrap();
    for table in PROJECTION_TABLES {
        assert_eq!(
            sqlite_count(
                &mut clean,
                &format!(
                    "SELECT COUNT(*) AS count FROM sqlite_master
                     WHERE type = 'table' AND name = '{table}'"
                ),
            ),
            0
        );
    }
    clean.run_migration(clean_r75.as_ref()).unwrap();
    assert_sqlite_schema(&mut clean);

    let (_populated_dir, mut populated) = open_sqlite("r75-populated.sqlite");
    let r75 = sqlite_to_r74(&mut populated);
    populated.batch_execute(&seed_retained_sql()).unwrap();
    populated
        .batch_execute(&seed_request_derived_sql())
        .unwrap();
    populated.run_migration(r75.as_ref()).unwrap();
    assert_sqlite_schema(&mut populated);
    assert_sqlite_reset_and_retained(&mut populated);

    insert_projection_source(&mut populated);
    assert!(
        populated
            .batch_execute(
                "INSERT INTO cost_analysis_gap_projection VALUES
                 (76, 1, 2, 0, 'PROJECTION_INTEGRITY', NULL, NULL, NULL)"
            )
            .is_err(),
        "gap epoch must match its parent projection"
    );
    assert!(
        populated
            .batch_execute(
                "INSERT INTO cost_analysis_projection_state
                 (id, active_epoch, mode, health, updated_at)
                 VALUES (2, 1, 'READY', 'HEALTHY', 0)"
            )
            .is_err(),
        "projection state must remain a singleton"
    );
    populated
        .batch_execute("DELETE FROM request_record WHERE record_id = 76")
        .unwrap();
    assert_eq!(
        sqlite_count(
            &mut populated,
            "SELECT COUNT(*) AS count FROM cost_analysis_request_projection",
        ),
        0
    );
    assert_eq!(
        sqlite_count(
            &mut populated,
            "SELECT COUNT(*) AS count FROM cost_analysis_gap_projection",
        ),
        0
    );
    assert_sqlite_append_only(&mut populated);
}

#[test]
fn r7_5_migrations_have_equivalent_explicit_reset_schema_and_guard_contracts() {
    let sqlite = include_str!("../migrations/sqlite/2026-08-25-090000_r75_cost_analysis/up.sql")
        .to_ascii_uppercase();
    let postgres =
        include_str!("../migrations/postgres/2026-08-25-090000_r75_cost_analysis/up.sql")
            .to_ascii_uppercase();

    for table in PROJECTION_TABLES {
        let table = table.to_ascii_uppercase();
        assert!(sqlite.contains(&format!("CREATE TABLE {table}")));
        assert!(postgres.contains(&format!("CREATE TABLE {table}")));
    }
    for table in RESET_TABLES {
        let table = table.to_ascii_uppercase();
        assert!(sqlite.contains(&format!("DELETE FROM {table}")));
        assert!(postgres.contains(&table));
    }
    for retained in RETAINED_TABLES {
        let retained = retained.to_ascii_uppercase();
        assert!(!sqlite.contains(&format!("DELETE FROM {retained};")));
        assert!(!postgres.contains(&format!("    {retained},")));
    }
    for required in [
        "UQ_COST_ANALYSIS_PROJECTION_EPOCH_REVISION",
        "FK_COST_ANALYSIS_GAP_PARENT_REVISION",
        "IDX_COST_ANALYSIS_PROJECTION_TIME",
        "IDX_COST_ANALYSIS_PROJECTION_CURRENCY_TIME",
        "IDX_COST_ANALYSIS_PROJECTION_REVISION_AUDIT",
        "IDX_COST_ANALYSIS_GAP_CODE",
        "RATING_EVIDENCE_MISSING",
        "PROJECTION_INTEGRITY",
        "'READY', 'HEALTHY'",
    ] {
        assert!(sqlite.contains(required), "SQLite misses {required}");
        assert!(postgres.contains(required), "PostgreSQL misses {required}");
    }
    for trigger in [
        "COST_FACT_REJECT_DELETE",
        "COST_FACT_LINE_REJECT_DELETE",
        "COST_FACT_ISSUE_REJECT_DELETE",
        "REPORTED_COST_EVIDENCE_REJECT_DELETE",
    ] {
        assert!(
            sqlite.matches(trigger).count() >= 2,
            "SQLite must restore {trigger}"
        );
    }
    assert!(postgres.contains("TRUNCATE TABLE"));
    assert!(postgres.contains("RESTART IDENTITY"));
}

#[test]
#[ignore = "requires destructive dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
fn postgres_r7_5_clean_populated_reset_and_projection_contract() {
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
    let clean_r75 = postgres_to_r74(&mut connection);
    connection.run_migration(clean_r75.as_ref()).unwrap();
    assert_postgres_schema(&mut connection);
    connection
        .revert_last_migration(POSTGRES_MIGRATIONS)
        .unwrap();
    connection.run_migration(clean_r75.as_ref()).unwrap();
    assert_postgres_schema(&mut connection);

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .unwrap();
    let r75 = postgres_to_r74(&mut connection);
    connection.batch_execute(&seed_retained_sql()).unwrap();
    connection
        .batch_execute(&seed_request_derived_sql())
        .unwrap();
    connection.run_migration(r75.as_ref()).unwrap();
    assert_postgres_schema(&mut connection);
    assert_postgres_reset_and_retained(&mut connection);
    insert_projection_source(&mut connection);
    assert!(
        connection
            .transaction::<(), diesel::result::Error, _>(|connection| {
                connection.batch_execute(
                    "INSERT INTO cost_analysis_gap_projection VALUES
                     (76, 1, 2, 0, 'PROJECTION_INTEGRITY', NULL, NULL, NULL)",
                )?;
                Ok(())
            })
            .is_err()
    );
    connection
        .batch_execute("DELETE FROM request_record WHERE record_id = 76")
        .unwrap();
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM cost_analysis_gap_projection",
        ),
        0
    );
    assert_postgres_append_only(&mut connection);
}
