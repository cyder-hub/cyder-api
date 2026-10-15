//! Dedicated PostgreSQL 17 acceptance for the periodic-pricing increment.
//! The database name, loopback host, server version and account are guarded
//! before the test resets its own schema.

#[path = "fixtures/periodic_pricing/mod.rs"]
mod fixture;

use std::{env, sync::Arc};

use cyder_database::{
    DatabaseIoConfig, TestDatabase, catalog_v2::CatalogV2Repository,
    pricing_schedule::historical::PricingScheduleRepository, runtime::DatabaseRuntime,
    startup::StartupDatabaseConnection,
};
use cyder_domain::id::IdGenerator;
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

const EXPECTED_DATABASE: &str = "cyder_periodic_pricing_test";
const OLD_VERSIONS: &str = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP); INSERT INTO __diesel_schema_migrations(version) VALUES ('20260916090000'),('20260918090000'),('20260919090000'),('20260920090000'),('20260920100000'),('20260921090000'),('20260921100000'),('20260921110000'),('20260922090000'),('20260922100000'),('20260923100000'),('20260923110000');";
const OLD_PREFIX: &[&str] = &[
    include_str!("../migrations/postgres_r102/2026-09-16-090000_r101_channel_baseline/up.sql"),
    include_str!("../migrations/postgres_r102/2026-09-18-090000_r103_channel_policy/up.sql"),
    include_str!("../migrations/postgres_r102/2026-09-19-090000_r102_image_capability/up.sql"),
    include_str!("../migrations/postgres_r102/2026-09-20-090000_rate_card_root_binding/up.sql"),
    include_str!("../migrations/postgres_r102/2026-09-20-100000_r106_r108_channels/up.sql"),
    include_str!("../migrations/postgres_r102/2026-09-21-090000_r104_r107_channels/up.sql"),
    include_str!(
        "../migrations/postgres_r102/2026-09-21-100000_model_billing_profile_defaults/up.sql"
    ),
    include_str!(
        "../migrations/postgres_r102/2026-09-21-110000_request_channel_snapshot_invariants/up.sql"
    ),
    include_str!("../migrations/postgres_r102/2026-09-22-090000_diagnostic_settings/up.sql"),
    include_str!("../migrations/postgres_r102/2026-09-22-100000_request_diagnostic_context/up.sql"),
    include_str!("../migrations/postgres_r102/2026-09-23-100000_diagnostic_template_v2/up.sql"),
    include_str!("../migrations/postgres_r102/2026-09-23-110000_r105_r109_channels/up.sql"),
];

fn dedicated_url() -> String {
    let url = env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must select the dedicated PostgreSQL 17 database");
    let rest = url
        .strip_prefix("postgres://")
        .expect("test URL must use postgres://");
    let (authority, database) = rest.split_once('/').expect("test URL needs a database");
    assert_eq!(database, EXPECTED_DATABASE);
    assert!(!rest.contains('?') && !rest.contains('#'));
    let host_port = authority.rsplit('@').next().unwrap();
    let (host, port) = host_port
        .split_once(':')
        .expect("test URL needs a loopback port");
    assert!(host == "127.0.0.1" || host == "localhost");
    assert!(port.parse::<u16>().is_ok_and(|value| value > 0));
    url
}

fn reset(url: &str) {
    TestDatabase::reset_dedicated_postgres17_schema(url, EXPECTED_DATABASE, "postgres");
}

fn connection(url: &str) -> PgConnection {
    PgConnection::establish(url).expect("dedicated PostgreSQL should connect")
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(Debug, PartialEq, Eq, QueryableByName)]
struct RetainedSnapshot {
    #[diesel(sql_type = Text)]
    payload_digest: String,
    #[diesel(sql_type = BigInt)]
    version_count: i64,
    #[diesel(sql_type = BigInt)]
    window_count: i64,
    #[diesel(sql_type = Text)]
    cost_digest: String,
    #[diesel(sql_type = BigInt)]
    cost_version_id: i64,
    #[diesel(sql_type = BigInt)]
    unit_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    line_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    settlement_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    debit_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    available_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    consumed_amount_picos: i64,
}

fn snapshot(conn: &mut PgConnection) -> RetainedSnapshot {
    diesel::sql_query("SELECT encode(v.canonical_sha256,'hex') AS payload_digest, (SELECT COUNT(*) FROM rate_card_version WHERE rate_card_id=100) AS version_count, (SELECT COUNT(*) FROM rate_schedule_window w JOIN rate_price_profile p ON p.id=w.price_profile_id WHERE p.rate_card_version_id=102) AS window_count, encode(f.canonical_sha256,'hex') AS cost_digest, cc.rate_card_version_id AS cost_version_id, l.unit_amount_picos, l.amount_picos AS line_amount_picos, s.converted_amount_picos AS settlement_amount_picos, t.amount_picos AS debit_amount_picos, b.available_amount_picos, b.consumed_amount_picos FROM rate_card_version v JOIN cost_component cc ON cc.rate_card_version_id=v.id AND cc.request_record_id=1001 JOIN cost_fact f ON f.request_record_id=cc.request_record_id JOIN cost_line l ON l.request_record_id=cc.request_record_id AND l.component_ordinal=cc.component_ordinal JOIN credit_settlement s ON s.request_record_id=cc.request_record_id JOIN credit_transaction t ON t.request_record_id=cc.request_record_id AND t.kind='COST_DEBIT' JOIN credit_balance_projection b ON b.credit_account_id=t.credit_account_id WHERE v.id=102")
        .get_result::<RetainedSnapshot>(conn).unwrap()
}

