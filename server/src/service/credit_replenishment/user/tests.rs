use super::*;
use cyder_database::{
    TestDatabase,
    credit_account::v2::WalletRepositoryV2 as Wallets,
    credit_replenishment::v2::{PlanSaveV2, PlanToggleV2},
};
use cyder_domain::credit::{
    CreditReplenishmentInterval as Interval, CreditReplenishmentMode as Mode, v2::*,
};
use std::sync::atomic::{AtomicBool, Ordering};
#[path = "../../../../../crates/database/tests/fixtures/database_refactor_phase1/mod.rs"]
#[allow(dead_code)]
mod phase1;
fn rules(mode: Mode, amount: i64, cap: Option<i64>, zone: Tz) -> CreditPlanRulesV2 {
    CreditPlanRulesV2::new(
        CreditTermsV2::try_new(mode, amount, cap).unwrap(),
        Interval::Daily,
        zone,
    )
}
async fn user(db: &TestDatabase, id: i64, balance: i64, enabled: bool, at: i64) {
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({id},'worker-{id}','Worker',{enabled},0,{at},{at},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO user_admission_policy VALUES({id},NULL,NULL,0,{at},{at}); INSERT INTO credit_account VALUES({id},'USD',{balance},0,0,0,{at});")).await.unwrap();
    if balance > 0 {
        db.execute_batch(format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES({}, {id},'OPENING_GRANT',{balance},{at});",id+10_000)).await.unwrap();
    }
}
async fn plan(
    db: &TestDatabase,
    id: i64,
    mode: Mode,
    at: i64,
) -> cyder_database::credit_replenishment::v2::PlanMutationV2 {
    Plans::save(
        db,
        PlanSaveV2 {
            user_id: id,
            expected_revision: None,
            initial_enabled: Some(true),
            rules: rules(mode, 1_000_000, None, chrono_tz::UTC),
            now: at,
        },
    )
    .await
    .unwrap()
}
#[derive(Default)]
struct RecordingPublisher {
    users: Mutex<Vec<i64>>,
    fail: AtomicBool,
}
#[async_trait]
impl UserWalletPublisher for RecordingPublisher {
    async fn publish_user(&self, user_id: i64) -> Result<(), String> {
        self.users.lock().unwrap().push(user_id);
        if self.fail.swap(false, Ordering::SeqCst) {
            Err("synthetic publication failure".into())
        } else {
            Ok(())
        }
    }
}
#[tokio::test]
async fn user_scheduler_startup_processes_only_current_cycle_for_both_modes() {
    let db = TestDatabase::new_sqlite_default("phase2-worker-startup.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 10 * 86_400_000;
    for (id, mode) in [(101, Mode::FixedGrant), (102, Mode::TopUpTo)] {
        user(&db, id, 0, true, at).await;
        plan(&db, id, mode, at + 1).await;
    }
    let publisher = Arc::new(RecordingPublisher::default());
    let worker =
        UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC, publisher.clone());
    let now = at + 9 * 86_400_000;
    let report = worker.recover_startup(now).await.unwrap();
    assert_eq!(report.due_plan_count, 2);
    assert_eq!(report.cycle_count, 1);
    assert_eq!(report.zero_grant_count, 1);
    assert_eq!(*publisher.users.lock().unwrap(), vec![101]);
    assert_eq!(
        Wallets::get(&db, 101).await.unwrap().amounts().available(),
        2_000_000
    );
    assert_eq!(
        Wallets::get(&db, 102).await.unwrap().amounts().available(),
        1_000_000
    );
    let restart = worker.recover_startup(now + 1).await.unwrap();
    assert_eq!(restart.due_plan_count, 0);
    assert_eq!(restart.cycle_count, 0);
    assert!(worker.tick(-1).await.is_err());
    assert!(worker.recover_startup(-1).await.is_err());
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn user_scheduler_one_plan_failure_retains_due_and_allows_other_grants() {
    let db = TestDatabase::new_sqlite_default("phase2-worker-isolated-failure.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    user(&db, 101, i64::MAX, true, at).await;
    let capped = Plans::save(
        &db,
        PlanSaveV2 {
            user_id: 101,
            expected_revision: None,
            initial_enabled: Some(true),
            rules: rules(Mode::FixedGrant, 1_000_000, Some(i64::MAX), chrono_tz::UTC),
            now: at + 1,
        },
    )
    .await
    .unwrap();
    let due = capped.snapshot.plan.next_scheduled_at().unwrap();
    Plans::save(
        &db,
        PlanSaveV2 {
            user_id: 101,
            expected_revision: Some(0),
            initial_enabled: None,
            rules: rules(Mode::FixedGrant, 1_000_000, None, chrono_tz::UTC),
            now: at + 2,
        },
    )
    .await
    .unwrap();
    user(&db, 102, 0, true, at).await;
    plan(&db, 102, Mode::FixedGrant, at + 1).await;
    let publisher = Arc::new(RecordingPublisher::default());
    let worker =
        UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC, publisher.clone());
    let report = worker.tick(due + 1).await.unwrap();
    assert_eq!(
        (
            report.due_plan_count,
            report.failed_plan_count,
            report.cycle_count
        ),
        (2, 1, 1)
    );
    assert_eq!(
        Plans::get(&db, 101)
            .await
            .unwrap()
            .unwrap()
            .plan
            .next_scheduled_at(),
        Some(due)
    );
    assert_eq!(*publisher.users.lock().unwrap(), vec![102]);
    let retry = worker.tick(due + 2).await.unwrap();
    assert_eq!(
        (
            retry.due_plan_count,
            retry.failed_plan_count,
            retry.cycle_count
        ),
        (1, 1, 0)
    );
    assert_eq!(
        Wallets::get(&db, 102).await.unwrap().amounts().available(),
        2_000_000
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn user_scheduler_publication_failure_repairs_only_cache_without_regrant() {
    use crate::service::runtime::credit::{CreditRuntimeStore, MemoryCreditRuntimeStore};
    let db = TestDatabase::new_sqlite_default("phase2-worker-publish-repair.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    user(&db, 101, 0, true, at).await;
    let first = plan(&db, 101, Mode::FixedGrant, at + 1).await;
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    let store = Arc::new(MemoryCreditRuntimeStore::default());
    let runtime = CreditRuntimeService::new(db.runtime(), store.clone());
    runtime.publish_wallet(&first.wallet).await.unwrap();
    let publisher = Arc::new(RecordingPublisher::default());
    publisher.fail.store(true, Ordering::SeqCst);
    let worker =
        UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC, publisher.clone());
    let report = worker.tick(due + 1).await.unwrap();
    assert_eq!((report.cycle_count, report.publish_failure_count), (1, 1));
    let committed = Wallets::get(&db, 101).await.unwrap();
    assert_eq!(committed.amounts().available(), 2_000_000);
    assert_eq!(
        store
            .snapshot(101, chrono::Utc::now().timestamp_millis())
            .await
            .unwrap()
            .unwrap()
            .facts
            .available_amount_picos,
        1_000_000
    );
    runtime.reconcile_once().await.unwrap();
    assert_eq!(
        store
            .snapshot(101, chrono::Utc::now().timestamp_millis())
            .await
            .unwrap()
            .unwrap()
            .facts
            .available_amount_picos,
        2_000_000
    );
    let retry = worker.tick(due + 2).await.unwrap();
    assert_eq!(retry.cycle_count, 0);
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), committed);
    assert_eq!(*publisher.users.lock().unwrap(), vec![101]);
    db.runtime().close_and_drain().await;
}
async fn bulk(db: &TestDatabase, disabled: i64, at: i64) {
    let mut sql = String::new();
    for index in 0..=disabled {
        let id = 10_000 + index;
        let version = 20_000 + index;
        let enabled = index == disabled;
        sql.push_str(&format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({id},'bulk-{id}','Bulk',{enabled},0,{at},{at},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO credit_account VALUES({id},'USD',0,0,0,0,{at}); INSERT INTO credit_replenishment_plan VALUES({id},{version},0,TRUE,NULL,{at},{at},{at}); INSERT INTO credit_replenishment_plan_version VALUES({version},{id},'FIXED_GRANT',1000000,NULL,'DAILY','UTC',{at});"));
    }
    db.execute_transactional_fixture_batch(sql).await.unwrap();
}
#[tokio::test]
async fn user_scheduler_filters_many_disabled_due_plans_and_publishes_one_wallet() {
    let db = TestDatabase::new_sqlite_default("phase2-worker-filter-page.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    bulk(&db, 105, at).await;
    let publisher = Arc::new(RecordingPublisher::default());
    let worker =
        UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC, publisher.clone());
    let report = worker.tick(at + 1).await.unwrap();
    assert_eq!(report.timezone_plan_count, 100);
    assert_eq!((report.due_plan_count, report.cycle_count), (1, 1));
    assert_eq!(*publisher.users.lock().unwrap(), vec![10_105]);
    let next = worker.tick(at + 2).await.unwrap();
    assert_eq!(next.timezone_plan_count, 6);
    assert_eq!(next.cycle_count, 0);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn user_scheduler_synchronizes_all_disabled_plans_before_startup_recovery() {
    let db = TestDatabase::new_sqlite_default("phase2-worker-timezone-recovery.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    bulk(&db, 105, at).await;
    let publisher = Arc::new(RecordingPublisher::default());
    let worker = UserCreditReplenishmentService::new(
        db.runtime(),
        chrono_tz::Asia::Shanghai,
        publisher.clone(),
    );
    let report = worker.recover_startup(at + 1).await.unwrap();
    assert_eq!(report.timezone_plan_count, 106);
    assert_eq!(report.timezone_version_count, 106);
    assert_eq!((report.due_plan_count, report.cycle_count), (0, 0));
    assert!(publisher.users.lock().unwrap().is_empty());
    for id in [10_000, 10_099, 10_105] {
        let plan = Plans::get(&db, id).await.unwrap().unwrap();
        assert_eq!(plan.version.rules().timezone(), chrono_tz::Asia::Shanghai);
        assert_eq!(plan.plan.revision(), 1);
        assert_eq!(plan.plan.next_scheduled_at().is_some(), id == 10_105);
    }
    let restart = worker.recover_startup(at + 2).await.unwrap();
    assert_eq!(restart.timezone_version_count, 0);
    assert_eq!(restart.cycle_count, 0);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn user_scheduler_cancelled_startup_does_not_scan_or_post() {
    let db = TestDatabase::new_sqlite_default("phase2-worker-cancelled.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    bulk(&db, 0, at).await;
    let worker = UserCreditReplenishmentService::new(
        db.runtime(),
        chrono_tz::UTC,
        Arc::new(RecordingPublisher::default()),
    );
    let stop = CancellationToken::new();
    stop.cancel();
    assert_eq!(
        worker.recover_startup_owned(at + 1, &stop).await.unwrap(),
        UserReplenishmentTickReport::default()
    );
    assert_eq!(
        Wallets::get(&db, 10_000)
            .await
            .unwrap()
            .amounts()
            .available(),
        0
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn phase1_reset_plans_stay_disabled_until_manual_enable_and_keep_both_modes() {
    use cyder_database::credit_replenishment::user::UserCreditReplenishmentRepository as HistoricalPlans;
    use cyder_domain::credit::CreditReplenishmentPlanPayload;
    for mode in [Mode::FixedGrant, Mode::TopUpTo] {
        // Preserve real Source27 ->28 reset assertions on their original source.
        // Its unrelated opaque Provider payload intentionally predates phase2.
        let db =
            TestDatabase::new_sqlite_source16_default("phase2-worker-real-reset-upgrade.sqlite")
                .await;
        phase1::seed_source27(&db).await;
        let at = chrono::Utc::now().timestamp_millis();
        let rev=phase1::rows(&db,"SELECT CAST(revision AS TEXT) AS value FROM credit_replenishment_plan WHERE credit_account_id=91")[0].parse().unwrap();
        let source = HistoricalPlans::replace(
            &db,
            91,
            rev,
            CreditReplenishmentPlanPayload {
                mode,
                interval: Interval::Daily,
                grant_amount_micros: (mode == Mode::FixedGrant).then_some(1),
                cap_amount_micros: (mode == Mode::FixedGrant).then_some(2),
                target_amount_micros: (mode == Mode::TopUpTo).then_some(5),
            },
            chrono_tz::UTC,
            at - 1,
        )
        .await
        .unwrap()
        .plan;
        db.apply_phase1_sqlite_for_test(at, cyder_database::Phase1MigrationFailure::None)
            .unwrap();
        let reset = HistoricalPlans::load_by_account(&db, 91)
            .await
            .unwrap()
            .unwrap();
        assert!(!reset.enabled);
        assert!(reset.next_scheduled_at.is_none());
        assert_eq!(reset.latest_version, source.latest_version);
        assert_eq!(
            phase1::rows(
                &db,
                "SELECT CAST(available_amount_picos AS TEXT) AS value FROM credit_balance_projection WHERE credit_account_id=91"
            ),
            vec!["0"]
        );
        db.runtime().close_and_drain().await;
        // A separate valid, populated Source28 exercises the actual29 upgrade.
        // No Provider validator is disabled and no Current worker runs on28.
        let db = TestDatabase::new_sqlite_phase1_for_test(
            "phase2-worker-valid28-upgrade.sqlite",
            chrono::Utc::now().timestamp_millis(),
        )
        .await;
        let at = chrono::Utc::now().timestamp_millis();
        let owner = cyder_database::user::UserRepository::create_source28_with_account(
            &db,
            cyder_database::user::CreateUserInput {
                username: "worker_upgrade".into(),
                nickname: "Worker upgrade".into(),
                currency: cyder_domain::credit::AccountCurrency::Usd,
                opening_balance: cyder_domain::credit::ManagerAmountMicros::try_new(2).unwrap(),
                created_at: at,
            },
        )
        .await
        .unwrap();
        let user_id = owner.user.id();
        let source = HistoricalPlans::replace(
            &db,
            owner.account_id,
            0,
            CreditReplenishmentPlanPayload {
                mode,
                interval: Interval::Daily,
                grant_amount_micros: (mode == Mode::FixedGrant).then_some(1),
                cap_amount_micros: (mode == Mode::FixedGrant).then_some(2),
                target_amount_micros: (mode == Mode::TopUpTo).then_some(5),
            },
            chrono_tz::UTC,
            at + 1,
        )
        .await
        .unwrap()
        .plan;
        db.upgrade_to_current_boundary_for_test().unwrap();
        let current = Plans::get(&db, user_id).await.unwrap().unwrap();
        assert!(!current.plan.enabled());
        assert_eq!(current.version.id(), source.latest_version.id);
        assert_eq!(current.version.rules().terms().mode(), mode);
        assert_eq!(
            Wallets::get(&db, user_id)
                .await
                .unwrap()
                .amounts()
                .available(),
            0
        );
        let publisher = Arc::new(RecordingPublisher::default());
        let service = UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC, publisher);
        assert_eq!(
            service
                .recover_startup(at + 3_600_000)
                .await
                .unwrap()
                .cycle_count,
            0
        );
        let enabled = Plans::set_enabled(
            &db,
            PlanToggleV2 {
                user_id,
                expected_revision: current.plan.revision(),
                enabled: true,
                server_timezone: chrono_tz::UTC,
                now: at + 3_600_001,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            enabled.granted_amount_picos,
            if mode == Mode::FixedGrant {
                1_000_000
            } else {
                5_000_000
            }
        );
        assert!(enabled.cycle.is_some());
        let due = enabled.snapshot.plan.next_scheduled_at().unwrap();
        let tick = service.tick(due + 1).await.unwrap();
        assert_eq!(tick.failed_plan_count, 0);
        assert_eq!(
            Wallets::get(&db, user_id)
                .await
                .unwrap()
                .amounts()
                .available(),
            if mode == Mode::FixedGrant {
                2_000_000
            } else {
                5_000_000
            }
        );
        assert_eq!(service.tick(due + 2).await.unwrap().cycle_count, 0);
        db.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn configured_user_governance_restores_in_server_timezone_before_grant() {
    use crate::service::{
        operation_audit::{OperationAuditService, VerifiedOperationActor},
        runtime::user_governance::UserGovernanceService,
    };
    use cyder_database::user_auth::AuthRequestContext;
    use cyder_domain::{
        operation_audit::{AuditSummary, OperationKind, OperationLinks, OperationTarget},
        user::{UserOperation, UserRole, UserUpdateDraft, Username},
    };
    let db = TestDatabase::new_sqlite_default("phase2-worker-governance-timezone.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    user(&db, 101, 0, false, at).await;
    plan(&db, 101, Mode::FixedGrant, at + 1).await;
    let governance =
        UserGovernanceService::new_memory(db.runtime()).with_timezone(chrono_tz::Asia::Shanghai);
    let actor = VerifiedOperationActor::from_test_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: "Operator".into(),
            role: UserRole::Admin,
            session_id: 8,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        UserOperation::UserManagement,
    )
    .unwrap();
    let audit_service = OperationAuditService::new(db.runtime());
    let operation = audit_service
        .prepare(
            &actor,
            OperationKind::UserUpdate,
            OperationTarget::User { id: 101 },
            AuditSummary::User {
                is_enabled: Some(true),
                role: None,
                limits_changed: false,
                credential_revision: None,
            },
            Some(1),
            OperationLinks::default(),
        )
        .unwrap();
    let audit = cyder_database::operation_audit::DatabaseMutationAudit::new(operation).unwrap();
    governance
        .update_user_audited(
            101,
            0,
            at + 2,
            UserUpdateDraft {
                nickname: "Worker".into(),
                is_enabled: true,
                rate_limit_rpm: None,
                max_concurrent_requests: None,
                expected_policy_revision: 0,
            },
            audit,
        )
        .await
        .unwrap();
    let plan = Plans::get(&db, 101).await.unwrap().unwrap();
    assert_eq!(plan.version.rules().timezone(), chrono_tz::Asia::Shanghai);
    assert_eq!(plan.plan.revision(), 1);
    assert!(plan.plan.next_scheduled_at().is_some());
    let wallet = Wallets::get(&db, 101).await.unwrap();
    assert_eq!(wallet.amounts().available(), 0);
    assert_eq!(wallet.revision(), 0);
    db.runtime().close_and_drain().await;
}
