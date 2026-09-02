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
    sql_types::{BigInt, Integer, Nullable, Text},
    sqlite::Sqlite,
};
use diesel_migrations::MigrationHarness;
use sha2::{Digest, Sha256};
use std::{
    env,
    panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
};

const R84_VERSION: &str = "20260902090000";
const R84_POSTGRES_URL_ENV: &str = "CYDER_R84_POSTGRES_URL";
const R84_POSTGRES_DATABASE: &str = "cyder_r84_transform_diagnostics_test";
const SQLITE_UP: &str = include_str!(
    "../migrations/sqlite/2026-09-02-090000_r84_transform_diagnostics_query_indexes/up.sql"
);
const SQLITE_DOWN: &str = include_str!(
    "../migrations/sqlite/2026-09-02-090000_r84_transform_diagnostics_query_indexes/down.sql"
);
const POSTGRES_UP: &str = include_str!(
    "../migrations/postgres/2026-09-02-090000_r84_transform_diagnostics_query_indexes/up.sql"
);
const POSTGRES_DOWN: &str = include_str!(
    "../migrations/postgres/2026-09-02-090000_r84_transform_diagnostics_query_indexes/down.sql"
);

const INDEXES: [(&str, &[(&str, bool)]); 5] = [
    (
        "idx_req_record_protocol_pair_time",
        &[
            ("downstream_protocol", false),
            ("upstream_protocol", false),
            ("received_at", true),
            ("record_id", true),
        ],
    ),
    (
        "idx_req_diag_event_record_kind",
        &[
            ("request_record_id", false),
            ("kind", false),
            ("event_id", false),
        ],
    ),
    (
        "idx_req_diag_segment_outcome_segment",
        &[
            ("highest_outcome", false),
            ("segment", false),
            ("event_id", false),
        ],
    ),
    (
        "idx_req_diag_issue_outcome_action_reason",
        &[
            ("outcome", false),
            ("action", false),
            ("reason_code", false),
            ("failure_origin", false),
            ("segment", false),
            ("event_id", false),
        ],
    ),
    (
        "idx_req_diag_issue_reason_segment",
        &[
            ("reason_code", false),
            ("segment", false),
            ("event_id", false),
        ],
    ),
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

#[derive(QueryableByName)]
struct SqliteIndexColumnRow {
    #[diesel(sql_type = Integer)]
    seqno: i32,
    #[diesel(sql_type = Nullable<Text>)]
    name: Option<String>,
    #[diesel(sql_type = Integer)]
    desc: i32,
    #[diesel(sql_type = Integer)]
    key: i32,
}

fn sqlite_count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("R8.4 SQLite count query should succeed")
        .count
}

fn sqlite_text(connection: &mut SqliteConnection, sql: &str) -> String {
    diesel::sql_query(sql)
        .get_result::<TextRow>(connection)
        .expect("R8.4 SQLite text query should succeed")
        .value
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("R8.4 PostgreSQL count query should succeed")
        .count
}

fn postgres_text(connection: &mut PgConnection, sql: &str) -> String {
    diesel::sql_query(sql)
        .get_result::<TextRow>(connection)
        .expect("R8.4 PostgreSQL text query should succeed")
        .value
}

fn migrate_sqlite_to_before_r84(connection: &mut SqliteConnection) -> Box<dyn Migration<Sqlite>> {
    connection
        .run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("SQLite clean baseline should run");
    record_sqlite_migration_versions(connection, SQLITE_ARCHIVED_UPGRADE_VERSIONS)
        .expect("SQLite archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(SQLITE_UPGRADE_MIGRATIONS)
        .expect("SQLite pending migrations should load");
    let index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R84_VERSION)
        .expect("R8.4 SQLite migration should exist");
    let r84 = pending.remove(index);
    pending.retain(|migration| migration.name().version().to_string().as_str() < R84_VERSION);
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before R8.4 should run");
    r84
}

fn migrate_postgres_to_before_r84(connection: &mut PgConnection) -> Box<dyn Migration<Pg>> {
    connection
        .run_pending_migrations(POSTGRES_CLEAN_BASELINE_MIGRATIONS)
        .expect("PostgreSQL clean baseline should run");
    record_postgres_migration_versions(connection, POSTGRES_ARCHIVED_UPGRADE_VERSIONS)
        .expect("PostgreSQL archived versions should be recorded");
    let mut pending = connection
        .pending_migrations(POSTGRES_UPGRADE_MIGRATIONS)
        .expect("PostgreSQL pending migrations should load");
    let index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == R84_VERSION)
        .expect("R8.4 PostgreSQL migration should exist");
    let r84 = pending.remove(index);
    pending.retain(|migration| migration.name().version().to_string().as_str() < R84_VERSION);
    connection
        .run_migrations(&pending)
        .expect("PostgreSQL migrations before R8.4 should run");
    r84
}

