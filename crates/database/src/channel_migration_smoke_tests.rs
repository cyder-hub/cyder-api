//! Direct new-baseline constraint coverage, independent of the runtime loader.
//! Loader installation/rejection and repository/CAS gates are separate tests.

use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

const SQLITE_BASELINE: &str =
    include_str!("../migrations/sqlite_channel/2026-09-16-090000_r101_channel_baseline/up.sql");
const SQLITE_ROLLBACK: &str =
    include_str!("../migrations/sqlite_channel/2026-09-16-090000_r101_channel_baseline/down.sql");
const POSTGRES_BASELINE: &str =
    include_str!("../migrations/postgres_channel/2026-09-16-090000_r101_channel_baseline/up.sql");
const POSTGRES_ROLLBACK: &str =
    include_str!("../migrations/postgres_channel/2026-09-16-090000_r101_channel_baseline/down.sql");
const CONFIG_GRAPH: &str = include_str!("../tests/fixtures/channel_schema/config_graph.sql");
const DISPATCHED_RECORD: &str =
    include_str!("../tests/fixtures/channel_schema/dispatched_record.sql");

// Single-column current-version references must not be enough: the version
// must belong to this exact root even when the referenced ID exists.
const FOREIGN_CURRENT_POINTERS: [&str; 2] = [
    "UPDATE provider SET current_version_id=66, revision=1, updated_at=1 WHERE id=1;",
    "UPDATE model SET current_version_id=77, revision=1, updated_at=1 WHERE id=2;",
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

fn count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("channel schema count should query")
        .count
}

fn sqlite_fixture(sql: &str) -> String {
    sql.replace("{{TRUE}}", "1")
        .replace("{{FALSE}}", "0")
        .replace("{{BLOB8}}", "zeroblob(8)")
        .replace("{{BLOB32}}", "zeroblob(32)")
}

fn config_connection() -> (tempfile::TempDir, SqliteConnection) {
    let (temporary, mut connection) =
        crate::open_test_sqlite_connection("channel-constraints.sqlite");
    connection.batch_execute(SQLITE_BASELINE).unwrap();
    connection.batch_execute("BEGIN;").unwrap();
    connection
        .batch_execute(&sqlite_fixture(CONFIG_GRAPH))
        .unwrap();
    connection.batch_execute("COMMIT;").unwrap();
    (temporary, connection)
}

#[test]
fn sqlite_channel_baseline_installs_fifty_tables_with_bounded_columns_and_rolls_back() {
    let (_temporary, mut connection) = crate::open_test_sqlite_connection("channel-install.sqlite");
    connection.batch_execute("BEGIN;").unwrap();
    connection.batch_execute(SQLITE_BASELINE).unwrap();
    connection.batch_execute("COMMIT;").unwrap();
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master
             WHERE type='table' AND name NOT GLOB 'sqlite_*'",
        ),
        50
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT MAX((SELECT COUNT(*) FROM pragma_table_info(s.name))) AS count
             FROM sqlite_master AS s WHERE s.type='table'",
        ),
        31
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pragma_foreign_key_check",
        ),
        0
    );
    connection.batch_execute("BEGIN;").unwrap();
    connection.batch_execute(SQLITE_ROLLBACK).unwrap();
    connection.batch_execute("COMMIT;").unwrap();
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE name NOT GLOB 'sqlite_*'",
        ),
        0
    );
}

