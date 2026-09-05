use super::{
    SQLITE_ARCHIVED_UPGRADE_VERSIONS, SQLITE_CLEAN_BASELINE_MIGRATIONS, SQLITE_UPGRADE_MIGRATIONS,
    open_test_sqlite_connection, record_sqlite_migration_versions,
};
use crate::{
    TestDatabase,
    portable_config::{
        PortableConfigImportReceipt, PortableConfigReceiptLookup, PortableConfigRepository,
    },
};
use cyder_domain::portable_config::{SafeInsertSummary, SafeModuleSummary};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    migration::Migration,
    sql_types::{BigInt, Text},
    sqlite::Sqlite,
};
use diesel_migrations::MigrationHarness;

const PORTABLE_CONFIG_VERSION: &str = "20260904090000";
const SQLITE_UP: &str =
    include_str!("../migrations/sqlite/2026-09-04-090000_r94_r95_portable_config_receipt/up.sql");
const SQLITE_DOWN: &str =
    include_str!("../migrations/sqlite/2026-09-04-090000_r94_r95_portable_config_receipt/down.sql");
const POSTGRES_UP: &str =
    include_str!("../migrations/postgres/2026-09-04-090000_r94_r95_portable_config_receipt/up.sql");
const POSTGRES_DOWN: &str = include_str!(
    "../migrations/postgres/2026-09-04-090000_r94_r95_portable_config_receipt/down.sql"
);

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

fn sqlite_count(connection: &mut SqliteConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("portable config migration count should succeed")
        .count
}

fn postgres_count(connection: &mut PgConnection, sql: &str) -> i64 {
    diesel::sql_query(sql)
        .get_result::<CountRow>(connection)
        .expect("portable config PostgreSQL migration count should succeed")
        .count
}

fn migrate_sqlite_to_before_portable(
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
    let index = pending
        .iter()
        .position(|migration| migration.name().version().to_string() == PORTABLE_CONFIG_VERSION)
        .expect("Portable Config receipt migration should exist");
    let portable = pending.remove(index);
    pending.retain(|migration| {
        migration.name().version().to_string().as_str() < PORTABLE_CONFIG_VERSION
    });
    connection
        .run_migrations(&pending)
        .expect("SQLite migrations before Portable Config receipt should run");
    portable
}

#[test]
fn receipt_migration_is_paired_and_does_not_add_staging_or_business_columns() {
    for (backend, up, down) in [
        ("SQLite", SQLITE_UP, SQLITE_DOWN),
        ("PostgreSQL", POSTGRES_UP, POSTGRES_DOWN),
    ] {
        assert!(
            up.contains("portable_config_import_receipt"),
            "{backend} up table"
        );
        assert!(
            down.contains("DROP TABLE portable_config_import_receipt"),
            "{backend} down table"
        );
        for field in [
            "manifest_id",
            "package_digest",
            "container_version",
            "resource_schema_version",
            "exported_at",
            "applied_at",
            "module_counts_json",
            "apply_summary_json",
        ] {
            assert!(up.contains(field), "{backend} up must contain {field}");
        }
        assert!(
            up.contains("UNIQUE"),
            "{backend} package digest must be unique"
        );
        assert!(up.contains("CHECK (container_version = 1)"));
        assert!(up.contains("CHECK (resource_schema_version = 1)"));
        assert!(!up.contains("staging"));
        assert!(!up.contains("CREATE INDEX"));
    }
}

#[test]
fn sqlite_receipt_migration_supports_up_down_up_without_losing_the_baseline() {
    let (_temp_dir, mut connection) =
        open_test_sqlite_connection("r94-r95-portable-config-receipt.sqlite");
    let migration = migrate_sqlite_to_before_portable(&mut connection);
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE type = 'table' AND name = 'portable_config_import_receipt'",
        ),
        0
    );
    connection
        .run_migration(migration.as_ref())
        .expect("Portable Config receipt migration should apply");
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE type = 'table' AND name = 'portable_config_import_receipt'",
        ),
        1
    );
    connection
        .revert_migration(migration.as_ref())
        .expect("Portable Config receipt migration should revert");
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE type = 'table' AND name = 'portable_config_import_receipt'",
        ),
        0
    );
    connection
        .run_migration(migration.as_ref())
        .expect("Portable Config receipt migration should reapply");
    assert_eq!(
        sqlite_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM sqlite_master WHERE type = 'table' AND name = 'portable_config_import_receipt'",
        ),
        1
    );
    assert_eq!(
        sqlite_count(&mut connection, "SELECT COUNT(*) AS count FROM provider"),
        0
    );
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_R94_R95_POSTGRES_URL database"]
async fn postgres17_receipt_migration_supports_up_down_up() {
    let database_url = std::env::var("CYDER_R94_R95_POSTGRES_URL")
        .expect("CYDER_R94_R95_POSTGRES_URL must target the dedicated PG17 database");
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r94_r95_migration_test",
        "postgres",
    );
    let mut connection = PgConnection::establish(&database_url)
        .expect("dedicated PostgreSQL 17 migration database should establish");

    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pg_class WHERE relname = 'portable_config_import_receipt'",
        ),
        0
    );
    connection
        .batch_execute(POSTGRES_UP)
        .expect("Portable Config receipt migration should apply on PostgreSQL");
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pg_class WHERE relname = 'portable_config_import_receipt'",
        ),
        1
    );
    connection
        .batch_execute(POSTGRES_DOWN)
        .expect("Portable Config receipt migration should revert on PostgreSQL");
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pg_class WHERE relname = 'portable_config_import_receipt'",
        ),
        0
    );
    connection
        .batch_execute(POSTGRES_UP)
        .expect("Portable Config receipt migration should reapply on PostgreSQL");
    assert_eq!(
        postgres_count(
            &mut connection,
            "SELECT COUNT(*) AS count FROM pg_class WHERE relname = 'portable_config_import_receipt'",
        ),
        1
    );
}

