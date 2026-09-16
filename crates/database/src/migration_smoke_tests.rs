use super::{
    COST_ANALYSIS_USD_PROJECTION_VERSION, CURRENT_TABLE_NAMES, PROVIDER_BALANCE_QUERY_VERSION,
    R97_PORTABLE_V2_ONLY_VERSION, REQUEST_USD_COST_VERSION, SQLITE_CLEAN_BASELINE_MIGRATIONS,
    TERMINAL_BASELINE_VERSION, TERMINAL_TABLE_NAMES, open_test_sqlite_connection,
    run_postgres_migrations, run_sqlite_migrations,
};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};
use diesel_migrations::MigrationHarness;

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

fn count(connection: &mut diesel::SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("count query should succeed")
        .count
}

fn insert_receipt(connection: &mut diesel::SqliteConnection) {
    connection
        .batch_execute(
            "INSERT INTO portable_config_import_receipt (
                manifest_id, package_digest, container_version, resource_schema_version,
                exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
             ) VALUES (
                '123e4567-e89b-42d3-a456-426614174099', zeroblob(32), 1, 2,
                1, 2, 1, '{}', zeroblob(32)
             );",
        )
        .expect("receipt fixture should insert");
}

fn install_sqlite_terminal_baseline(connection: &mut diesel::SqliteConnection) {
    connection
        .batch_execute(include_str!(
            "../migrations/sqlite_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"
        ))
        .expect("terminal baseline fixture should install");
    connection
        .batch_execute(&format!(
            "CREATE TABLE __diesel_schema_migrations (
                version VARCHAR(50) PRIMARY KEY NOT NULL,
                run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             INSERT INTO __diesel_schema_migrations (version)
             VALUES ('{TERMINAL_BASELINE_VERSION}');"
        ))
        .expect("terminal baseline version should register");
}

fn sqlite_valid_graph() -> String {
    let graph = include_str!("../tests/fixtures/r99_schema/valid_graph.sql")
        .replace("{{TRUE}}", "1")
        .replace("{{FALSE}}", "0")
        .replace("{{BLOB8}}", "zeroblob(8)")
        .replace("{{BLOB32}}", "zeroblob(32)");
    format!("BEGIN;\n{graph}\nCOMMIT;")
}

fn table_counts(connection: &mut diesel::SqliteConnection) -> Vec<(&'static str, i64)> {
    TERMINAL_TABLE_NAMES
        .iter()
        .map(|table| {
            (
                *table,
                count(
                    connection,
                    &format!("SELECT COUNT(*) AS count FROM {table}"),
                ),
            )
        })
        .collect()
}

fn v2_receipt_projection(connection: &mut diesel::SqliteConnection) -> String {
    diesel::sql_query(
        "SELECT manifest_id || '|' || lower(hex(package_digest)) || '|' ||
                container_version || '|' || resource_schema_version || '|' ||
                exported_at || '|' || applied_at || '|' || payload_schema_version || '|' ||
                summary_payload || '|' || lower(hex(summary_sha256)) AS value
         FROM portable_config_import_receipt WHERE resource_schema_version = 2",
    )
    .get_result::<TextRow>(connection)
    .expect("V2 receipt projection should load")
    .value
}

#[test]
fn empty_sqlite_target_installs_the_baseline_and_known_increment() {
    let (_temp, mut connection) = open_test_sqlite_connection("r99-empty.sqlite");
    run_sqlite_migrations(&mut connection).expect("empty target should initialize");

    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type='table' AND name NOT LIKE 'sqlite_%'
               AND name <> '__diesel_schema_migrations'",
        ),
        i64::try_from(CURRENT_TABLE_NAMES.len()).unwrap()
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version = '{TERMINAL_BASELINE_VERSION}'"
            ),
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version = '{R97_PORTABLE_V2_ONLY_VERSION}'"
            ),
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version = '{REQUEST_USD_COST_VERSION}'"
            ),
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version = '{COST_ANALYSIS_USD_PROJECTION_VERSION}'"
            ),
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version = '{PROVIDER_BALANCE_QUERY_VERSION}'"
            ),
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations",
        ),
        5
    );
}

