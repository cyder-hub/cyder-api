use super::*;
use cyder_database::{
    api_key::ApiKeyIssuance, model_diagnostics::DiagnosticSettingsRepository as Settings,
    operation_audit::DatabaseMutationAudit,
};

fn settings_audit(id: i64, revision: i64, key: Option<i64>) -> DatabaseMutationAudit {
    DatabaseMutationAudit::new(
        AuditedOperation::new(
            OperationId::new(id).unwrap(),
            actor(7, UserRole::Admin),
            OperationKind::DiagnosticSettingsUpdate,
            OperationTarget::DiagnosticSettings {},
            AuditSummary::DiagnosticSettings {
                consumer_key_id: key.map(|id| OperationId::new(id).unwrap()),
            },
            100,
            Some(revision),
            OperationLinks::default(),
        )
        .unwrap(),
    )
    .unwrap()
}

async fn settings_contract(db: &TestDatabase) {
    current(db).await;
    let rt = db.runtime();
    let user=cyder_database::user_auth::UserAuthRepository::create_user(&rt,
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username:"diagnostic_audit_owner".into(),nickname:"private-consumer".into(),
            currency:AccountCurrency::Usd,opening_balance:cyder_domain::credit::ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier:"$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
            credential_epoch:uuid::Uuid::new_v4().to_string(),now_ms:1_800_000_000_000,now_sec:1_800_000_000,
        }).await.unwrap();
    let key = cyder_database::user::UserKeyRepository::issue(
        &rt,
        cyder_database::user::CreateUserKeyInput {
            user_id: user.user_id,
            name: "private-diagnostic-consumer".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 1_800_000_000_000,
        },
        &ApiKeyIssuance::new(98900, "private-consumer-hash", None),
    )
    .await
    .unwrap()
    .id;
    let before = Settings::get(&rt).await.unwrap();
    provider::fail_audit(db, true).await;
    assert!(
        Settings::update_audited(&rt, 0, Some(key), 100, settings_audit(99001, 1, Some(key)))
            .await
            .is_err()
    );
    provider::fail_audit(db, false).await;
    assert_eq!(Settings::get(&rt).await.unwrap(), before);
    assert_eq!(provider::count(db, "operation_audit", "id=99001"), 0);
    // Binding uses the stored selector and actual revision, not a proposed DTO.
    for evidence in [
        settings_audit(99002, 1, None),
        settings_audit(99003, 2, Some(key)),
    ] {
        assert!(
            Settings::update_audited(&rt, 0, Some(key), 100, evidence)
                .await
                .is_err()
        );
        assert_eq!(Settings::get(&rt).await.unwrap(), before);
    }
    let selected =
        Settings::update_audited(&rt, 0, Some(key), 100, settings_audit(99004, 1, Some(key)))
            .await
            .unwrap();
    assert_eq!(selected.default_api_key_id, Some(key));
    assert_eq!(selected.revision, 1);
    let repeated =
        Settings::update_audited(&rt, 1, Some(key), 101, settings_audit(99005, 2, Some(key)))
            .await
            .unwrap();
    assert_eq!(
        repeated.revision, 2,
        "repeated selections keep the existing revision contract"
    );
    assert!(
        Settings::update_audited(&rt, 1, None, 102, settings_audit(99006, 2, None))
            .await
            .is_err()
    );
    assert_eq!(Settings::get(&rt).await.unwrap(), repeated);
    let (first, second) = tokio::join!(
        Settings::update_audited(&rt, 2, None, 103, settings_audit(99007, 3, None)),
        Settings::update_audited(&rt, 2, None, 104, settings_audit(99008, 3, None)),
    );
    assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
    assert_eq!(Settings::get(&rt).await.unwrap().revision, 3);
    assert_eq!(
        provider::count(
            db,
            "operation_audit",
            "operation_kind='DIAGNOSTIC_SETTINGS_UPDATE'"
        ),
        3
    );
    for id in [99004, 99005] {
        let record = OperationAuditRepository::get(
            &rt,
            OperationId::new(id).unwrap(),
            OperationReadScope::from_verified_actor(actor(7, UserRole::Admin)),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(record.stages.len(), 1);
        assert_eq!(record.stages[0].phase(), OperationPhase::Committed);
        assert_eq!(
            record.operation.summary(),
            &AuditSummary::DiagnosticSettings {
                consumer_key_id: Some(OperationId::new(key).unwrap())
            }
        );
        assert!(
            !serde_json::to_string(&record.operation)
                .unwrap()
                .contains("private-")
        );
    }
    db.runtime().close_and_drain().await;
}

