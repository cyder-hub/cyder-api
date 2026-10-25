#[path = "fixtures/sensitive_content/mod.rs"]
#[allow(dead_code)]
mod previous;

#[path = "pre1_operation_audit_execution.rs"]
mod execution;
#[path = "pre1_operation_audit_key_wallet.rs"]
mod key_wallet;
#[path = "pre1_operation_audit_logical.rs"]
mod logical;
#[path = "pre1_operation_audit_model.rs"]
mod model;
#[path = "pre1_operation_audit_model_business.rs"]
mod model_business;
#[path = "pre1_operation_audit_pricing.rs"]
mod pricing;
#[path = "pre1_operation_audit_provider.rs"]
mod provider;
#[path = "pre1_operation_audit_read.rs"]
mod read;
#[path = "pre1_operation_audit_security.rs"]
mod security;

use std::time::Duration;

use cyder_database::{
    DatabaseIoConfig, TestDatabase,
    operation_audit::{OperationRecordRepository, OperationRecordWriteError},
    runtime::DatabaseBackendKind,
    startup::StartupDatabaseConnection,
};
use cyder_domain::{
    credit::AccountCurrency,
    operation_audit::{OperationActor, records},
    user::{UserIdentity, UserRole},
};

async fn absent_sensitive_artifact(db: &TestDatabase) {
    start(db).unwrap();
    let error =
        cyder_database::request_artifact::v22::RequestArtifactRepositoryV22::get_record_context(
            &db.runtime(),
            "4f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        )
        .await
        .err()
        .expect("absent Artifact request must have no persisted context");
    assert!(matches!(
        error,
        cyder_database::error::PersistenceError::NotFound(None)
    ));
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        0
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_absent_sensitive_artifact_does_not_become_storage_failure_or_access() {
    absent_sensitive_artifact(
        &TestDatabase::new_sqlite_source16_default("absent-artifact-audit.sqlite").await,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_absent_sensitive_artifact_does_not_become_storage_failure_or_access() {
    let db = TestDatabase::new_postgres_source16(&pg_url()).await;
    absent_sensitive_artifact(&db).await;
}

fn pg_url() -> String {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("owned PostgreSQL URL");
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    url
}

fn start(db: &TestDatabase) -> Result<(), String> {
    StartupDatabaseConnection::establish_with_id_generator_and_currency(
        db.database_url(),
        Duration::from_secs(5),
        db.runtime().id_generator(),
        AccountCurrency::Usd,
    )
    .map(|_| {
        db.refresh_statistics_schema_boundary();
    })
    .map_err(|error| error.to_string())
}

fn start_source27(db: &TestDatabase) -> Result<(), String> {
    StartupDatabaseConnection::establish_facts_only27_for_test(
        db.database_url(),
        Duration::from_secs(5),
        db.runtime().id_generator(),
    )
    .map(|_| db.refresh_statistics_schema_boundary())
    .map_err(|error| error.to_string())
}

async fn existing_22(db: &TestDatabase) {
    existing_22_inner(db, false).await;
}
async fn existing_22_inner(db: &TestDatabase, current: bool) {
    if current {
        previous::install_current_upgrade_source(db, 19).await;
    } else {
        previous::install(db, 19).await;
    }
    let assets = match db.backend() {
        DatabaseBackendKind::Sqlite => [
            (
                "20260930120000",
                include_str!(
                    "../migrations/sqlite_r102/2026-09-30-120000_sensitive_content/up.sql"
                ),
            ),
            (
                "20261001120000",
                include_str!("../migrations/sqlite_r102/2026-10-01-120000_user_roles/up.sql"),
            ),
            (
                "20261001130000",
                include_str!("../migrations/sqlite_r102/2026-10-01-130000_self_statistics/up.sql"),
            ),
        ],
        DatabaseBackendKind::Postgres => [
            (
                "20260930120000",
                include_str!(
                    "../migrations/postgres_r102/2026-09-30-120000_sensitive_content/up.sql"
                ),
            ),
            (
                "20261001120000",
                include_str!("../migrations/postgres_r102/2026-10-01-120000_user_roles/up.sql"),
            ),
            (
                "20261001130000",
                include_str!(
                    "../migrations/postgres_r102/2026-10-01-130000_self_statistics/up.sql"
                ),
            ),
        ],
    };
    for (version, sql) in assets {
        let (before, after) = match db.backend() {
            DatabaseBackendKind::Sqlite => (
                "PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON;",
                "PRAGMA legacy_alter_table=OFF; PRAGMA foreign_keys=ON;",
            ),
            DatabaseBackendKind::Postgres => ("", ""),
        };
        db.execute_batch(format!("{before} BEGIN; {sql} INSERT INTO __diesel_schema_migrations(version,run_on) VALUES('{version}',CURRENT_TIMESTAMP); COMMIT; {after}")).await.unwrap();
    }
    db.refresh_statistics_schema_boundary();
    assert_eq!(previous::markers(db).len(), 22);
}

async fn current(db: &TestDatabase) {
    existing_22_inner(db, true).await;
    start(db).unwrap();
    assert_eq!(previous::markers(db).len(), 30);
}

fn scalar(db: &TestDatabase, sql: &str) -> i64 {
    previous::rows(db, sql)[0].parse().unwrap()
}

fn actor(id: i64, role: UserRole) -> OperationActor {
    OperationActor::from_verified_identity(UserIdentity::try_new(id, "operator").unwrap(), role)
        .unwrap()
}

fn record(id: i64, occurred_at: i64, target_id: i64) -> records::OperationRecord {
    records::RecordContext {
        id: records::EntityId::new(id).unwrap(),
        occurred_at,
        actor_user_id: records::EntityId::new(7).unwrap(),
        operation_kind: records::OperationKind::ProviderCreate,
        target: records::RecordTarget {
            kind: records::TargetKind::Provider,
            id: Some(records::EntityId::new(target_id).unwrap()),
        },
    }
    .finish(records::SingleOutcome::Applied {
        changes: records::Changes {
            fields: vec![records::FieldChange::Name(records::ValueChange {
                before: None,
                after: Some("Provider".into()),
            })],
            ..Default::default()
        },
        post_commit_failure: None,
    })
    .unwrap()
    .unwrap()
}

fn assert_sources_unchanged(
    db: &TestDatabase,
    before: &std::collections::BTreeMap<String, (Vec<String>, Vec<String>)>,
    epoch_three_upgrade_completed: bool,
) {
    let after = previous::previous::source_graph(db);
    for (table, snapshot) in before {
        // The later statistics migration intentionally resets only rebuildable
        // epoch-2 projections. A failed upgrade still preserves every byte.
        if epoch_three_upgrade_completed
            && cyder_database::TestDatabase::is_retired_derived_table_for_test(table)
        {
            continue;
        }
        assert!(
            after.get(table) == Some(snapshot),
            "retained table changed: {table}"
        );
    }
    for table in after.keys().filter(|table| !before.contains_key(*table)) {
        assert!(
            [
                "operation_audit",
                "operation_audit_stage",
                "statistics_operations_key",
                "statistics_operations_request",
                "statistics_operations_usage",
                "statistics_operations_quantity",
                "statistics_operations_quality",
                "statistics_operations_histogram",
                "statistics_operations_money",
                "statistics_operations_money_state",
                "statistics_projection_summary_control",
                "statistics_projection_summary_shard",
                "operations_notification_settings",
                "operations_notification_gate",
                "operations_event",
                "operations_event_stage",
                "operations_notification_admission",
                "operations_notification_outbox",
                "operations_notification_attempt"
            ]
            .contains(&table.as_str()),
            "unexpected new table: {table}"
        );
    }
}

async fn migration_contract(db: &TestDatabase) {
    existing_22(db).await;
    let source = previous::previous::source_graph(db);
    db.execute_batch("CREATE TABLE operation_audit_stage(fixture_failure BIGINT);")
        .await
        .unwrap();
    assert!(
        start_source27(db).is_err(),
        "new migration failure must not register step 23"
    );
    assert_eq!(previous::markers(db).len(), 22);
    assert_sources_unchanged(db, &source, false);
    let table_sql = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM sqlite_master WHERE type='table' AND name='operation_audit'"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM information_schema.tables WHERE table_schema='public' AND table_name='operation_audit'"
        }
    };
    assert_eq!(
        scalar(db, table_sql),
        0,
        "failed migration must roll back the root table too"
    );
    db.execute_batch("DROP TABLE operation_audit_stage;")
        .await
        .unwrap();
    start_source27(db).unwrap();
    assert_eq!(previous::markers(db).len(), 27);
    assert_eq!(previous::markers(db).last().unwrap(), "20261012090000");
    assert_sources_unchanged(db, &source, true);
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        0,
        "no fabricated historical actors"
    );
    start_source27(db).unwrap();
    assert_eq!(previous::markers(db).len(), 27);
    assert_sources_unchanged(db, &source, true);
    assert_eq!(cyder_database::statistics::STATISTICS_SCHEMA_EPOCH, 3);
}

async fn atomic_contract(db: &TestDatabase) {
    use cyder_database::provider::ProviderRepository;
    current(db).await;
    provider::fail_audit(db, true).await;
    let original = ProviderRepository::create(db, &provider::provider(9001))
        .await
        .unwrap();
    assert_eq!(
        OperationRecordRepository::insert(db, record(90001, 100, original.id)).await,
        Err(OperationRecordWriteError::Storage)
    );
    assert_eq!(
        serde_json::to_value(
            ProviderRepository::get_by_id(db, original.id)
                .await
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(&original).unwrap()
    );
    let mut second_input = provider::provider(9002);
    second_input.name = "Second Provider".into();
    model_business::fail_business(db, "provider_version", "INSERT", true).await;
    assert!(ProviderRepository::create(db, &second_input).await.is_err());
    assert_eq!(provider::count(db, "provider", "id=9002"), 0);
    assert_eq!(
        provider::count(db, "provider_version", "provider_id=9002"),
        0
    );
    model_business::fail_business(db, "provider_version", "INSERT", false).await;
    let second = ProviderRepository::create(db, &second_input).await.unwrap();
    assert_eq!(provider::count(db, "operation_audit", "1=1"), 0);
    provider::fail_audit(db, false).await;
    OperationRecordRepository::insert(db, record(90002, 101, second.id))
        .await
        .unwrap();
    assert_eq!(provider::count(db, "operation_audit", "1=1"), 1);
    assert_eq!(
        serde_json::to_value(
            ProviderRepository::get_by_id(db, original.id)
                .await
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(&original).unwrap()
    );
    assert_eq!(
        serde_json::to_value(ProviderRepository::get_by_id(db, second.id).await.unwrap()).unwrap(),
        serde_json::to_value(&second).unwrap()
    );
    start(db).unwrap();
    assert_eq!(
        serde_json::to_value(
            ProviderRepository::get_by_id(db, original.id)
                .await
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(&original).unwrap()
    );
    db.runtime().close_and_drain().await;
}

async fn concurrency_contract(db: &TestDatabase) {
    current(db).await;
    let mut jobs = Vec::new();
    for _ in 0..8 {
        let rt = db.runtime();
        jobs.push(tokio::spawn(async move {
            OperationRecordRepository::insert(&rt, record(90101, 100, 9001)).await
        }));
    }
    let mut inserted = 0;
    for job in jobs {
        match job.await.unwrap() {
            Ok(()) => inserted += 1,
            Err(error) => assert_eq!(error, OperationRecordWriteError::Storage),
        }
    }
    assert_eq!(inserted, 1);
    assert_eq!(provider::count(db, "operation_audit", "1=1"), 1);
    let before = previous::rows(
        db,
        "SELECT detail_json AS value FROM operation_audit WHERE id=90101",
    );
    assert_eq!(
        OperationRecordRepository::insert(db, record(90101, 200, 9002)).await,
        Err(OperationRecordWriteError::Storage)
    );
    assert_eq!(
        previous::rows(
            db,
            "SELECT detail_json AS value FROM operation_audit WHERE id=90101"
        ),
        before
    );
    for sql in [
        "UPDATE operation_audit SET occurred_at=0",
        "DELETE FROM operation_audit",
    ] {
        assert!(db.execute_batch(sql).await.is_err());
    }
    start(db).unwrap();
    assert_eq!(
        previous::rows(
            db,
            "SELECT detail_json AS value FROM operation_audit WHERE id=90101"
        ),
        before
    );
    db.runtime().close_and_drain().await;
}

async fn ordering_and_links_contract(db: &TestDatabase) {
    current(db).await;
    for (id, at) in [(90201, 101), (90203, 100), (90202, 101)] {
        OperationRecordRepository::insert(db, record(id, at, 9001))
            .await
            .unwrap();
    }
    let sql =
        "SELECT CAST(id AS TEXT) AS value FROM operation_audit ORDER BY occurred_at DESC,id DESC";
    assert_eq!(previous::rows(db, sql), ["90202", "90201", "90203"]);
    let saved = previous::rows(
        db,
        "SELECT detail_json AS value FROM operation_audit ORDER BY id",
    );
    assert!(
        saved
            .iter()
            .all(|v| !v.contains("parent") && !v.contains("stage"))
    );
    start(db).unwrap();
    assert_eq!(previous::rows(db, sql), ["90202", "90201", "90203"]);
    assert_eq!(
        previous::rows(
            db,
            "SELECT detail_json AS value FROM operation_audit ORDER BY id"
        ),
        saved
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_result_time_order_and_json_survive_restart_without_stages() {
    let db = TestDatabase::new_sqlite_source16_default("audit-links.sqlite").await;
    ordering_and_links_contract(&db).await;
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_result_time_order_and_json_survive_restart_without_stages() {
    let db = TestDatabase::new_postgres_source16(&pg_url()).await;
    ordering_and_links_contract(&db).await;
}

#[tokio::test]
async fn sqlite_upgrade_failure_source_preservation_and_restart() {
    let db = TestDatabase::new_sqlite_source16_default("audit-upgrade.sqlite").await;
    migration_contract(&db).await;
}
#[tokio::test]
async fn sqlite_business_and_result_logs_are_independent_with_real_business_rollback() {
    let db = TestDatabase::new_sqlite_source16_default("audit-atomic.sqlite").await;
    atomic_contract(&db).await;
}
#[tokio::test]
async fn sqlite_concurrent_result_keys_are_unique_and_append_only() {
    let db = TestDatabase::new_sqlite_source16_default("audit-concurrent.sqlite").await;
    concurrency_contract(&db).await;
}
#[tokio::test]
async fn sqlite_empty_startup_preserves_request_graph_and_independent_records() {
    let dir = tempfile::tempdir().unwrap();
    let url = dir
        .path()
        .join("empty.sqlite")
        .to_string_lossy()
        .into_owned();
    let generator = cyder_domain::id::IdGenerator::new(0);
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            &url,
            Duration::from_secs(5),
            &generator,
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    let db = TestDatabase::from_existing_sqlite(dir, url, 5, DatabaseIoConfig::default()).await;
    assert_eq!(previous::markers(&db).len(), 30);
    // Empty tables conceal dangling schema references from foreign_key_check.
    // Verify the fresh production chain points at every actual final table.
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM sqlite_master m JOIN pragma_foreign_key_list(m.name) fk WHERE m.type='table' AND NOT EXISTS (SELECT 1 FROM sqlite_master target WHERE target.type='table' AND target.name=fk.\"table\")"
        ),
        0
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_list('request_record_data') WHERE \"table\"='request_record'"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_list('request_record') WHERE \"table\"='request_record_data'"
        ),
        1
    );
    OperationRecordRepository::insert(&db, record(900, 100, 9001))
        .await
        .unwrap();
    assert_eq!(provider::count(&db, "operation_audit", "1=1"), 1);
    start(&db).unwrap();
    assert_eq!(provider::count(&db, "operation_audit", "1=1"), 1);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_upgrade_failure_source_preservation_and_restart() {
    let db = TestDatabase::new_postgres_source16(&pg_url()).await;
    migration_contract(&db).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_business_and_result_logs_are_independent_with_real_business_rollback() {
    let db = TestDatabase::new_postgres_source16(&pg_url()).await;
    atomic_contract(&db).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_concurrent_result_keys_are_unique_and_append_only() {
    let db = TestDatabase::new_postgres_source16(&pg_url()).await;
    concurrency_contract(&db).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_empty_startup_has_no_fabricated_audit() {
    let url = pg_url();
    let generator = cyder_domain::id::IdGenerator::new(0);
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            &url,
            Duration::from_secs(5),
            &generator,
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    let db = TestDatabase::from_existing_postgres(&url).await;
    assert_eq!(previous::markers(&db).len(), 30);
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        0
    );
    start(&db).unwrap();
}