#[test]
fn r97_sqlite_baseline_upgrade_deletes_only_v1_receipts_and_preserves_all_other_rows() {
    let (_temp, mut connection) = open_test_sqlite_connection("r97-upgrade.sqlite");
    install_sqlite_terminal_baseline(&mut connection);
    connection
        .batch_execute(&sqlite_valid_graph())
        .expect("representative configuration, Key, and business facts should insert");
    connection
        .batch_execute(
            "INSERT INTO portable_config_import_receipt VALUES
                ('123e4567-e89b-42d3-a456-426614174091', x'1111111111111111111111111111111111111111111111111111111111111111', 1, 1, 10, 11, 1, '{\"legacy\":true}', x'1111111111111111111111111111111111111111111111111111111111111111'),
                ('123e4567-e89b-42d3-a456-426614174092', x'2222222222222222222222222222222222222222222222222222222222222222', 1, 2, 20, 21, 1, '{\"current\":true}', x'2222222222222222222222222222222222222222222222222222222222222222');",
        )
        .expect("mixed baseline receipts should insert");
    let before_counts = table_counts(&mut connection);
    let before_v2 = v2_receipt_projection(&mut connection);

    run_sqlite_migrations(&mut connection).expect("known baseline should apply the R9.7 increment");

    let after_counts = table_counts(&mut connection);
    for ((table, before), (_, after)) in before_counts.iter().zip(&after_counts) {
        if *table == "portable_config_import_receipt" {
            assert_eq!((*before, *after), (2, 1));
        } else {
            assert_eq!(before, after, "migration changed rows in {table}");
        }
    }
    assert_eq!(v2_receipt_projection(&mut connection), before_v2);
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM portable_config_import_receipt WHERE resource_schema_version = 1",
        ),
        0
    );
    assert!(
        connection
            .batch_execute(
                "INSERT INTO portable_config_import_receipt VALUES
                 ('123e4567-e89b-42d3-a456-426614174093', zeroblob(32), 1, 1, 1, 2, 1, '{}', zeroblob(32));"
            )
            .is_err(),
        "new Resource V1 receipts must be rejected"
    );
    assert!(
        connection
            .batch_execute("UPDATE portable_config_import_receipt SET applied_at = 22;")
            .is_err()
    );
    assert!(
        connection
            .batch_execute("DELETE FROM portable_config_import_receipt;")
            .is_err()
    );
    run_sqlite_migrations(&mut connection)
        .expect("completed increment should restart idempotently");
    assert_eq!(v2_receipt_projection(&mut connection), before_v2);
}

#[test]
fn r97_sqlite_upgrade_accepts_no_receipt_only_v1_and_only_v2_baselines() {
    for (name, receipt_sql, expected_receipts) in [
        ("none", "", 0),
        (
            "v1",
            "INSERT INTO portable_config_import_receipt VALUES
             ('123e4567-e89b-42d3-a456-426614174081', zeroblob(32), 1, 1, 1, 2, 1, '{}', zeroblob(32));",
            0,
        ),
        (
            "v2",
            "INSERT INTO portable_config_import_receipt VALUES
             ('123e4567-e89b-42d3-a456-426614174082', zeroblob(32), 1, 2, 1, 2, 1, '{}', zeroblob(32));",
            1,
        ),
    ] {
        let (_temp, mut connection) = open_test_sqlite_connection(&format!("r97-{name}.sqlite"));
        install_sqlite_terminal_baseline(&mut connection);
        connection.batch_execute(&sqlite_valid_graph()).unwrap();
        if !receipt_sql.is_empty() {
            connection.batch_execute(receipt_sql).unwrap();
        }

        run_sqlite_migrations(&mut connection).expect("known baseline shape should upgrade");

        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM portable_config_import_receipt",
            ),
            expected_receipts
        );
        assert_eq!(
            count(&mut connection, "SELECT COUNT(*) AS count FROM provider"),
            2,
            "receipt cleanup must not imply an empty configuration"
        );
    }
}

