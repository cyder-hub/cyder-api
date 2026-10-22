#[path = "fixtures/sensitive_content/mod.rs"]
#[allow(dead_code)]
mod previous;

#[path = "pre1_operation_audit_execution.rs"]
mod execution;
#[path = "pre1_operation_audit_key_wallet.rs"]
mod key_wallet;
#[path = "pre1_operation_audit_model.rs"]
mod model;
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
    operation_audit::{
        AuditAppendOutcome, OperationAuditRepository, OperationAuditRepositoryError,
        append_in_transaction,
    },
    runtime::DatabaseBackendKind,
    startup::StartupDatabaseConnection,
};
use cyder_domain::{
    credit::AccountCurrency,
    operation_audit::{
        AuditSummary, AuditedOperation, OperationActor, OperationId, OperationKind, OperationLinks,
        OperationPhase, OperationReadScope, OperationResult, OperationStage, OperationTarget,
    },
    user::{UserIdentity, UserRole},
};
use diesel::SqliteConnection;
use diesel_async::{
    AsyncConnection, AsyncPgConnection, SimpleAsyncConnection,
    sync_connection_wrapper::SyncConnectionWrapper,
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
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit_stage"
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
    assert_eq!(previous::markers(db).len(), 29);
}

fn scalar(db: &TestDatabase, sql: &str) -> i64 {
    previous::rows(db, sql)[0].parse().unwrap()
}

fn actor(id: i64, role: UserRole) -> OperationActor {
    OperationActor::from_verified_identity(UserIdentity::try_new(id, "operator").unwrap(), role)
        .unwrap()
}

fn root(id: i64) -> AuditedOperation {
    AuditedOperation::new(
        OperationId::new(id).unwrap(),
        actor(7, UserRole::Manager),
        OperationKind::ProviderUpdate,
        OperationTarget::Provider { id: 99 },
        AuditSummary::Provider {
            is_enabled: Some(true),
            channel: None,
            credential_changed: false,
            balance_config_changed: true,
        },
        100,
        Some(1),
        OperationLinks::default(),
    )
    .unwrap()
}

enum TestConnection {
    Sqlite(SyncConnectionWrapper<SqliteConnection>),
    Postgres(AsyncPgConnection),
}

impl TestConnection {
    async fn open(db: &TestDatabase) -> Self {
        match db.backend() {
            DatabaseBackendKind::Sqlite => {
                let mut conn =
                    SyncConnectionWrapper::<SqliteConnection>::establish(db.database_url())
                        .await
                        .unwrap();
                conn.batch_execute(
                    "PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA busy_timeout=5000;",
                )
                .await
                .unwrap();
                Self::Sqlite(conn)
            }
            DatabaseBackendKind::Postgres => Self::Postgres(
                AsyncPgConnection::establish(db.database_url())
                    .await
                    .unwrap(),
            ),
        }
    }
}

macro_rules! connection {
    ($connection:expr, $conn:ident, $body:block) => {
        match $connection {
            TestConnection::Sqlite($conn) => $body,
            TestConnection::Postgres($conn) => $body,
        }
    };
}

async fn business_transaction(
    db: &TestDatabase,
    operation: &AuditedOperation,
    stage: &OperationStage,
    fail_after: bool,
) -> Result<AuditAppendOutcome, OperationAuditRepositoryError> {
    let mut connection = TestConnection::open(db).await;
    connection!(&mut connection, conn, {
        conn.transaction::<_, OperationAuditRepositoryError, _>(async move |conn| {
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query("UPDATE diagnostic_settings SET revision=revision+1 WHERE id=1"),
                &mut *conn,
            )
            .await?;
            let outcome = append_in_transaction(conn, operation, stage).await?;
            if fail_after {
                return Err(OperationAuditRepositoryError::Conflict);
            }
            Ok(outcome)
        })
        .await
    })
}

