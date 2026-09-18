//! Current channel-loader coverage. Old SQL below is restricted upgrade input:
//! only the exact terminal chain is admitted; incomplete prefixes are rejected.

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection, sql_types::BigInt,
};

use crate::{
    TestDatabase, bootstrap::CHANNEL_BASELINE_VERSION, open_test_sqlite_connection,
    run_postgres_migrations, run_sqlite_migrations,
};

const MARKER_SQL: &str = "CREATE TABLE IF NOT EXISTS __diesel_schema_migrations (
    version VARCHAR(50) PRIMARY KEY NOT NULL,
    run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
);";
const VERSIONS: [&str; 5] = [
    "20260907090000",
    "20260911090000",
    "20260915090000",
    "20260915100000",
    "20260915120000",
];
const LEGACY_SQLITE: [&str; 5] = [
    include_str!("../migrations/sqlite_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"),
    include_str!(
        "../migrations/sqlite_clean/2026-09-11-090000_r97_portable_resource_v2_only/up.sql"
    ),
    include_str!("../migrations/sqlite_clean/2026-09-15-090000_request_usd_cost/up.sql"),
    include_str!(
        "../migrations/sqlite_clean/2026-09-15-100000_cost_analysis_usd_projection/up.sql"
    ),
    include_str!("../migrations/sqlite_clean/2026-09-15-120000_provider_balance_query/up.sql"),
];
const LEGACY_POSTGRES: [&str; 5] = [
    include_str!("../migrations/postgres_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"),
    include_str!(
        "../migrations/postgres_clean/2026-09-11-090000_r97_portable_resource_v2_only/up.sql"
    ),
    include_str!("../migrations/postgres_clean/2026-09-15-090000_request_usd_cost/up.sql"),
    include_str!(
        "../migrations/postgres_clean/2026-09-15-100000_cost_analysis_usd_projection/up.sql"
    ),
    include_str!("../migrations/postgres_clean/2026-09-15-120000_provider_balance_query/up.sql"),
];

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

fn count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .unwrap()
        .count
}

fn legacy_prefix(sql: &[&str], prefix: usize) -> String {
    let mut fixture = MARKER_SQL.to_owned();
    for (statement, version) in sql.iter().zip(VERSIONS).take(prefix) {
        fixture.push_str(statement);
        fixture.push_str(&format!(
            "\nINSERT INTO __diesel_schema_migrations(version) VALUES ('{version}');\n"
        ));
    }
    fixture
}

fn postgres_fixture(sql: &str) -> String {
    sql.replace("{{TRUE}}", "TRUE")
        .replace("{{FALSE}}", "FALSE")
        .replace("{{BLOB8}}", "decode(repeat('00',8),'hex')")
        .replace("{{BLOB32}}", "decode(repeat('00',32),'hex')")
}

fn reset_dedicated_postgres_connection() -> (String, PgConnection) {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must select the dedicated PostgreSQL 17 database");
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
    let connection = PgConnection::establish(&url)
        .expect("dedicated PostgreSQL 17 migration smoke database should connect");
    (url, connection)
}

#[test]
fn empty_sqlite_target_installs_only_the_channel_baseline_and_restarts() {
    let (_temporary, mut connection) = open_test_sqlite_connection("channel-loader.sqlite");
    run_sqlite_migrations(&mut connection).unwrap();
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations"
        ),
        2
    );
    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations WHERE version='{CHANNEL_BASELINE_VERSION}'"
            )
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE type='table' AND name NOT GLOB 'sqlite_*' AND name <> '__diesel_schema_migrations'"
        ),
        50
    );
    run_sqlite_migrations(&mut connection).unwrap();
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations"
        ),
        2
    );
}