#[test]
fn sqlite_channel_config_versions_and_json_shape_are_closed_at_the_storage_boundary() {
    for (label, channel, version, json) in [
        ("unknown channel", "UNKNOWN", 1, "{}"),
        ("unknown config version", "OPENAI", 2, "{}"),
        ("invalid JSON", "OPENAI", 1, "not-json"),
        ("non-object JSON", "OPENAI", 1, "[]"),
    ] {
        let (_temporary, mut connection) = config_connection();
        let sql = format!(
            "INSERT INTO provider_version (id, provider_id, version_no, name,
             is_enabled, credential_selection_mode, channel_type,
             config_structure_version, config_json, created_at)
             VALUES (12, 1, 2, 'provider-at-dispatch', 1, 'QUEUE', '{channel}', {version}, '{json}', 1);"
        );
        assert!(connection.batch_execute(&sql).is_err(), "{label}");
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM provider_version"
            ),
            2
        );
    }
    let (_temporary, mut connection) = config_connection();
    assert!(
        connection
            .batch_execute(
                "INSERT INTO provider_version (id, provider_id, version_no, name,
                 is_enabled, credential_selection_mode, channel_type,
                 config_structure_version, config_json, created_at)
                 VALUES (12, 1, 2, 'provider-at-dispatch', 1, 'QUEUE', 'OPENAI', 1,
                 '{\"padding\":\"' || hex(zeroblob(4096)) || '\"}', 1);",
            )
            .is_err()
    );
}

#[test]
fn sqlite_channel_model_versions_and_credentials_cannot_change_instance_ownership() {
    for sql in [
        "INSERT INTO model_version (id, model_id, provider_id, version_no, public_name,
         upstream_model_name, is_enabled, direct_access_enabled, created_at)
         VALUES (23, 2, 6, 2, 'model', 'remote-model', 1, 1, 1);",
        "UPDATE provider_credential SET provider_id=6, updated_at=1 WHERE id=5;",
        "UPDATE provider_credential SET credential_form='VERTEX_SERVICE_ACCOUNT', updated_at=1 WHERE id=5;",
        "UPDATE provider_version SET channel_type='VERTEX_AI' WHERE id=11;",
        "UPDATE model_version SET provider_id=6 WHERE id=22;",
    ] {
        let (_temporary, mut connection) = config_connection();
        assert!(connection.batch_execute(sql).is_err(), "{sql}");
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM provider_credential WHERE id=5 AND provider_id=1 AND credential_form='API_KEY'"
            ),
            1
        );
    }
}

#[test]
fn sqlite_channel_roots_reject_existing_foreign_current_versions_at_commit() {
    for sql in FOREIGN_CURRENT_POINTERS {
        let (_temporary, mut connection) = config_connection();
        connection.batch_execute("BEGIN;").unwrap();
        connection.batch_execute(sql).unwrap();
        assert!(connection.batch_execute("COMMIT;").is_err(), "{sql}");
        connection.batch_execute("ROLLBACK;").unwrap();
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM provider WHERE id=1 AND current_version_id=11 AND revision=0"
            ),
            1
        );
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM model WHERE id=2 AND current_version_id=22 AND revision=0"
            ),
            1
        );
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM pragma_foreign_key_check"
            ),
            0
        );
    }
}

#[test]
fn sqlite_channel_dispatched_record_cannot_commit_without_its_owned_frozen_snapshot() {
    let (_temporary, mut connection) = config_connection();
    let parent = DISPATCHED_RECORD
        .split("INSERT INTO request_channel_api_snapshot")
        .next()
        .unwrap();
    connection.batch_execute("BEGIN;").unwrap();
    connection.batch_execute(parent).unwrap();
    assert!(connection.batch_execute("COMMIT;").is_err());
    connection.batch_execute("ROLLBACK;").unwrap();
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_record"
        ),
        0
    );
}