#[test]
fn r97_sqlite_failed_increment_rolls_back_rows_schema_triggers_and_version() {
    let (_temp, mut connection) = open_test_sqlite_connection("r97-rollback.sqlite");
    install_sqlite_terminal_baseline(&mut connection);
    connection
        .batch_execute(
            "INSERT INTO portable_config_import_receipt VALUES
             ('123e4567-e89b-42d3-a456-426614174094', zeroblob(32), 1, 1, 1, 2, 1, '{}', zeroblob(32));
             CREATE TABLE portable_config_import_receipt_r97 (collision INTEGER);",
        )
        .unwrap();

    assert!(
        connection
            .run_pending_migrations(SQLITE_CLEAN_BASELINE_MIGRATIONS)
            .is_err()
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM portable_config_import_receipt WHERE resource_schema_version = 1",
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations WHERE version = '{R97_PORTABLE_V2_ONLY_VERSION}'"
            ),
        ),
        0
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE type='trigger' AND name IN ('trg_immutable_portable_receipt_update','trg_immutable_portable_receipt_delete')",
        ),
        2
    );
    assert!(
        connection
            .batch_execute("DELETE FROM portable_config_import_receipt;")
            .is_err(),
        "rollback must restore immutable receipt triggers"
    );
}

#[test]
fn cost_analysis_projection_upgrade_invalidates_existing_derived_rows() {
    let (_temp, mut connection) =
        open_test_sqlite_connection("cost-analysis-projection-upgrade.sqlite");
    install_sqlite_terminal_baseline(&mut connection);
    connection
        .batch_execute(&sqlite_valid_graph())
        .expect("request source fixture should insert");
    connection
        .batch_execute(
            "INSERT INTO cost_analysis_request_projection (
                request_record_id, projection_epoch, source_presence_mask,
                source_fingerprint, source_changed_at, projected_at, cost_event_at,
                api_key_id, provider_id, model_id, source_id, logical_model_id,
                requested_model_namespace, requested_model_variant, downstream_protocol,
                upstream_protocol, model_kind, request_status, upstream_dispatched,
                usage_billability, usage_completeness, usage_finality, rating_status,
                local_currency_code
             ) VALUES (
                701, 1, 2, zeroblob(32), 30, 31, 20,
                61, 1, 21, 11, NULL, 'PHYSICAL', 'BASE', 'OPENAI', 'OPENAI',
                'CHAT', 'ERROR', 1, NULL, NULL, NULL, 'RATING_FAILED', NULL
             );
             INSERT INTO cost_analysis_measure_projection (
                request_record_id, token_uncached_input_quantity, token_uncached_input_source,
                token_cache_write_quantity, token_cache_write_source, token_cache_read_quantity,
                token_cache_read_source, token_output_quantity, token_output_source,
                image_input_count_quantity, image_input_count_source, image_output_count_quantity,
                image_output_count_source, reasoning_output_tokens_quantity,
                reasoning_output_tokens_source, image_input_tokens_quantity, image_input_tokens_source,
                image_output_tokens_quantity, image_output_tokens_source, calculated_amount_picos,
                known_subtotal_amount_picos, reported_profile, reported_state,
                reported_currency_code, reported_amount_picos, detail_schema_version,
                detail_sha256, detail_payload
             ) VALUES (
                701, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
                NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
                'NONE', 'NOT_CONFIGURED', NULL, NULL, 1, zeroblob(32), '{}'
             );",
        )
        .expect("old projection fixture should insert");

    run_sqlite_migrations(&mut connection).expect("projection upgrade should apply");
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM cost_analysis_projection_state
             WHERE mode = 'REBUILD_FAILED' AND health = 'DEGRADED'",
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('cost_analysis_measure_projection')
             WHERE name IN ('usd_coverage', 'usd_amount_picos', 'usd_capture_source')",
        ),
        3
    );
    run_sqlite_migrations(&mut connection).expect("projection upgrade should restart idempotently");
}

#[test]
fn exact_current_sqlite_schema_restarts_without_changing_business_data() {
    let (_temp, mut connection) = open_test_sqlite_connection("r99-restart.sqlite");
    run_sqlite_migrations(&mut connection).unwrap();
    insert_receipt(&mut connection);

    run_sqlite_migrations(&mut connection).expect("exact current schema should restart");

    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM portable_config_import_receipt",
        ),
        1
    );
}