async fn append(
    db: &TestDatabase,
    operation: &AuditedOperation,
    stage: &OperationStage,
) -> Result<AuditAppendOutcome, OperationAuditRepositoryError> {
    let mut connection = TestConnection::open(db).await;
    connection!(&mut connection, conn, {
        conn.transaction::<_, OperationAuditRepositoryError, _>(async move |conn| {
            append_in_transaction(conn, operation, stage).await
        })
        .await
    })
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
    current(db).await;
    let operation = root(500);
    let stage = OperationStage::first(
        &operation,
        OperationPhase::Committed,
        OperationResult::Committed,
        100,
        None,
    )
    .unwrap();
    let revision = scalar(
        db,
        "SELECT CAST(revision AS TEXT) AS value FROM diagnostic_settings WHERE id=1",
    );
    let fault = match db.backend() {
        DatabaseBackendKind::Sqlite => {
            "CREATE TRIGGER audit_test_failure BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'audit injection'); END;"
        }
        DatabaseBackendKind::Postgres => {
            "CREATE FUNCTION audit_test_failure() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'audit injection'; END $$; CREATE TRIGGER audit_test_failure BEFORE INSERT ON operation_audit_stage FOR EACH ROW EXECUTE FUNCTION audit_test_failure();"
        }
    };
    db.execute_batch(fault).await.unwrap();
    assert!(
        business_transaction(db, &operation, &stage, false)
            .await
            .is_err()
    );
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(revision AS TEXT) AS value FROM diagnostic_settings WHERE id=1"
        ),
        revision
    );
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        0
    );
    db.execute_batch(match db.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER audit_test_failure;",
        DatabaseBackendKind::Postgres => "DROP TRIGGER audit_test_failure ON operation_audit_stage; DROP FUNCTION audit_test_failure();",
    }).await.unwrap();
    assert!(
        business_transaction(db, &operation, &stage, true)
            .await
            .is_err()
    );
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(revision AS TEXT) AS value FROM diagnostic_settings WHERE id=1"
        ),
        revision
    );
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        0
    );
    assert_eq!(
        business_transaction(db, &operation, &stage, false)
            .await
            .unwrap(),
        AuditAppendOutcome::Inserted
    );
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(revision AS TEXT) AS value FROM diagnostic_settings WHERE id=1"
        ),
        revision + 1
    );
    assert_eq!(
        append(db, &operation, &stage).await.unwrap(),
        AuditAppendOutcome::AlreadyPresent
    );
    let foreign = root(501);
    assert!(matches!(
        append(db, &foreign, &stage).await,
        Err(OperationAuditRepositoryError::Conflict)
    ));
    let conflicting = AuditedOperation::new(
        operation.id(),
        actor(8, UserRole::Manager),
        operation.kind(),
        operation.target().clone(),
        operation.summary().clone(),
        100,
        Some(1),
        OperationLinks::default(),
    )
    .unwrap();
    assert!(matches!(
        append(db, &conflicting, &stage).await,
        Err(OperationAuditRepositoryError::Conflict)
    ));
    let completed = stage
        .follow(
            OperationPhase::RuntimeSynchronized,
            OperationResult::Completed,
            101,
            None,
        )
        .unwrap();
    assert_eq!(
        OperationAuditRepository::record_stage(db, operation.clone(), completed.clone())
            .await
            .unwrap(),
        AuditAppendOutcome::Inserted
    );
    assert_eq!(
        OperationAuditRepository::record_stage(db, operation.clone(), completed)
            .await
            .unwrap(),
        AuditAppendOutcome::AlreadyPresent
    );
    let contradictory = stage
        .follow(
            OperationPhase::CommittedSyncFailed,
            OperationResult::RuntimeSyncFailed,
            101,
            None,
        )
        .unwrap();
    assert!(matches!(
        OperationAuditRepository::record_stage(db, operation.clone(), contradictory).await,
        Err(OperationAuditRepositoryError::Conflict)
    ));
    assert!(matches!(
        OperationAuditRepository::record_stage(db, root(502), stage.clone()).await,
        Err(OperationAuditRepositoryError::TransactionRequired)
    ));
    let record = OperationAuditRepository::get(
        db,
        operation.id(),
        OperationReadScope::from_verified_actor(actor(8, UserRole::Manager)),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(record.operation, operation);
    assert_eq!(record.stages.len(), 2);
    for sql in [
        "UPDATE operation_audit SET actor_user_id=1",
        "DELETE FROM operation_audit",
        "UPDATE operation_audit_stage SET result='UNKNOWN'",
        "DELETE FROM operation_audit_stage",
    ] {
        assert!(db.execute_batch(sql).await.is_err(), "{sql}");
    }
    assert!(db.execute_batch("INSERT INTO operation_audit_stage(operation_id,sequence,phase,result,occurred_at,stage_payload) VALUES(999,0,'STARTED','ACCEPTED',100,'{}')").await.is_err());
    assert!(db.execute_batch("INSERT INTO operation_audit SELECT id+1000,actor_user_id,actor_role,actor_username,operation_kind,permission,boundary,target_kind,target_key,occurred_at,revision,parent_operation_id,request_id,schema_version,denied,root_payload,first_stage_sequence FROM operation_audit WHERE id=500").await.is_err(),"root must not commit without stage 0");
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        1
    );
    let mut connection = TestConnection::open(db).await;
    connection!(&mut connection, conn, {
        assert!(matches!(
            append_in_transaction(conn, &operation, &stage).await,
            Err(OperationAuditRepositoryError::TransactionRequired)
        ));
    });
    start(db).unwrap();
    assert_eq!(
        OperationAuditRepository::get(
            db,
            operation.id(),
            OperationReadScope::from_verified_actor(actor(1, UserRole::Admin))
        )
        .await
        .unwrap()
        .unwrap(),
        record
    );
}