#[test]
fn sqlite_channel_snapshot_preserves_old_api_and_credential_form_after_type_switch() {
    let (_temporary, mut connection) = config_connection();
    connection.batch_execute("BEGIN;").unwrap();
    connection
        .batch_execute(&sqlite_fixture(DISPATCHED_RECORD))
        .unwrap();
    connection.batch_execute("COMMIT;").unwrap();
    connection.batch_execute("BEGIN;").unwrap();
    connection.batch_execute(
        "INSERT INTO provider_version (id, provider_id, version_no, name,
         is_enabled, credential_selection_mode, channel_type,
         config_structure_version, config_json, created_at)
         VALUES (12, 1, 2, 'provider-at-dispatch', 1, 'QUEUE', 'VERTEX_AI', 1,
         '{\"project\":\"fixture-project\",\"location\":\"global\",\"use_proxy\":false}', 1);
         UPDATE provider SET current_version_id=12, revision=1, updated_at=1 WHERE id=1 AND revision=0;",
    ).unwrap();
    connection.batch_execute("COMMIT;").unwrap();
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_channel_api_snapshot WHERE provider_version_id=11 AND channel_type='OPENAI' AND api_id='responses' AND credential_form='API_KEY'"
        ),
        1
    );
    assert_eq!(
        count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM provider_credential WHERE id=5 AND credential_form='API_KEY' AND deleted_at IS NULL AND is_enabled=1"
        ),
        1
    );
    assert!(connection.batch_execute("UPDATE request_channel_api_snapshot SET channel_type='VERTEX_AI' WHERE request_record_id=100;").is_err());
    connection
        .batch_execute("UPDATE provider SET revision=2, updated_at=2 WHERE id=1 AND revision=0;")
        .unwrap();
    assert_eq!(
        count(&mut connection, "SELECT changes() AS count"),
        0,
        "stale revision must not update the root"
    );
}

#[test]
fn sqlite_channel_snapshot_rejects_wrong_contract_scope_conflicts_and_wire_reason() {
    for (before, after) in [
        (
            "'OPENAI', 'responses', 'RESPONSES', 1",
            "'OPENAI', 'responses', 'RESPONSES', 2",
        ),
        (
            "'OPENAI', 'responses', 'RESPONSES'",
            "'OPENAI', 'chat_completions', 'RESPONSES'",
        ),
        ("'CHANNEL_DEFAULT'", "'PROTOCOL_MATCH'"),
        ("\"provider_id\":1", "\"provider_id\":6"),
        ("\"model_id\":2", "\"model_id\":7"),
        (
            "\"request_contract\":\"RESPONSES\"",
            "\"request_contract\":\"CHAT_COMPLETIONS\"",
        ),
        ("\"executable\":true", "\"executable\":false"),
        ("\"has_conflicts\":false", "\"has_conflicts\":true"),
        ("{{BLOB32}}, 'POST'", "{{BLOB32}}, NULL"),
    ] {
        let (_temporary, mut connection) = config_connection();
        assert_eq!(DISPATCHED_RECORD.matches(before).count(), 1);
        let invalid = sqlite_fixture(&DISPATCHED_RECORD.replace(before, after));
        connection.batch_execute("BEGIN;").unwrap();
        assert!(
            connection.batch_execute(&invalid).is_err(),
            "{before} => {after}"
        );
        connection.batch_execute("ROLLBACK;").unwrap();
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_record"
            ),
            0
        );
        assert_eq!(
            count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM request_channel_api_snapshot"
            ),
            0
        );
    }
}

fn postgres_fixture(sql: &str) -> String {
    sql.replace("{{TRUE}}", "true")
        .replace("{{FALSE}}", "false")
        .replace("{{BLOB8}}", "decode(repeat('00',8),'hex')")
        .replace("{{BLOB32}}", "decode(repeat('00',32),'hex')")
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("PostgreSQL channel schema count should query")
        .count
}

fn is_dedicated_loopback_url(database_url: &str) -> bool {
    if database_url.contains('?') || database_url.contains('#') {
        return false;
    }
    let Some((authority, database)) = database_url
        .strip_prefix("postgres://")
        .or_else(|| database_url.strip_prefix("postgresql://"))
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    if database != "cyder_schema_test" {
        return false;
    }
    let host_port = authority.rsplit('@').next().unwrap_or_default();
    let Some(port) = host_port
        .strip_prefix("127.0.0.1:")
        .or_else(|| host_port.strip_prefix("localhost:"))
        .or_else(|| host_port.strip_prefix("[::1]:"))
    else {
        return false;
    };
    !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|port| port != 0)
}