#[test]
fn sqlite_restart_preserves_live_config_and_provider_balance_settings() {
    let (_temporary, mut connection) = open_test_sqlite_connection("channel-config-restart.sqlite");
    run_sqlite_migrations(&mut connection).unwrap();
    let graph = include_str!("../tests/fixtures/channel_schema/config_graph.sql")
        .replace("{{TRUE}}", "1")
        .replace("{{FALSE}}", "0")
        .replace("{{BLOB8}}", "zeroblob(8)")
        .replace("{{BLOB32}}", "zeroblob(32)");
    connection
        .batch_execute(&format!("BEGIN; {graph} COMMIT;"))
        .unwrap();
    connection.batch_execute(
        "UPDATE provider SET balance_query_config_json=
         '{\"url\":\"https://balance.example.test/v1\",\"auth_type\":\"BEARER_API_KEY\",\"currency\":\"USD\",\"use_proxy\":false,\"expression\":\"num(\\\"/balance\\\")\"}'
         WHERE id=1;"
    ).unwrap();
    run_sqlite_migrations(&mut connection).unwrap();
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM provider WHERE id=1 AND balance_query_config_json IS NOT NULL"
        ),
        1
    );
    assert_eq!(
        count(&mut connection, "SELECT COUNT(*) AS count FROM model"),
        2
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM provider_credential"
        ),
        2
    );
}

#[test]
fn sqlite_empty_valid_bookkeeping_is_retryable_but_unknown_registration_is_not() {
    let (_temporary, mut connection) = open_test_sqlite_connection("channel-marker.sqlite");
    connection.batch_execute(MARKER_SQL).unwrap();
    run_sqlite_migrations(&mut connection).unwrap();

    let (_temporary, mut connection) =
        open_test_sqlite_connection("channel-unknown-version.sqlite");
    connection.batch_execute(MARKER_SQL).unwrap();
    connection
        .batch_execute("INSERT INTO __diesel_schema_migrations(version) VALUES ('20260101000000');")
        .unwrap();
    assert!(run_sqlite_migrations(&mut connection).is_err());
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations"
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE type='table' AND name NOT GLOB 'sqlite_*'"
        ),
        1
    );
}

#[test]
fn sqlite_incomplete_legacy_prefixes_are_rejected_without_writes() {
    for prefix in 1..5 {
        let (_temporary, mut connection) = open_test_sqlite_connection("legacy-refusal.sqlite");
        connection
            .batch_execute(&legacy_prefix(&LEGACY_SQLITE, prefix))
            .unwrap();
        let graph = include_str!("../tests/fixtures/r99_schema/valid_graph.sql")
            .replace("{{TRUE}}", "1")
            .replace("{{FALSE}}", "0")
            .replace("{{BLOB8}}", "zeroblob(8)")
            .replace("{{BLOB32}}", "zeroblob(32)");
        connection
            .batch_execute(&format!("BEGIN; {graph} COMMIT;"))
            .unwrap();
        let error = run_sqlite_migrations(&mut connection).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("incomplete retired migration chain"),
            "prefix {prefix}: {error}"
        );
        assert_eq!(
            count(&mut connection, "SELECT COUNT(*) AS count FROM provider"),
            2
        );
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_record"
            ),
            1
        );
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations"
            ),
            prefix as i64
        );
    }
}