async fn recovery_contract(db: &TestDatabase) {
    current(db).await;
    let rt = db.runtime();
    for id in 99100..99201 {
        let operation = AuditedOperation::new(
            OperationId::new(id).unwrap(),
            actor(7, UserRole::Manager),
            OperationKind::FxRefresh,
            OperationTarget::Fx {},
            AuditSummary::Execution {},
            100,
            None,
            OperationLinks::default(),
        )
        .unwrap();
        let started = OperationStage::first(
            &operation,
            OperationPhase::Started,
            OperationResult::Accepted,
            100,
            None,
        )
        .unwrap();
        OperationAuditRepository::record_stage(&rt, operation, started)
            .await
            .unwrap();
    }
    let operation = AuditedOperation::new(
        OperationId::new(99300).unwrap(),
        actor(7, UserRole::Manager),
        OperationKind::ProviderCredentialReveal,
        OperationTarget::ProviderCredential {
            provider_id: 1,
            id: 2,
        },
        AuditSummary::Access {},
        100,
        None,
        OperationLinks::default(),
    )
    .unwrap();
    let started = OperationStage::first(
        &operation,
        OperationPhase::ReadStarted,
        OperationResult::Accepted,
        100,
        None,
    )
    .unwrap();
    OperationAuditRepository::record_stage(&rt, operation, started)
        .await
        .unwrap();
    let hex = match db.backend() {
        DatabaseBackendKind::Sqlite => "lower(hex(evidence_content_sha256))",
        DatabaseBackendKind::Postgres => "encode(evidence_content_sha256,'hex')",
    };
    let source_sql = format!(
        "SELECT CAST(record_id AS TEXT)||':'||{hex} AS value FROM request_record ORDER BY record_id"
    );
    let source_before = previous::rows(db, &source_sql);
    let money_before = previous::rows(
        db,
        "SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT) AS value FROM credit_transaction ORDER BY id",
    );
    assert_eq!(
        OperationAuditRepository::settle_interrupted_executions(&rt, 200)
            .await
            .unwrap(),
        100
    );
    assert_eq!(
        OperationAuditRepository::settle_interrupted_executions(&rt, 200)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        OperationAuditRepository::settle_interrupted_executions(&rt, 201)
            .await
            .unwrap(),
        0
    );
    let scope = OperationReadScope::from_verified_actor(actor(7, UserRole::Manager));
    for id in 99100..99201 {
        let record =
            OperationAuditRepository::get(&rt, OperationId::new(id).unwrap(), scope.clone())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(record.stages.len(), 2);
        assert_eq!(record.stages[1].phase(), OperationPhase::Unknown);
        assert_eq!(record.stages[1].result(), OperationResult::Unknown);
    }
    assert_eq!(
        OperationAuditRepository::get(&rt, OperationId::new(99300).unwrap(), scope)
            .await
            .unwrap()
            .unwrap()
            .stages
            .len(),
        1
    );
    assert_eq!(source_before, previous::rows(db, &source_sql));
    assert_eq!(
        money_before,
        previous::rows(
            db,
            "SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT) AS value FROM credit_transaction ORDER BY id"
        )
    );
    db.runtime().close_and_drain().await;
}

async fn backfill_progress_contract(db: &TestDatabase) {
    current(db).await;
    use cyder_database::query_v2::{QueryV2Repository, UsdBackfillCursorV2};
    let run_id = uuid::Uuid::new_v4().to_string();
    let mut run = QueryV2Repository::create_usd_backfill_run(
        &db.runtime(),
        run_id.clone(),
        UsdBackfillCursorV2 {
            created_at: 100,
            request_record_id: 1001,
        },
        101,
    )
    .await
    .unwrap();
    run.cursor = Some(UsdBackfillCursorV2 {
        created_at: 99,
        request_record_id: 1000,
    });
    run.scanned_count = 7;
    run.succeeded_count = 4;
    run.skipped_count = 2;
    run.failed_count = 1;
    run.updated_at = 102;
    QueryV2Repository::update_usd_backfill_run(&db.runtime(), run.clone())
        .await
        .unwrap();
    assert_eq!(
        QueryV2Repository::latest_usd_backfill_run(&db.runtime(), true)
            .await
            .unwrap()
            .unwrap(),
        run
    );
    run.status = "COMPLETED_WITH_ERRORS".into();
    run.finished_at = Some(103);
    run.updated_at = 103;
    run.error_code = Some("DERIVED_PROJECTION_FAILED".into());
    QueryV2Repository::update_usd_backfill_run(&db.runtime(), run.clone())
        .await
        .unwrap();
    assert_eq!(
        QueryV2Repository::latest_usd_backfill_run(&db.runtime(), false)
            .await
            .unwrap()
            .unwrap(),
        run
    );
    assert!(
        QueryV2Repository::latest_usd_backfill_run(&db.runtime(), true)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(provider::count(db, "cost_usd_backfill_run", "1=1"), 1);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_usd_backfill_progress_binds_all_fields_to_the_actual_run() {
    backfill_progress_contract(&TestDatabase::new_sqlite_default("backfill-progress.sqlite").await)
        .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_operation_audit_test"]
async fn postgres17_usd_backfill_progress_binds_all_fields_to_the_actual_run() {
    backfill_progress_contract(&TestDatabase::new_postgres(&pg_url()).await).await;
}

#[tokio::test]
async fn sqlite_diagnostic_settings_commit_atomically_with_actual_revision_and_selector() {
    settings_contract(&TestDatabase::new_sqlite_default("diagnostic-settings-audit.sqlite").await)
        .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_operation_audit_test"]
async fn postgres17_diagnostic_settings_commit_atomically_with_actual_revision_and_selector() {
    settings_contract(&TestDatabase::new_postgres(&pg_url()).await).await;
}
#[tokio::test]
async fn sqlite_prior_started_commands_become_unknown_in_bounded_batches_without_reexecution() {
    recovery_contract(
        &TestDatabase::new_sqlite_default("interrupted-execution-audit.sqlite").await,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_operation_audit_test"]
async fn postgres17_prior_started_commands_become_unknown_in_bounded_batches_without_reexecution() {
    recovery_contract(&TestDatabase::new_postgres(&pg_url()).await).await;
}