fn seed_populated_state(connection: &mut impl SimpleConnection) {
    connection
        .batch_execute(
            "INSERT INTO request_record (
                record_id, request_id, api_key_id, api_key_name, api_key_prefix,
                api_key_last4, operation, downstream_protocol, stream_mode,
                downstream_method, upstream_outcome, actual_response_mode, status,
                terminal_stage, visibility, error_code, error_http_status,
                error_summary, error_summary_truncated, error_summary_original_bytes,
                received_at, completed_at, persisted_at, total_duration_ms
             ) VALUES (
                8401, '84010000-0000-4000-8000-000000000001',
                84, 'R8.4 Key', 'cyder-r84', 'r084', 'GENERATION', 'OPENAI',
                'UNKNOWN', 'POST', 'NOT_DISPATCHED', 'NOT_FORMED', 'ERROR',
                'parse', 'not_visible', 'invalid_request_error', 400,
                'invalid', FALSE, 7, 1000, 1010, 1011, 10
             );
             INSERT INTO request_diagnostic_event (
                event_id, request_id, request_record_id, sequence, scope, stage,
                kind, event_schema_version, occurred_after_ms, summary,
                summary_truncated, summary_original_bytes
             ) VALUES
                (8401, '84010000-0000-4000-8000-000000000001', 8401, 1,
                 'TRANSFORM', 'transform', 'TRANSFORM_SEGMENT_SUMMARIZED', 3,
                 1, 'segment', FALSE, 7),
                (8402, '84010000-0000-4000-8000-000000000001', 8401, 2,
                 'TRANSFORM', 'transform', 'TRANSFORM_ISSUE_GROUPED', 3,
                 2, 'issue', FALSE, 5);
             INSERT INTO request_diagnostic_transform_segment (
                event_id, segment, total_fact_count, internal_retained_count,
                internal_dropped_count, issue_group_retained_count,
                omitted_fatal_issue_fact_count, omitted_reject_issue_fact_count,
                omitted_major_loss_issue_fact_count,
                omitted_observation_degraded_issue_fact_count,
                omitted_minor_loss_issue_fact_count, passthrough_count,
                lossless_count, controlled_loss_minor_count,
                controlled_loss_major_count, explicit_reject_count,
                fatal_error_count, observation_degraded_count, highest_outcome
             ) VALUES (
                8401, 'REQUEST', 2, 2, 0, 1, 0, 0, 0, 0, 0,
                0, 0, 2, 0, 0, 0, 0, 'CONTROLLED_LOSS_MINOR'
             );
             INSERT INTO request_diagnostic_transform_issue (
                event_id, segment, phase, semantic_unit, outcome, action,
                reason_code, occurrence_count, first_internal_sequence,
                failure_origin
             ) VALUES (
                8402, 'REQUEST', 'REQUEST_ENCODE', 'TOP_K_PARAMETER',
                'CONTROLLED_LOSS_MINOR', 'DROP', 'UNSUPPORTED_TOP_K', 3, 0, NULL
             );",
        )
        .expect("R8.4 populated migration fixture should seed");
}

fn hash_rows(rows: Vec<TextRow>) -> String {
    let mut hasher = Sha256::new();
    for row in rows {
        hasher.update(row.value.as_bytes());
        hasher.update(b"\n");
    }
    format!("{:x}", hasher.finalize())
}

fn sqlite_snapshot_hash(connection: &mut SqliteConnection) -> String {
    let rows = diesel::sql_query(
        "SELECT value FROM (
            SELECT 'record|' || record_id || '|' || request_id || '|' || api_key_id
                || '|' || downstream_protocol || '|' || operation || '|' || stream_mode
                || '|' || upstream_outcome || '|' || actual_response_mode || '|'
                || status || '|' || terminal_stage || '|' || received_at || '|'
                || completed_at || '|' || total_duration_ms AS value
            FROM request_record WHERE record_id = 8401
            UNION ALL
            SELECT 'event|' || event_id || '|' || request_record_id || '|' || sequence
                || '|' || scope || '|' || stage || '|' || kind || '|'
                || event_schema_version || '|' || occurred_after_ms || '|' || summary
            FROM request_diagnostic_event WHERE request_record_id = 8401
            UNION ALL
            SELECT 'segment|' || event_id || '|' || segment || '|' || total_fact_count
                || '|' || internal_retained_count || '|' || issue_group_retained_count
                || '|' || controlled_loss_minor_count || '|' || highest_outcome
            FROM request_diagnostic_transform_segment WHERE event_id = 8401
            UNION ALL
            SELECT 'issue|' || event_id || '|' || segment || '|' || phase || '|'
                || semantic_unit || '|' || outcome || '|' || action || '|'
                || reason_code || '|' || occurrence_count || '|'
                || first_internal_sequence || '|' || COALESCE(failure_origin, '<null>')
            FROM request_diagnostic_transform_issue WHERE event_id = 8402
        ) snapshot ORDER BY value",
    )
    .load::<TextRow>(connection)
    .expect("R8.4 SQLite snapshot should query");
    assert_eq!(rows.len(), 5);
    hash_rows(rows)
}