#[test]
fn sqlite_complete_terminal_legacy_schema_upgrades_in_place_and_preserves_unrelated_domains() {
    let (_temporary, mut connection) = open_test_sqlite_connection("legacy-upgrade.sqlite");
    connection
        .batch_execute(&legacy_prefix(&LEGACY_SQLITE, VERSIONS.len()))
        .unwrap();
    let graph = include_str!("../tests/fixtures/r99_schema/valid_graph.sql")
        .replace("{{TRUE}}", "1")
        .replace("{{FALSE}}", "0")
        .replace("{{BLOB8}}", "zeroblob(8)")
        .replace("{{BLOB32}}", "zeroblob(32)");
    connection
        .batch_execute(&format!("BEGIN; {graph} COMMIT;"))
        .unwrap();
    connection
        .batch_execute(
            "BEGIN;
             INSERT INTO api_key_version_acl_rule (
                 api_key_version_id, rule_order, is_enabled, effect, target_kind,
                 provider_id, model_id, logical_model_id, note
             ) VALUES (161, 1, 1, 'ALLOW', 'PROVIDER', 1, NULL, NULL, 'retired target');
             INSERT INTO api_key_quota_rollup (
                 api_key_id, window_kind, window_start, request_count,
                 known_token_lower_bound, token_usage_gap_count
             ) VALUES (61, 'DAY', 0, 3, 7, 1);
             INSERT INTO manager_credential (
                 singleton_id, password_verifier, credential_epoch, created_at, updated_at
             ) VALUES (
                 1, '01234567890123456789', '00000000-0000-4000-8000-000000000001', 1, 1
             );
             INSERT INTO manager_auth_instance (
                 id, current_refresh_jti, refresh_generation, session_version,
                 signing_key_id, credential_epoch, created_at, last_rotated_at,
                 idle_expires_at, absolute_expires_at, revoked_at, revoked_reason
             ) VALUES (
                 1, 'refresh-jti', 0, 1, 'signing-key',
                 '00000000-0000-4000-8000-000000000001', 1, 1, 10, 20, NULL, NULL
             );
             INSERT INTO manager_totp_recovery_code (code_id, code_verifier, created_at)
             VALUES ('ABCD', '01234567890123456789', 1);
             UPDATE credit_balance_projection
             SET revision=1, available_amount_picos=1000000, updated_at=30
             WHERE credit_account_id=501;
             INSERT INTO credit_adjustment_receipt (
                 operation_id, credit_account_id, operation, requested_amount_picos,
                 applied_delta_picos, resulting_available_amount_picos,
                 balance_revision, reason, created_at
             ) VALUES (
                 '00000000-0000-4000-8000-000000000002', 501, 'ADD', 1000000,
                 1000000, 1000000, 1, 'preserved manual credit', 30
             );
             INSERT INTO credit_transaction (
                 id, credit_account_id, kind, amount_picos, manager_operation_id,
                 request_record_id, replenishment_cycle_id, created_at
             ) VALUES (
                 1, 501, 'MANUAL_ADD', 1000000,
                 '00000000-0000-4000-8000-000000000002', NULL, NULL, 30
             );
             INSERT INTO credit_settlement (
                 request_record_id, schema_version, api_key_id, credit_account_id,
                 fx_rate_fact_id, status, account_currency_code,
                 converted_amount_picos, failure_reason, created_at
             ) VALUES (
                 701, 1, 61, 501, 611, 'UNSETTLED', 'USD', NULL, 'RATING_FAILED', 30
             );
             COMMIT;",
        )
        .unwrap();

    run_sqlite_migrations(&mut connection).unwrap();

    assert_eq!(
        count(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations WHERE version='{CHANNEL_BASELINE_VERSION}'"
            )
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations"
        ),
        2
    );
    for (table, expected) in [
        ("api_key", 2),
        ("api_key_version", 2),
        ("api_key_credential", 2),
        ("api_key_quota_rollup", 1),
        ("api_key_version_acl_rule", 0),
        ("credit_account", 2),
        ("credit_balance_projection", 2),
        ("credit_adjustment_receipt", 1),
        ("credit_transaction", 1),
        ("credit_settlement", 0),
        ("rate_card", 1),
        ("rate_card_version", 1),
        ("manager_credential", 1),
        ("manager_auth_instance", 1),
        ("manager_totp_recovery_code", 1),
        ("fx_rate_source_state", 1),
        ("fx_rate_observation", 1),
        ("fx_rate_fact", 1),
    ] {
        assert_eq!(
            count(
                &mut connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            expected,
            "{table}"
        );
    }
    for table in [
        "provider",
        "model",
        "logical_model",
        "request_patch_variant",
        "request_record",
        "usage_fact",
        "cost_fact",
    ] {
        assert_eq!(
            count(
                &mut connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "{table}"
        );
    }
    for retired in [
        "upstream_source",
        "upstream_source_version",
        "model_version_source_binding",
        "reported_cost_evidence",
        "portable_config_import_receipt",
    ] {
        assert_eq!(
            count(
                &mut connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM sqlite_master WHERE type='table' AND name='{retired}'"
                )
            ),
            0,
            "{retired}"
        );
    }
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check"
        ),
        0
    );
    run_sqlite_migrations(&mut connection).unwrap();
}