#[test]
fn channel_postgres_guard_rejects_multi_host_overrides_and_other_databases_before_connect() {
    for valid in [
        "postgres://postgres@127.0.0.1:32830/cyder_schema_test",
        "postgresql://postgres:fixture@localhost:5432/cyder_schema_test",
        "postgres://postgres@[::1]:5432/cyder_schema_test",
    ] {
        assert!(is_dedicated_loopback_url(valid));
    }
    for invalid in [
        "postgres://postgres@127.0.0.1:5432,remote:5432/cyder_schema_test",
        "postgres://postgres@127.0.0.1:5432/cyder_schema_test?host=remote",
        "postgres://postgres@127.0.0.1:5432/cyder_schema_test#fragment",
        "postgres://postgres@remote:5432/cyder_schema_test",
        "postgres://postgres@127.0.0.1:5432/production",
        "postgres://postgres@127.0.0.1:5432/cyder_schema_test/extra",
        "postgres://postgres@127.0.0.1:0/cyder_schema_test",
        "postgres://postgres@127.0.0.1:65536/cyder_schema_test",
        "postgres://postgres@127.0.0.1:+5432/cyder_schema_test",
        "postgres://postgres@localhost:/cyder_schema_test",
        "postgres://postgres@[::1]:5432,remote:5432/cyder_schema_test",
        "http://postgres@127.0.0.1:5432/cyder_schema_test",
    ] {
        assert!(!is_dedicated_loopback_url(invalid));
    }
}