#[test]
fn sqlite_restart_accepts_the_pre_balance_migration_prefix() {
    let (_temp, mut connection) = open_test_sqlite_connection("usd-prefix-restart.sqlite");
    run_sqlite_migrations(&mut connection).expect("current schema should initialize");
    connection
        .revert_last_migration(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("balance migration should revert to the known pre-balance prefix");
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations",
        ),
        4
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version = '{COST_ANALYSIS_USD_PROJECTION_VERSION}'"
            ),
        ),
        1
    );

    run_sqlite_migrations(&mut connection)
        .expect("the pre-balance prefix should apply the balance migration");
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version = '{PROVIDER_BALANCE_QUERY_VERSION}'"
            ),
        ),
        1
    );
}

#[test]
fn provider_balance_sqlite_migration_preserves_rows_and_documents_rollback_loss() {
    let (_temp, mut connection) = open_test_sqlite_connection("provider-balance-migration.sqlite");
    run_sqlite_migrations(&mut connection).expect("current schema should initialize");
    connection
        .batch_execute(&sqlite_valid_graph())
        .expect("representative graph should insert");
    connection
        .batch_execute(
            "UPDATE provider
             SET balance_query_config_json =
                '{\"url\":\"https://balance.example.test/v1\",\"auth_type\":\"BEARER_API_KEY\",\"currency\":\"USD\",\"use_proxy\":false,\"expression\":\"num(\\\"/balance\\\")\"}'
             WHERE id = 1;",
        )
        .expect("current balance config should store");
    run_sqlite_migrations(&mut connection).expect("current schema should restart idempotently");
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM provider
             WHERE id = 1 AND balance_query_config_json IS NOT NULL",
        ),
        1
    );

    connection
        .revert_last_migration(SQLITE_CLEAN_BASELINE_MIGRATIONS)
        .expect("balance migration should roll back");
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_table_info('provider')
             WHERE name = 'balance_query_config_json'",
        ),
        0
    );
    assert_eq!(
        count(&mut connection, "SELECT COUNT(*) AS count FROM provider"),
        2
    );

    run_sqlite_migrations(&mut connection).expect("rolled-back schema should re-upgrade");
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM provider
             WHERE balance_query_config_json IS NULL",
        ),
        2,
        "down migration intentionally discards only the current balance-query config"
    );
}

#[test]
fn old_or_unknown_sqlite_schema_is_rejected_without_writes() {
    for (name, sql) in [
        (
            "old",
            "CREATE TABLE provider (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
             INSERT INTO provider VALUES (7, 'preserve-old');",
        ),
        (
            "unknown",
            "CREATE TABLE mystery (marker TEXT NOT NULL);
             INSERT INTO mystery VALUES ('preserve-unknown');",
        ),
    ] {
        let (_temp, mut connection) = open_test_sqlite_connection(&format!("r99-{name}.sqlite"));
        connection.batch_execute(sql).unwrap();

        let error = run_sqlite_migrations(&mut connection)
            .expect_err("existing non-current schema must be rejected");
        assert!(
            error
                .to_string()
                .contains("old, unknown, or partial schema")
        );
        assert_eq!(
            count(
                &mut connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM {name_table}",
                    name_table = if name == "old" { "provider" } else { "mystery" }
                ),
            ),
            1
        );
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM sqlite_master
                 WHERE type='table' AND name='__diesel_schema_migrations'",
            ),
            0,
            "rejection must happen before Diesel writes its migration table"
        );
    }
}

#[test]
fn unknown_migration_registration_on_an_empty_target_is_rejected_unchanged() {
    let (_temp, mut connection) = open_test_sqlite_connection("r99-version.sqlite");
    connection
        .batch_execute(
            "CREATE TABLE __diesel_schema_migrations (
                version VARCHAR(50) PRIMARY KEY NOT NULL,
                run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             INSERT INTO __diesel_schema_migrations (version) VALUES ('20260101000000');",
        )
        .unwrap();

    assert!(run_sqlite_migrations(&mut connection).is_err());
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
             WHERE version='20260101000000'",
        ),
        1
    );
}