#[test]
fn sqlite_legacy_upgrade_rolls_back_before_commit_when_preserved_rows_violate_foreign_keys() {
    let (_temporary, mut connection) = open_test_sqlite_connection("legacy-invalid-data.sqlite");
    connection
        .batch_execute(&legacy_prefix(&LEGACY_SQLITE, VERSIONS.len()))
        .unwrap();
    let graph = include_str!("../tests/fixtures/r99_schema/valid_graph.sql")
        .replace("{{TRUE}}", "1")
        .replace("{{FALSE}}", "0")
        .replace("{{BLOB8}}", "zeroblob(8)")
        .replace("{{BLOB32}}", "zeroblob(32)");
    connection
        .batch_execute(&format!("BEGIN; {graph} COMMIT;"))
        .unwrap();
    connection
        .batch_execute(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO api_key_quota_rollup (
                 api_key_id, window_kind, window_start, request_count,
                 known_token_lower_bound, token_usage_gap_count
             ) VALUES (999999, 'DAY', 0, 0, 0, 0);",
        )
        .unwrap();

    let error = run_sqlite_migrations(&mut connection).unwrap_err();
    assert!(
        error.to_string().contains("CHECK constraint failed"),
        "{error}"
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations"
        ),
        VERSIONS.len() as i64
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE type='table' AND name='upstream_source'"
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check"
        ),
        1
    );
}

#[test]
fn sqlite_current_schema_missing_a_column_index_trigger_or_registration_is_rejected() {
    for alteration in [
        "DROP INDEX uq_provider_live_name;",
        "DROP TRIGGER trg_immutable_provider_version_update;",
        "ALTER TABLE provider DROP COLUMN balance_query_config_json;",
        "DELETE FROM __diesel_schema_migrations;",
        "INSERT INTO __diesel_schema_migrations(version) VALUES ('20260101000000');",
    ] {
        let (_temporary, mut connection) = open_test_sqlite_connection("channel-partial.sqlite");
        run_sqlite_migrations(&mut connection).unwrap();
        connection.batch_execute(alteration).unwrap();
        assert!(
            run_sqlite_migrations(&mut connection).is_err(),
            "{alteration}"
        );
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM fx_rate_source_state"
            ),
            1
        );
    }
}