async fn concurrency_contract(db: &TestDatabase) {
    current(db).await;
    let operation = AuditedOperation::new(
        OperationId::new(700).unwrap(),
        actor(7, UserRole::Manager),
        OperationKind::FxRefresh,
        OperationTarget::Fx {},
        AuditSummary::Execution {},
        100,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    let stage = OperationStage::first(
        &operation,
        OperationPhase::Started,
        OperationResult::Accepted,
        100,
        None,
    )
    .unwrap();
    let mut jobs = Vec::new();
    for _ in 0..8 {
        let db = db.clone();
        let operation = operation.clone();
        let stage = stage.clone();
        jobs.push(tokio::spawn(async move {
            OperationAuditRepository::record_stage(&db, operation, stage).await
        }));
    }
    let mut inserted = 0;
    for job in jobs {
        if job.await.unwrap().unwrap() == AuditAppendOutcome::Inserted {
            inserted += 1;
        }
    }
    assert_eq!(inserted, 1);
    let unknown = stage
        .follow(OperationPhase::Unknown, OperationResult::Unknown, 101, None)
        .unwrap();
    OperationAuditRepository::record_stage(db, operation.clone(), unknown)
        .await
        .unwrap();
    let admin = actor(1, UserRole::Admin);
    let hidden = AuditedOperation::new(
        OperationId::new(701).unwrap(),
        admin.clone(),
        OperationKind::NotificationTest,
        OperationTarget::NotificationSettings {},
        AuditSummary::Execution {},
        100,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    let first = OperationStage::first(
        &hidden,
        OperationPhase::Started,
        OperationResult::Accepted,
        100,
        None,
    )
    .unwrap();
    OperationAuditRepository::record_stage(db, hidden.clone(), first)
        .await
        .unwrap();
    assert!(
        OperationAuditRepository::get(
            db,
            hidden.id(),
            OperationReadScope::from_verified_actor(actor(7, UserRole::Manager))
        )
        .await
        .unwrap()
        .is_none()
    );
    assert!(
        OperationAuditRepository::get(
            db,
            hidden.id(),
            OperationReadScope::from_verified_actor(admin)
        )
        .await
        .unwrap()
        .is_some()
    );
    let record = OperationAuditRepository::get(
        db,
        operation.id(),
        OperationReadScope::from_verified_actor(actor(8, UserRole::Manager)),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(record.stages.len(), 2);
    assert_eq!(record.stages[1].phase(), OperationPhase::Unknown);
}

async fn ordering_and_links_contract(db: &TestDatabase) {
    current(db).await;
    let first = root(801);
    let first_stage = OperationStage::first(
        &first,
        OperationPhase::Committed,
        OperationResult::Committed,
        100,
        None,
    )
    .unwrap();
    append(db, &first, &first_stage).await.unwrap();
    let request = cyder_domain::request_evidence::RequestRecordId::parse(
        "018fa7d8-6a00-7c9a-8f7e-111111111111",
    )
    .unwrap();
    let child = AuditedOperation::new(
        OperationId::new(802).unwrap(),
        first.actor().clone(),
        first.kind(),
        first.target().clone(),
        first.summary().clone(),
        100,
        Some(1),
        OperationLinks {
            parent_operation_id: Some(first.id()),
            request_id: Some(request.clone()),
        },
    )
    .unwrap();
    let child_stage = OperationStage::first(
        &child,
        OperationPhase::Committed,
        OperationResult::Committed,
        100,
        None,
    )
    .unwrap();
    assert_eq!(child_stage.request_id(), Some(&request));
    append(db, &child, &child_stage).await.unwrap();
    assert_eq!(
        previous::rows(
            db,
            "SELECT CAST(id AS TEXT) AS value FROM operation_audit ORDER BY occurred_at DESC,id DESC"
        ),
        ["802", "801"]
    );
    let missing_parent = AuditedOperation::new(
        OperationId::new(803).unwrap(),
        first.actor().clone(),
        first.kind(),
        first.target().clone(),
        first.summary().clone(),
        100,
        Some(1),
        OperationLinks {
            parent_operation_id: Some(OperationId::new(899).unwrap()),
            request_id: None,
        },
    )
    .unwrap();
    let missing_stage = OperationStage::first(
        &missing_parent,
        OperationPhase::Committed,
        OperationResult::Committed,
        100,
        None,
    )
    .unwrap();
    assert!(append(db, &missing_parent, &missing_stage).await.is_err());
    let fresh = root(804);
    let stage = OperationStage::first(
        &fresh,
        OperationPhase::Committed,
        OperationResult::Committed,
        100,
        None,
    )
    .unwrap();
    let skipped = stage
        .follow(
            OperationPhase::RuntimeSynchronized,
            OperationResult::Completed,
            101,
            None,
        )
        .unwrap();
    assert!(append(db, &fresh, &skipped).await.is_err());
    assert_eq!(
        scalar(
            db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        2
    );
    let scope = OperationReadScope::from_verified_actor(actor(7, UserRole::Manager));
    assert!(
        OperationAuditRepository::get(db, OperationId::new(804).unwrap(), scope.clone())
            .await
            .unwrap()
            .is_none()
    );
    let stored = OperationAuditRepository::get(db, child.id(), scope)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.operation.links(), child.links());
    assert_eq!(stored.stages[0].request_id(), Some(&request));
}

#[tokio::test]
async fn sqlite_time_order_and_foreign_correlations_are_stable() {
    let db = TestDatabase::new_sqlite_source16_default("audit-links.sqlite").await;
    ordering_and_links_contract(&db).await;
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_time_order_and_foreign_correlations_are_stable() {
    let db = TestDatabase::new_postgres_source16(&pg_url()).await;
    ordering_and_links_contract(&db).await;
}

#[tokio::test]
async fn sqlite_upgrade_failure_source_preservation_and_restart() {
    let db = TestDatabase::new_sqlite_source16_default("audit-upgrade.sqlite").await;
    migration_contract(&db).await;
}
#[tokio::test]
async fn sqlite_business_and_audit_are_atomic_append_only_and_idempotent() {
    let db = TestDatabase::new_sqlite_source16_default("audit-atomic.sqlite").await;
    atomic_contract(&db).await;
}
#[tokio::test]
async fn sqlite_concurrent_stage_keys_and_read_scope_are_safe() {
    let db = TestDatabase::new_sqlite_source16_default("audit-concurrent.sqlite").await;
    concurrency_contract(&db).await;
}
#[tokio::test]
async fn sqlite_empty_startup_and_normal_projection_rejection() {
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
    assert_eq!(previous::markers(&db).len(), 29);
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
    let mut conn = SyncConnectionWrapper::<SqliteConnection>::establish(db.database_url())
        .await
        .unwrap();
    conn.batch_execute("PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;")
        .await
        .unwrap();
    let operation = root(900);
    let stage = OperationStage::first(
        &operation,
        OperationPhase::Committed,
        OperationResult::Committed,
        100,
        None,
    )
    .unwrap();
    let result = conn
        .transaction::<_, OperationAuditRepositoryError, _>(async move |conn| {
            append_in_transaction(conn, &operation, &stage).await
        })
        .await;
    assert!(matches!(
        result,
        Err(OperationAuditRepositoryError::DurableConnectionRequired)
    ));
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        0
    );
}

#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_upgrade_failure_source_preservation_and_restart() {
    let db = TestDatabase::new_postgres_source16(&pg_url()).await;
    migration_contract(&db).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_business_and_audit_are_atomic_append_only_and_idempotent() {
    let db = TestDatabase::new_postgres_source16(&pg_url()).await;
    atomic_contract(&db).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_concurrent_stage_keys_and_read_scope_are_safe() {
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
    assert_eq!(previous::markers(&db).len(), 29);
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        0
    );
    start(&db).unwrap();
}