pub(super) fn isolated_postgres_connection() -> PgConnection {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must select the dedicated test database");
    assert!(
        is_dedicated_loopback_url(&database_url),
        "channel schema tests require the dedicated single-loopback URL without overrides"
    );
    let mut connection = PgConnection::establish(&database_url).unwrap();
    assert_eq!(
        diesel::sql_query("SELECT current_database()::text AS value")
            .get_result::<TextRow>(&mut connection)
            .unwrap()
            .value,
        "cyder_schema_test"
    );
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT current_setting('server_version_num')::bigint / 10000 AS count",
        ),
        17
    );
    let schema = format!("r101_channel_{}", uuid::Uuid::new_v4().simple());
    // No reset of public or a shared schema. Panic/connection drop also rolls
    // this transaction back, including all fixture DDL and function objects.
    connection
        .batch_execute(&format!(
            "BEGIN; CREATE SCHEMA {schema}; SET LOCAL search_path TO {schema};"
        ))
        .unwrap();
    connection
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
fn postgres_channel_baseline_installs_fifty_tables_and_rolls_back_all_owned_objects() {
    let mut connection = isolated_postgres_connection();
    connection.batch_execute(POSTGRES_BASELINE).unwrap();
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE'"
        ),
        50
    );
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT MAX(columns) AS count FROM (SELECT COUNT(*) AS columns FROM information_schema.columns WHERE table_schema=current_schema() GROUP BY table_name) AS tables"
        ),
        31
    );
    connection.batch_execute(POSTGRES_ROLLBACK).unwrap();
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pg_catalog.pg_class WHERE relnamespace=current_schema()::regnamespace"
        ),
        0
    );
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pg_catalog.pg_proc WHERE pronamespace=current_schema()::regnamespace"
        ),
        0
    );
    connection.batch_execute("ROLLBACK;").unwrap();
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
fn postgres_channel_snapshot_and_existing_credentials_survive_instance_type_switch() {
    let mut connection = isolated_postgres_connection();
    connection.batch_execute(POSTGRES_BASELINE).unwrap();
    connection
        .batch_execute(&postgres_fixture(CONFIG_GRAPH))
        .unwrap();
    connection
        .batch_execute(&postgres_fixture(DISPATCHED_RECORD))
        .unwrap();
    connection
        .batch_execute("SET CONSTRAINTS ALL IMMEDIATE;")
        .unwrap();
    connection.batch_execute(
        "INSERT INTO provider_version (id, provider_id, version_no, name,
         is_enabled, credential_selection_mode, channel_type,
         config_structure_version, config_json, created_at)
         VALUES (12, 1, 2, 'provider-at-dispatch', true, 'QUEUE', 'VERTEX_AI', 1,
         '{\"project\":\"fixture-project\",\"location\":\"global\",\"use_proxy\":false}', 1);
         UPDATE provider SET current_version_id=12, revision=1, updated_at=1 WHERE id=1 AND revision=0;",
    ).unwrap();
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM request_channel_api_snapshot WHERE provider_version_id=11 AND channel_type='OPENAI' AND api_id='responses' AND credential_form='API_KEY'"
        ),
        1
    );
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM provider_credential WHERE id=5 AND credential_form='API_KEY' AND deleted_at IS NULL AND is_enabled"
        ),
        1
    );
    assert_eq!(
        postgres_count(
            &mut connection,
            "WITH updated AS (UPDATE provider SET revision=2, updated_at=2 WHERE id=1 AND revision=0 RETURNING 1) SELECT COUNT(*) AS count FROM updated"
        ),
        0
    );
    for sql in [
        "UPDATE provider SET revision=0 WHERE id=1;",
        "UPDATE provider_credential SET credential_form='VERTEX_SERVICE_ACCOUNT', updated_at=1 WHERE id=5;",
        "UPDATE request_channel_api_snapshot SET channel_type='VERTEX_AI' WHERE request_record_id=100;",
    ] {
        connection
            .batch_execute("SAVEPOINT rejected_mutation;")
            .unwrap();
        assert!(connection.batch_execute(sql).is_err(), "{sql}");
        connection
            .batch_execute("ROLLBACK TO rejected_mutation; RELEASE rejected_mutation;")
            .unwrap();
    }
    connection.batch_execute("ROLLBACK;").unwrap();
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
fn postgres_channel_roots_reject_existing_foreign_current_versions_at_transaction_boundary() {
    let mut connection = isolated_postgres_connection();
    connection.batch_execute(POSTGRES_BASELINE).unwrap();
    connection
        .batch_execute(&postgres_fixture(CONFIG_GRAPH))
        .unwrap();
    connection
        .batch_execute("SET CONSTRAINTS ALL IMMEDIATE; SET CONSTRAINTS ALL DEFERRED;")
        .unwrap();
    for sql in FOREIGN_CURRENT_POINTERS {
        connection
            .batch_execute("SAVEPOINT foreign_current;")
            .unwrap();
        connection.batch_execute(sql).unwrap();
        assert!(
            connection
                .batch_execute("SET CONSTRAINTS ALL IMMEDIATE;")
                .is_err(),
            "{sql}"
        );
        connection
            .batch_execute("ROLLBACK TO foreign_current; RELEASE foreign_current;")
            .unwrap();
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM provider WHERE id=1 AND current_version_id=11 AND revision=0"
            ),
            1
        );
        assert_eq!(
            postgres_count(
                &mut connection,
                "SELECT COUNT(*) AS count FROM model WHERE id=2 AND current_version_id=22 AND revision=0"
            ),
            1
        );
    }
    connection
        .batch_execute("SET CONSTRAINTS ALL IMMEDIATE; ROLLBACK;")
        .unwrap();
}

#[test]
#[ignore = "requires PostgreSQL 17 dedicated loopback cyder_schema_test"]
fn postgres_channel_dispatched_record_requires_its_frozen_snapshot_at_transaction_boundary() {
    let mut connection = isolated_postgres_connection();
    connection.batch_execute(POSTGRES_BASELINE).unwrap();
    connection
        .batch_execute(&postgres_fixture(CONFIG_GRAPH))
        .unwrap();
    let parent = DISPATCHED_RECORD
        .split("INSERT INTO request_channel_api_snapshot")
        .next()
        .unwrap();
    connection.batch_execute(parent).unwrap();
    assert!(
        connection
            .batch_execute("SET CONSTRAINTS ALL IMMEDIATE;")
            .is_err()
    );
    connection.batch_execute("ROLLBACK;").unwrap();
}