#[test]
fn sqlite_unknown_or_marker_view_schema_is_rejected_before_registration_reads() {
    for fixture in [
        "CREATE TABLE mystery (id INTEGER PRIMARY KEY); INSERT INTO mystery VALUES (1);",
        "CREATE TABLE sqlitex_user_data (id INTEGER PRIMARY KEY);",
        "CREATE VIEW unexpected_view AS SELECT 1 AS id;",
        "CREATE VIEW __diesel_schema_migrations AS SELECT nonexistent_function() AS version;",
        "CREATE TABLE __diesel_schema_migrations(version TEXT);",
    ] {
        let (_temporary, mut connection) = open_test_sqlite_connection("unknown-catalog.sqlite");
        connection.batch_execute(fixture).unwrap();
        let error = run_sqlite_migrations(&mut connection).unwrap_err();
        assert!(
            error.to_string().contains("unknown or partial schema"),
            "{error}"
        );
        assert!(!error.to_string().contains("nonexistent_function"));
    }
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
fn postgres_channel_loader_installs_restarts_and_preserves_financial_schema() {
    let (url, mut connection) = reset_dedicated_postgres_connection();
    run_postgres_migrations(&mut connection).unwrap();
    run_postgres_migrations(&mut connection).unwrap();
    let count = diesel::sql_query("SELECT COUNT(*) AS count FROM __diesel_schema_migrations")
        .get_result::<CountRow>(&mut connection)
        .unwrap()
        .count;
    assert_eq!(count, 2);
    let usd_columns = diesel::sql_query(
        "SELECT COUNT(*) AS count FROM information_schema.columns WHERE table_schema=current_schema()
         AND table_name='cost_analysis_measure_projection'
         AND column_name IN ('usd_coverage','usd_amount_picos','usd_capture_source')"
    ).get_result::<CountRow>(&mut connection).unwrap().count;
    assert_eq!(usd_columns, 3);
    drop(connection);
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
fn postgres_incomplete_legacy_prefixes_are_refused_without_upgrading() {
    for prefix in 1..5 {
        let mut connection = crate::channel_migration_smoke_tests::isolated_postgres_connection();
        connection
            .batch_execute(&legacy_prefix(&LEGACY_POSTGRES, prefix))
            .unwrap();
        let error = run_postgres_migrations(&mut connection).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("incomplete retired migration chain"),
            "prefix {prefix}: {error}"
        );
        let registered =
            diesel::sql_query("SELECT COUNT(*) AS count FROM __diesel_schema_migrations")
                .get_result::<CountRow>(&mut connection)
                .unwrap()
                .count;
        assert_eq!(registered, prefix as i64);
        connection.batch_execute("ROLLBACK;").unwrap();
    }
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
fn postgres_complete_terminal_legacy_schema_upgrades_in_place_and_preserves_unrelated_domains() {
    let (url, mut connection) = reset_dedicated_postgres_connection();
    connection
        .batch_execute(&legacy_prefix(&LEGACY_POSTGRES, VERSIONS.len()))
        .unwrap();
    let graph = postgres_fixture(include_str!("../tests/fixtures/r99_schema/valid_graph.sql"));
    connection.batch_execute(&graph).unwrap();

    run_postgres_migrations(&mut connection).unwrap();

    let count_pg = |connection: &mut PgConnection, sql: &str| {
        diesel::sql_query(sql)
            .get_result::<CountRow>(connection)
            .unwrap()
            .count
    };
    assert_eq!(
        count_pg(
            &mut connection,
            &format!(
                "SELECT COUNT(*) AS count FROM __diesel_schema_migrations WHERE version='{CHANNEL_BASELINE_VERSION}'"
            )
        ),
        1
    );
    assert_eq!(
        count_pg(
            &mut connection,
            "SELECT COUNT(*) AS count FROM __diesel_schema_migrations"
        ),
        2
    );
    for (table, expected) in [
        ("api_key", 2),
        ("api_key_version", 2),
        ("api_key_credential", 2),
        ("credit_account", 2),
        ("credit_balance_projection", 2),
        ("rate_card", 1),
        ("rate_card_version", 1),
        ("fx_rate_source_state", 1),
        ("fx_rate_observation", 1),
        ("fx_rate_fact", 1),
    ] {
        assert_eq!(
            count_pg(
                &mut connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            expected,
            "{table}"
        );
    }
    for table in [
        "provider",
        "model",
        "logical_model",
        "request_patch_variant",
        "request_record",
        "usage_fact",
        "cost_fact",
        "credit_settlement",
    ] {
        assert_eq!(
            count_pg(
                &mut connection,
                &format!("SELECT COUNT(*) AS count FROM {table}")
            ),
            0,
            "{table}"
        );
    }
    for retired in [
        "upstream_source",
        "upstream_source_version",
        "model_version_source_binding",
        "reported_cost_evidence",
        "portable_config_import_receipt",
    ] {
        assert_eq!(
            count_pg(
                &mut connection,
                &format!(
                    "SELECT COUNT(*) AS count FROM pg_catalog.pg_class WHERE relnamespace=current_schema()::regnamespace AND relname='{retired}'"
                )
            ),
            0,
            "{retired}"
        );
    }
    run_postgres_migrations(&mut connection).unwrap();
    drop(connection);
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
fn postgres_non_table_relations_and_function_only_schemas_are_not_empty() {
    for fixture in [
        "CREATE VIEW unexpected_relation AS SELECT 1 AS id;",
        "CREATE MATERIALIZED VIEW unexpected_relation AS SELECT 1 AS id;",
        "CREATE SEQUENCE unexpected_relation;",
        "CREATE FUNCTION unexpected_function() RETURNS integer LANGUAGE SQL AS 'SELECT 1';",
    ] {
        let mut connection = crate::channel_migration_smoke_tests::isolated_postgres_connection();
        connection.batch_execute(fixture).unwrap();
        assert!(run_postgres_migrations(&mut connection).is_err());
        let marker = diesel::sql_query(
            "SELECT COUNT(*) AS count FROM pg_catalog.pg_class WHERE relnamespace=current_schema()::regnamespace
             AND relname='__diesel_schema_migrations'"
        ).get_result::<CountRow>(&mut connection).unwrap().count;
        assert_eq!(marker, 0);
        connection.batch_execute("ROLLBACK;").unwrap();
    }
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
fn postgres_missing_constraints_or_disabled_fk_triggers_are_refused() {
    for alteration in [
        "ALTER TABLE model_version DROP CONSTRAINT model_version_provider_id_model_id_fkey;",
        "ALTER TABLE model_version DISABLE TRIGGER ALL;",
        "DROP FUNCTION r101_channel_snapshot_matches_record() CASCADE;",
        "ALTER TABLE provider ALTER COLUMN provider_key DROP NOT NULL;",
    ] {
        let (url, mut connection) = reset_dedicated_postgres_connection();
        run_postgres_migrations(&mut connection).unwrap();
        connection.batch_execute(alteration).unwrap();
        assert!(
            run_postgres_migrations(&mut connection).is_err(),
            "{alteration}"
        );
        drop(connection);
        TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
    }
}

#[test]
fn sqlite_increment_foreign_key_failure_rolls_back_schema_markers_and_all_old_values() {
    #[derive(QueryableByName)]
    struct TextRow {
        #[diesel(sql_type = diesel::sql_types::Text)]
        value: String,
    }
    let file = |name: &str| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/r103_upgrade")
                .join(name),
        )
        .unwrap()
    };
    let (_temporary, mut connection) = open_test_sqlite_connection("failed-r103-upgrade.sqlite");
    let preserved_rows = |connection: &mut SqliteConnection, layout: &serde_json::Value| {
        layout["tables"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(table, entry)| {
                let columns = entry["columns"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .map(|column| format!("\"{column}\""))
                    .collect::<Vec<_>>();
                let expression = columns
                    .iter()
                    .map(|column| format!("quote({column})"))
                    .collect::<Vec<_>>()
                    .join(" || ',' || ");
                let sql = format!(
                    "SELECT {expression} AS value FROM \"{table}\" ORDER BY {}",
                    columns.join(",")
                );
                (
                    table.clone(),
                    diesel::sql_query(sql)
                        .load::<TextRow>(connection)
                        .unwrap()
                        .into_iter()
                        .map(|row| row.value)
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    connection.batch_execute(&file("sqlite_r101.sql")).unwrap();
    connection.batch_execute("CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP); INSERT INTO __diesel_schema_migrations(version) VALUES('20260916090000');").unwrap();
    connection
        .batch_execute(&file("sqlite_success.sql"))
        .unwrap();
    // A structurally exact admitted database may still contain a broken old
    // reference left by an external writer with foreign_keys disabled.
    connection.batch_execute("PRAGMA foreign_keys=OFF; INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(991,990,1,1,'orphan','orphan',TRUE,TRUE,1); PRAGMA foreign_keys=ON;").unwrap();
    let layout: serde_json::Value = serde_json::from_str(&file("r101_layout.json")).unwrap();
    let old_values = preserved_rows(&mut connection, &layout);
    let catalog = |connection: &mut SqliteConnection| {
        diesel::sql_query("SELECT type || ':' || name || ':' || coalesce(sql,'') AS value FROM sqlite_master WHERE name NOT GLOB 'sqlite_*' ORDER BY type,name")
            .load::<TextRow>(connection).unwrap().into_iter().map(|row| row.value).collect::<Vec<_>>()
    };
    let old_catalog = catalog(&mut connection);
    assert!(run_sqlite_migrations(&mut connection).is_err());
    assert_eq!(
        old_catalog,
        catalog(&mut connection),
        "failed increment must restore the exact original schema"
    );
    assert_eq!(
        old_values,
        preserved_rows(&mut connection, &layout),
        "failed increment must not partially rewrite old business facts"
    );
    let versions = diesel::sql_query(
        "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version",
    )
    .load::<TextRow>(&mut connection)
    .unwrap();
    assert_eq!(
        versions
            .iter()
            .map(|row| row.value.as_str())
            .collect::<Vec<_>>(),
        ["20260916090000"]
    );
    let foreign_keys =
        diesel::sql_query("SELECT CAST(foreign_keys AS TEXT) AS value FROM pragma_foreign_keys")
            .get_result::<TextRow>(&mut connection)
            .unwrap();
    assert_eq!(
        foreign_keys.value, "1",
        "foreign key enforcement must be restored even after rollback"
    );
}