#[test]
fn missing_baseline_migration_registration_is_rejected_without_writes() {
    let (_temp, mut connection) = open_test_sqlite_connection("r97-missing-baseline.sqlite");
    run_sqlite_migrations(&mut connection).unwrap();
    insert_receipt(&mut connection);
    connection
        .batch_execute(&format!(
            "DELETE FROM __diesel_schema_migrations WHERE version = '{TERMINAL_BASELINE_VERSION}';"
        ))
        .unwrap();

    assert!(run_sqlite_migrations(&mut connection).is_err());
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM portable_config_import_receipt",
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations WHERE version = '{R97_PORTABLE_V2_ONLY_VERSION}'"
            ),
        ),
        1
    );
}

#[test]
fn partial_current_sqlite_schema_is_rejected_without_touching_surviving_rows() {
    let (_temp, mut connection) = open_test_sqlite_connection("r99-partial.sqlite");
    run_sqlite_migrations(&mut connection).unwrap();
    insert_receipt(&mut connection);
    connection
        .batch_execute("DROP TABLE metric_http_status_rollup_minute;")
        .unwrap();

    assert!(run_sqlite_migrations(&mut connection).is_err());
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM portable_config_import_receipt",
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations
                 WHERE version='{TERMINAL_BASELINE_VERSION}'"
            ),
        ),
        1
    );
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("PostgreSQL count query should succeed")
        .count
}

fn reset_postgres_schema(connection: &mut PgConnection, schema: &str) {
    connection
        .batch_execute(&format!(
            "SET search_path TO public;
             DROP SCHEMA IF EXISTS {schema} CASCADE;
             CREATE SCHEMA {schema};
             SET search_path TO {schema};"
        ))
        .expect("isolated PostgreSQL schema should reset");
}

fn install_postgres_terminal_baseline(connection: &mut PgConnection) {
    connection
        .batch_execute(include_str!(
            "../migrations/postgres_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"
        ))
        .expect("PostgreSQL terminal baseline fixture should install");
    connection
        .batch_execute(&format!(
            "CREATE TABLE __diesel_schema_migrations (
                version VARCHAR(50) PRIMARY KEY NOT NULL,
                run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             INSERT INTO __diesel_schema_migrations (version)
             VALUES ('{TERMINAL_BASELINE_VERSION}');"
        ))
        .expect("PostgreSQL terminal baseline version should register");
}

fn postgres_valid_graph() -> String {
    let graph = include_str!("../tests/fixtures/r99_schema/valid_graph.sql")
        .replace("{{TRUE}}", "TRUE")
        .replace("{{FALSE}}", "FALSE")
        .replace("{{BLOB8}}", "decode(repeat('00', 8), 'hex')")
        .replace("{{BLOB32}}", "decode(repeat('00', 32), 'hex')");
    format!("BEGIN;\n{graph}\nCOMMIT;")
}

fn postgres_table_counts(connection: &mut PgConnection) -> Vec<(&'static str, i64)> {
    TERMINAL_TABLE_NAMES
        .iter()
        .map(|table| {
            (
                *table,
                postgres_count(
                    connection,
                    &format!("SELECT COUNT(*) AS count FROM {table}"),
                ),
            )
        })
        .collect()
}