fn postgres_snapshot_hash(connection: &mut PgConnection) -> String {
    let rows = diesel::sql_query(
        "SELECT value FROM (
            SELECT CONCAT_WS('|', 'record', record_id, request_id, api_key_id,
                downstream_protocol, operation, stream_mode, upstream_outcome,
                actual_response_mode, status, terminal_stage, received_at,
                completed_at, total_duration_ms) AS value
            FROM request_record WHERE record_id = 8401
            UNION ALL
            SELECT CONCAT_WS('|', 'event', event_id, request_record_id, sequence,
                scope, stage, kind, event_schema_version, occurred_after_ms, summary)
            FROM request_diagnostic_event WHERE request_record_id = 8401
            UNION ALL
            SELECT CONCAT_WS('|', 'segment', event_id, segment, total_fact_count,
                internal_retained_count, issue_group_retained_count,
                controlled_loss_minor_count, highest_outcome)
            FROM request_diagnostic_transform_segment WHERE event_id = 8401
            UNION ALL
            SELECT CONCAT_WS('|', 'issue', event_id, segment, phase, semantic_unit,
                outcome, action, reason_code, occurrence_count,
                first_internal_sequence, COALESCE(failure_origin, '<null>'))
            FROM request_diagnostic_transform_issue WHERE event_id = 8402
        ) snapshot ORDER BY value",
    )
    .load::<TextRow>(connection)
    .expect("R8.4 PostgreSQL snapshot should query");
    assert_eq!(rows.len(), 5);
    hash_rows(rows)
}

fn assert_sqlite_indexes(connection: &mut SqliteConnection, expected_present: bool) {
    for (index, expected_columns) in INDEXES {
        assert_eq!(
            sqlite_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM sqlite_master
                     WHERE type = 'index' AND name = '{index}'"
                )
            ),
            i64::from(expected_present),
            "SQLite catalog presence for {index}"
        );
        if !expected_present {
            continue;
        }
        let mut columns = diesel::sql_query(format!("PRAGMA index_xinfo('{index}')"))
            .load::<SqliteIndexColumnRow>(connection)
            .expect("R8.4 SQLite index columns should query")
            .into_iter()
            .filter(|row| row.key == 1)
            .collect::<Vec<_>>();
        columns.sort_by_key(|row| row.seqno);
        assert_eq!(
            columns
                .into_iter()
                .map(|row| (
                    row.name.expect("indexed column should be named"),
                    row.desc != 0
                ))
                .collect::<Vec<_>>(),
            expected_columns
                .iter()
                .map(|(name, desc)| ((*name).to_string(), *desc))
                .collect::<Vec<_>>(),
            "SQLite indexed columns for {index}"
        );
    }
}

fn assert_postgres_indexes(connection: &mut PgConnection, expected_present: bool) {
    for (index, expected_columns) in INDEXES {
        assert_eq!(
            postgres_count(
                connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM pg_indexes
                     WHERE schemaname = 'public' AND indexname = '{index}'"
                )
            ),
            i64::from(expected_present),
            "PostgreSQL catalog presence for {index}"
        );
        if !expected_present {
            continue;
        }
        let definition = postgres_text(
            connection,
            &format!(
                "SELECT indexdef::text AS value FROM pg_indexes
                 WHERE schemaname = 'public' AND indexname = '{index}'"
            ),
        );
        let expected = expected_columns
            .iter()
            .map(|(name, desc)| format!("{name}{}", if *desc { " DESC" } else { "" }))
            .collect::<Vec<_>>()
            .join(", ");
        assert!(
            definition.ends_with(&format!("USING btree ({expected})")),
            "unexpected PostgreSQL definition for {index}: {definition}"
        );
    }
}

#[test]
fn r8_4_migration_sql_is_index_only_symmetric_and_duplicate_strict() {
    for (backend, up, down) in [
        ("SQLite", SQLITE_UP, SQLITE_DOWN),
        ("PostgreSQL", POSTGRES_UP, POSTGRES_DOWN),
    ] {
        assert_eq!(up.matches("CREATE INDEX ").count(), 5, "{backend} up");
        assert_eq!(down.matches("DROP INDEX ").count(), 5, "{backend} down");
        assert!(
            !up.contains("IF NOT EXISTS"),
            "{backend} duplicate create must fail"
        );
        assert!(
            !down.contains("IF EXISTS"),
            "{backend} duplicate drop must fail"
        );
        for forbidden in [
            "CREATE TABLE",
            "ALTER TABLE",
            "DROP TABLE",
            "INSERT INTO",
            "UPDATE ",
            "DELETE FROM",
            "TRIGGER",
        ] {
            assert!(!up.contains(forbidden), "{backend} up contains {forbidden}");
            assert!(
                !down.contains(forbidden),
                "{backend} down contains {forbidden}"
            );
        }
        for (index, _) in INDEXES {
            assert_eq!(up.matches(index).count(), 1, "{backend} up index {index}");
            assert_eq!(
                down.matches(index).count(),
                1,
                "{backend} down index {index}"
            );
        }
    }
}