fn marker_count(conn: &mut PgConnection) -> i64 {
    diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations")
        .get_result::<CountRow>(conn)
        .unwrap()
        .value
}

fn table_count(conn: &mut PgConnection, name: &str) -> i64 {
    diesel::sql_query("SELECT COUNT(*) AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_name=$1")
        .bind::<Text, _>(name)
        .get_result::<CountRow>(conn).unwrap().value
}

fn install_old_prefix(conn: &mut PgConnection) {
    for sql in OLD_PREFIX {
        conn.batch_execute(sql)
            .expect("old PostgreSQL migration should install");
    }
    conn.batch_execute(OLD_VERSIONS)
        .expect("old migration registration should install");
}

async fn seed_old(url: &str) {
    let runtime = DatabaseRuntime::connect(
        url,
        5,
        DatabaseIoConfig::default(),
        Arc::new(IdGenerator::new(0)),
    )
    .await
    .expect("old prefix runtime should connect");
    fixture::seed_cards(&runtime).await;
    runtime.close_and_drain().await;
    connection(url)
        .batch_execute(include_str!(
            "fixtures/periodic_pricing/retained_finance_postgres.sql"
        ))
        .expect("retained PostgreSQL finance should persist");
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL"]
async fn periodic_pricing_postgres17_empty_retained_and_rollback() {
    let url = dedicated_url();
    let config = DatabaseIoConfig::default();

    reset(&url);
    drop(
        StartupDatabaseConnection::establish_source_for_test(&url, config.sqlite_busy_timeout())
            .unwrap(),
    );
    let mut conn = connection(&url);
    assert_eq!(marker_count(&mut conn), 16);
    assert_eq!(table_count(&mut conn, "pricing_schedule"), 1);
    drop(conn);

    reset(&url);
    let mut conn = connection(&url);
    install_old_prefix(&mut conn);
    assert_eq!(marker_count(&mut conn), 12);
    drop(conn);
    seed_old(&url).await;
    let mut conn = connection(&url);
    let before = snapshot(&mut conn);
    assert_eq!(
        before.payload_digest.to_uppercase(),
        "6DD2976361BBC54E758075D32FF525C7D656C61B214C3138D1B1BBA6B768609B"
    );
    assert_eq!(
        (
            before.version_count,
            before.window_count,
            before.cost_version_id
        ),
        (4, 2, 102)
    );
    assert_eq!(
        (
            before.unit_amount_picos,
            before.line_amount_picos,
            before.settlement_amount_picos,
            before.debit_amount_picos
        ),
        (60, 60, 60, -60)
    );
    assert_eq!(
        (before.available_amount_picos, before.consumed_amount_picos),
        (940, 60)
    );
    drop(conn);
    drop(
        StartupDatabaseConnection::establish_source_for_test(&url, config.sqlite_busy_timeout())
            .unwrap(),
    );
    let mut conn = connection(&url);
    assert_eq!(marker_count(&mut conn), 16);
    assert_eq!(snapshot(&mut conn), before);
    drop(conn);
    let runtime = DatabaseRuntime::connect(&url, 5, config.clone(), Arc::new(IdGenerator::new(0)))
        .await
        .unwrap();
    assert_eq!(
        CatalogV2Repository::get_rate_card(
            &runtime,
            fixture::RATE_CARD_ID,
            fixture::at("2026-09-23T00:00:00Z")
        )
        .await
        .unwrap(),
        fixture::retained_card()
    );
    let legacy =
        CatalogV2Repository::check_legacy_schedules(&runtime, fixture::at("2026-09-23T00:00:00Z"))
            .await
            .unwrap();
    assert!(legacy.scan_complete);
    assert_eq!(legacy.rate_card_count, 3);
    assert_eq!(legacy.version_count, 6);
    assert_eq!(legacy.counts.current, 1);
    assert_eq!(legacy.details[0].bound_model_ids, vec![10]);
    assert!(
        PricingScheduleRepository::list_referencing_rate_cards(
            &runtime,
            999,
            fixture::at("2026-09-23T00:00:00Z")
        )
        .await
        .unwrap()
        .is_empty()
    );
    runtime.close_and_drain().await;

    reset(&url);
    let mut conn = connection(&url);
    install_old_prefix(&mut conn);
    drop(conn);
    seed_old(&url).await;
    let mut conn = connection(&url);
    conn.batch_execute(
        "UPDATE rate_card_version SET canonical_sha256=decode('01','hex') WHERE id=101",
    )
    .unwrap();
    let before = snapshot(&mut conn);
    drop(conn);
    assert!(
        StartupDatabaseConnection::establish_source_for_test(&url, config.sqlite_busy_timeout())
            .is_err()
    );
    let mut conn = connection(&url);
    assert_eq!(marker_count(&mut conn), 12);
    assert_eq!(table_count(&mut conn, "pricing_schedule"), 0);
    assert_eq!(snapshot(&mut conn), before);
    #[derive(QueryableByName)]
    struct DigestRow {
        #[diesel(sql_type = Text)]
        value: String,
    }
    assert_eq!(
        diesel::sql_query(
            "SELECT encode(canonical_sha256,'hex') AS value FROM rate_card_version WHERE id=101"
        )
        .get_result::<DigestRow>(&mut conn)
        .unwrap()
        .value,
        "01"
    );
}