#[tokio::test]
async fn eligibility_counts_all_configuration_rows_and_only_undeleted_key_verifiers() {
    let database =
        TestDatabase::new_sqlite_default("r94-r95-portable-config-eligibility.sqlite").await;
    let initial = PortableConfigRepository::configuration_eligibility(&database.runtime())
        .await
        .expect("empty target eligibility should query");
    assert!(initial.is_clean());
    assert_eq!(initial.tables.len(), 15);
    assert!(initial.tables.iter().all(|table| table.count == 0));
    assert!(initial.key_verifiers.is_empty());

    database
        .execute_sqlite_batch(
            "INSERT INTO provider (id, provider_key, name, is_enabled, deleted_at, created_at, updated_at, provider_api_key_mode)
             VALUES (9001, 'portable-provider', 'Portable Provider', FALSE, NULL, 1, 1, 'QUEUE');
             INSERT INTO provider (id, provider_key, name, is_enabled, deleted_at, created_at, updated_at, provider_api_key_mode)
             VALUES (9002, 'portable-tombstone', 'Portable Tombstone', FALSE, 2, 1, 2, 'QUEUE');
             INSERT INTO api_key (
                 id, api_key_hash, key_prefix, key_last4, name, description, default_action,
                 is_enabled, expires_at, rate_limit_rpm, max_concurrent_requests,
                 quota_daily_requests, quota_daily_tokens, quota_monthly_tokens,
                 secret_ciphertext, secret_nonce, secret_format_version, secret_key_fingerprint,
                 deleted_at, created_at, updated_at
             ) VALUES
                 (9001, 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 'cyder-', '0001', 'disabled', NULL, 'ALLOW', FALSE, 1, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 1, 1),
                 (9002, 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', 'cyder-', '0002', 'deleted', NULL, 'ALLOW', TRUE, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, 2, 1, 2);",
        )
        .await
        .expect("eligibility fixture rows should insert");

    let nonempty = PortableConfigRepository::configuration_eligibility(&database.runtime())
        .await
        .expect("nonempty target eligibility should query");
    assert!(!nonempty.is_clean());
    assert_eq!(nonempty.total_configuration_rows(), 2);
    assert!(
        nonempty
            .tables
            .iter()
            .any(|table| table.table == "provider" && table.count == 2)
    );
    assert_eq!(
        nonempty.key_verifiers,
        ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string()]
            .into_iter()
            .collect()
    );
}

#[tokio::test]
async fn receipt_repository_is_idempotent_and_reports_identity_conflicts() {
    let database =
        TestDatabase::new_sqlite_default("r94-r95-portable-config-receipt-repository.sqlite").await;
    let modules = serde_json::to_string(&SafeModuleSummary::empty()).unwrap();
    let inserted = serde_json::to_string(&SafeInsertSummary {
        providers: 0,
        sources: 0,
        provider_credentials: 0,
        physical_models: 0,
        source_selections: 0,
        logical_models: 0,
        patch_variants: 0,
        patch_rules: 0,
        rate_cards: 0,
        rate_versions: 0,
        price_bands: 0,
        price_items: 0,
        time_windows: 0,
        model_bindings: 0,
        promotions: 0,
        api_keys: 0,
        skipped_existing: 0,
        skipped_expired: 0,
    })
    .unwrap();
    let receipt = PortableConfigImportReceipt {
        manifest_id: "123e4567-e89b-42d3-a456-426614174000".to_string(),
        package_digest: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            .to_string(),
        container_version: 1,
        resource_schema_version: 1,
        exported_at: 1,
        applied_at: 2,
        module_counts_json: modules,
        apply_summary_json: inserted,
    };
    assert!(
        PortableConfigRepository::insert_receipt(&database.runtime(), receipt.clone())
            .await
            .unwrap()
    );
    assert!(
        !PortableConfigRepository::insert_receipt(&database.runtime(), receipt.clone())
            .await
            .unwrap()
    );
    assert!(matches!(
        PortableConfigRepository::receipt_lookup(
            &database.runtime(),
            &receipt.manifest_id,
            &receipt.package_digest,
        )
        .await
        .unwrap(),
        PortableConfigReceiptLookup::Exact(_)
    ));
    assert!(matches!(
        PortableConfigRepository::receipt_lookup(
            &database.runtime(),
            &receipt.manifest_id,
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        )
        .await
        .unwrap(),
        PortableConfigReceiptLookup::ManifestConflict
    ));
}

#[allow(dead_code)]
fn _portable_config_schema_probe(connection: &mut SqliteConnection) -> String {
    diesel::sql_query(
        "SELECT sql AS value FROM sqlite_master WHERE type = 'table' AND name = 'portable_config_import_receipt'",
    )
    .get_result::<TextRow>(connection)
    .expect("receipt table schema should be queryable")
    .value
}