#[test]
fn r8_4_migration_sqlite_clean_populated_and_up_down_up_are_lossless() {
    let (_clean_dir, mut clean) = open_test_sqlite_connection("r84-index-clean.sqlite");
    eprintln!(
        "R8.4 SQLite runtime version: {}",
        sqlite_text(&mut clean, "SELECT sqlite_version() AS value")
    );
    run_sqlite_migrations(&mut clean).expect("clean SQLite R8.4 chain should run");
    assert_sqlite_indexes(&mut clean, true);

    let (_upgrade_dir, mut upgrade) = open_test_sqlite_connection("r84-index-upgrade.sqlite");
    let r84 = migrate_sqlite_to_before_r84(&mut upgrade);
    seed_populated_state(&mut upgrade);
    let expected_hash = sqlite_snapshot_hash(&mut upgrade);

    upgrade
        .run_migration(r84.as_ref())
        .expect("R8.4 SQLite migration should run");
    assert_sqlite_indexes(&mut upgrade, true);
    assert_eq!(sqlite_snapshot_hash(&mut upgrade), expected_hash);
    assert!(
        upgrade.batch_execute(SQLITE_UP).is_err(),
        "duplicate SQLite index creation must fail"
    );

    upgrade
        .revert_last_migration(SQLITE_UPGRADE_MIGRATIONS)
        .expect("R8.4 SQLite migration should revert");
    assert_sqlite_indexes(&mut upgrade, false);
    assert_eq!(sqlite_snapshot_hash(&mut upgrade), expected_hash);

    upgrade
        .run_migration(r84.as_ref())
        .expect("R8.4 SQLite migration should run again");
    assert_sqlite_indexes(&mut upgrade, true);
    assert_eq!(sqlite_snapshot_hash(&mut upgrade), expected_hash);
}

#[test]
#[ignore = "requires destructive dedicated PostgreSQL 17.10 CYDER_R84_POSTGRES_URL database"]
fn r8_4_migration_postgres_17_10_clean_populated_and_up_down_up_are_lossless() {
    let database_url = env::var(R84_POSTGRES_URL_ENV)
        .unwrap_or_else(|_| panic!("{R84_POSTGRES_URL_ENV} must be configured"));
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL R8.4 database should be reachable");
    assert_eq!(
        postgres_text(&mut connection, "SELECT current_database()::text AS value"),
        R84_POSTGRES_DATABASE
    );
    assert_eq!(
        postgres_text(
            &mut connection,
            "SELECT current_setting('server_version_num') AS value"
        ),
        "170010",
        "PostgreSQL 17.10 is required"
    );

    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL R8.4 schema should reset");
    let result = catch_unwind(AssertUnwindSafe(|| {
        run_postgres_migrations(&mut connection).expect("clean PostgreSQL R8.4 chain should run");
        assert_postgres_indexes(&mut connection, true);

        connection
            .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
            .expect("PostgreSQL populated phase should reset");
        let r84 = migrate_postgres_to_before_r84(&mut connection);
        seed_populated_state(&mut connection);
        let expected_hash = postgres_snapshot_hash(&mut connection);

        connection
            .run_migration(r84.as_ref())
            .expect("R8.4 PostgreSQL migration should run");
        assert_postgres_indexes(&mut connection, true);
        assert_eq!(postgres_snapshot_hash(&mut connection), expected_hash);
        assert!(
            connection.batch_execute(POSTGRES_UP).is_err(),
            "duplicate PostgreSQL index creation must fail"
        );

        connection
            .revert_last_migration(POSTGRES_UPGRADE_MIGRATIONS)
            .expect("R8.4 PostgreSQL migration should revert");
        assert_postgres_indexes(&mut connection, false);
        assert_eq!(postgres_snapshot_hash(&mut connection), expected_hash);

        connection
            .run_migration(r84.as_ref())
            .expect("R8.4 PostgreSQL migration should run again");
        assert_postgres_indexes(&mut connection, true);
        assert_eq!(postgres_snapshot_hash(&mut connection), expected_hash);
    }));
    connection
        .batch_execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public;")
        .expect("dedicated PostgreSQL R8.4 schema should clean up");
    if let Err(payload) = result {
        resume_unwind(payload);
    }
}