fn postgres_v2_receipt_projection(connection: &mut PgConnection) -> String {
    diesel::sql_query(
        "SELECT manifest_id || '|' || encode(package_digest, 'hex') || '|' ||
                container_version || '|' || resource_schema_version || '|' ||
                exported_at || '|' || applied_at || '|' || payload_schema_version || '|' ||
                summary_payload || '|' || encode(summary_sha256, 'hex') AS value
         FROM portable_config_import_receipt WHERE resource_schema_version = 2",
    )
    .get_result::<TextRow>(connection)
    .expect("PostgreSQL V2 receipt projection should load")
    .value
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated cyder_schema_test"]
fn r97_postgres_migrations_cover_upgrade_restart_rejection_and_rollback() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL test database");
    let mut connection = PgConnection::establish(&database_url).unwrap();
    let database = diesel::sql_query("SELECT current_database()::text AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value;
    let version = diesel::sql_query("SELECT current_setting('server_version_num') AS value")
        .get_result::<TextRow>(&mut connection)
        .unwrap()
        .value
        .parse::<i64>()
        .unwrap();
    assert_eq!(database, "cyder_schema_test");
    assert_eq!(version / 10_000, 17);

    let schema = format!("r97_migration_{}", std::process::id());
    reset_postgres_schema(&mut connection, &schema);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_postgres_migrations(&mut connection)
            .expect("empty PostgreSQL schema should initialize");
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations",
            ),
            5
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = 'provider'
                   AND column_name = 'balance_query_config_json'",
            ),
            1
        );
        connection
            .revert_last_migration(super::POSTGRES_CLEAN_BASELINE_MIGRATIONS)
            .expect("PostgreSQL balance migration should roll back");
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = 'provider'
                   AND column_name = 'balance_query_config_json'",
            ),
            0
        );
        run_postgres_migrations(&mut connection)
            .expect("PostgreSQL pre-balance prefix should re-upgrade");
        connection
            .batch_execute(
                "INSERT INTO portable_config_import_receipt (
                    manifest_id, package_digest, container_version, resource_schema_version,
                    exported_at, applied_at, payload_schema_version, summary_payload, summary_sha256
                 ) VALUES (
                    '123e4567-e89b-42d3-a456-426614174098', decode(repeat('00',32),'hex'),
                    1, 2, 1, 2, 1, '{}', decode(repeat('00',32),'hex')
                 );",
            )
            .unwrap();
        run_postgres_migrations(&mut connection).expect("current PostgreSQL schema should restart");
        connection
            .batch_execute("DROP TABLE metric_http_status_rollup_minute;")
            .unwrap();
        assert!(run_postgres_migrations(&mut connection).is_err());
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM portable_config_import_receipt",
            ),
            1
        );

        reset_postgres_schema(&mut connection, &schema);
        install_postgres_terminal_baseline(&mut connection);
        connection.batch_execute(&postgres_valid_graph()).unwrap();
        connection
            .batch_execute(
                "INSERT INTO portable_config_import_receipt VALUES
                    ('123e4567-e89b-42d3-a456-426614174091', decode(repeat('11',32),'hex'), 1, 1, 10, 11, 1, '{\"legacy\":true}', decode(repeat('11',32),'hex')),
                    ('123e4567-e89b-42d3-a456-426614174092', decode(repeat('22',32),'hex'), 1, 2, 20, 21, 1, '{\"current\":true}', decode(repeat('22',32),'hex'));",
            )
            .unwrap();
        let before_counts = postgres_table_counts(&mut connection);
        let before_v2 = postgres_v2_receipt_projection(&mut connection);
        run_postgres_migrations(&mut connection).expect("known PostgreSQL baseline should upgrade");
        let after_counts = postgres_table_counts(&mut connection);
        for ((table, before), (_, after)) in before_counts.iter().zip(&after_counts) {
            if *table == "portable_config_import_receipt" {
                assert_eq!((*before, *after), (2, 1));
            } else {
                assert_eq!(
                    before, after,
                    "PostgreSQL migration changed rows in {table}"
                );
            }
        }
        assert_eq!(postgres_v2_receipt_projection(&mut connection), before_v2);
        assert!(
            connection
                .batch_execute(
                    "INSERT INTO portable_config_import_receipt VALUES
                     ('123e4567-e89b-42d3-a456-426614174093', decode(repeat('33',32),'hex'), 1, 1, 1, 2, 1, '{}', decode(repeat('33',32),'hex'));"
                )
                .is_err()
        );
        assert!(
            connection
                .batch_execute("UPDATE portable_config_import_receipt SET applied_at = 22;")
                .is_err()
        );
        assert!(
            connection
                .batch_execute("DELETE FROM portable_config_import_receipt;")
                .is_err()
        );
        run_postgres_migrations(&mut connection)
            .expect("current PostgreSQL schema should be idempotent");
        assert_eq!(postgres_v2_receipt_projection(&mut connection), before_v2);

        for (name, receipt_sql, expected_receipts) in [
            ("none", "", 0),
            (
                "v1",
                "INSERT INTO portable_config_import_receipt VALUES
                 ('123e4567-e89b-42d3-a456-426614174081', decode(repeat('41',32),'hex'), 1, 1, 1, 2, 1, '{}', decode(repeat('41',32),'hex'));",
                0,
            ),
            (
                "v2",
                "INSERT INTO portable_config_import_receipt VALUES
                 ('123e4567-e89b-42d3-a456-426614174082', decode(repeat('42',32),'hex'), 1, 2, 1, 2, 1, '{}', decode(repeat('42',32),'hex'));",
                1,
            ),
        ] {
            reset_postgres_schema(&mut connection, &schema);
            install_postgres_terminal_baseline(&mut connection);
            connection.batch_execute(&postgres_valid_graph()).unwrap();
            if !receipt_sql.is_empty() {
                connection.batch_execute(receipt_sql).unwrap();
            }
            run_postgres_migrations(&mut connection)
                .unwrap_or_else(|error| panic!("PostgreSQL {name} receipt upgrade failed: {error}"));
            assert_eq!(
                postgres_count(
                    &mut connection,
                    "SELECT COUNT(*) AS count FROM portable_config_import_receipt",
                ),
                expected_receipts
            );
            assert_eq!(
                postgres_count(&mut connection, "SELECT COUNT(*) AS count FROM provider"),
                2
            );
        }

        reset_postgres_schema(&mut connection, &schema);
        connection
            .batch_execute(
                "CREATE TABLE __diesel_schema_migrations (
                    version VARCHAR(50) PRIMARY KEY NOT NULL,
                    run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
                 );
                 INSERT INTO __diesel_schema_migrations (version) VALUES ('20260101000000');",
            )
            .unwrap();
        assert!(run_postgres_migrations(&mut connection).is_err());
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations WHERE version = '20260101000000'",
            ),
            1
        );

        reset_postgres_schema(&mut connection, &schema);
        install_postgres_terminal_baseline(&mut connection);
        connection
            .batch_execute(&format!(
                "DELETE FROM __diesel_schema_migrations WHERE version = '{TERMINAL_BASELINE_VERSION}';
                 INSERT INTO __diesel_schema_migrations (version) VALUES ('{R97_PORTABLE_V2_ONLY_VERSION}');"
            ))
            .unwrap();
        assert!(run_postgres_migrations(&mut connection).is_err());
        assert_eq!(
            postgres_count(
                &mut connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM __diesel_schema_migrations WHERE version = '{R97_PORTABLE_V2_ONLY_VERSION}'"
                ),
            ),
            1
        );

        reset_postgres_schema(&mut connection, &schema);
        install_postgres_terminal_baseline(&mut connection);
        connection
            .batch_execute(
                "INSERT INTO portable_config_import_receipt VALUES
                 ('123e4567-e89b-42d3-a456-426614174094', decode(repeat('44',32),'hex'), 1, 1, 1, 2, 1, '{}', decode(repeat('44',32),'hex'));
                 ALTER TABLE portable_config_import_receipt
                 RENAME CONSTRAINT portable_config_import_receipt_resource_schema_version_check
                 TO portable_config_import_receipt_resource_schema_version_fault;",
            )
            .unwrap();
        assert!(run_postgres_migrations(&mut connection).is_err());
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM portable_config_import_receipt WHERE resource_schema_version = 1",
            ),
            1
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM __diesel_schema_migrations WHERE version = '{R97_PORTABLE_V2_ONLY_VERSION}'"
                ),
            ),
            0
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM information_schema.triggers
                 WHERE event_object_schema = current_schema()
                   AND trigger_name = 'trg_immutable_portable_receipt'",
            ),
            2,
            "the UPDATE and DELETE trigger events must both survive rollback"
        );
        assert!(
            connection
                .batch_execute("DELETE FROM portable_config_import_receipt;")
                .is_err(),
            "rollback must restore the immutable receipt trigger"
        );
    }));
    connection
        .batch_execute(&format!(
            "SET search_path TO public; DROP SCHEMA IF EXISTS {schema} CASCADE;"
        ))
        .unwrap();
    if let Err(payload) = result {
        std::panic::resume_unwind(payload);
    }
}
