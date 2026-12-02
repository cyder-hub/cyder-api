use super::*;
use cyder_database::{
    TestDatabase,
    credit_account::WalletRepository as Wallets,
    credit_replenishment::{PlanSave, PlanToggle},
};
use cyder_domain::credit::{
    CreditReplenishmentInterval as Interval, CreditReplenishmentMode as Mode, wallet::*,
};
fn rules(mode: Mode, amount: i64, cap: Option<i64>, zone: Tz) -> CreditPlanRules {
    CreditPlanRules::new(
        CreditTerms::try_new(mode, amount, cap).unwrap(),
        Interval::Daily,
        zone,
    )
}
async fn user(db: &TestDatabase, id: i64, balance: i64, enabled: bool, at: i64) {
    let revision = i64::from(balance > 0);
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({id},'worker-{id}','Worker',{enabled},0,{at},{at},'user','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000001',1); INSERT INTO user_admission_policy VALUES({id},NULL,NULL,0,{at},{at}); INSERT INTO credit_account VALUES({id},'USD',{balance},0,{revision},{at});")).await.unwrap();
    if balance > 0 {
        db.execute_batch(format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES({}, {id},'OPENING_GRANT',{balance},{at});",id+10_000)).await.unwrap();
    }
}
async fn plan(
    db: &TestDatabase,
    id: i64,
    mode: Mode,
    at: i64,
) -> cyder_database::credit_replenishment::PlanMutation {
    Plans::save(
        db,
        PlanSave {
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
#[tokio::test]
async fn user_scheduler_startup_processes_only_current_cycle_for_both_modes() {
    let db = TestDatabase::new_sqlite_default("native-worker-startup.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 10 * 86_400_000;
    for (id, mode) in [(101, Mode::FixedGrant), (102, Mode::TopUpTo)] {
        user(&db, id, 0, true, at).await;
        plan(&db, id, mode, at + 1).await;
    }
    assert_no_management_records(&db);

    let worker = UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC);
    let now = at + 9 * 86_400_000;
    let report = worker.recover_startup(now).await.unwrap();
    assert_eq!(report.due_plan_count, 2);
    assert_eq!(report.cycle_count, 1);
    assert_eq!(report.zero_grant_count, 1);
    assert_eq!(
        Wallets::get(&db, 101).await.unwrap().amounts().available(),
        2_000_000
    );
    assert_eq!(
        Wallets::get(&db, 102).await.unwrap().amounts().available(),
        1_000_000
    );
    assert_no_management_records(&db);
    let restart = worker.recover_startup(now + 1).await.unwrap();
    assert_eq!(restart.due_plan_count, 0);
    assert_eq!(restart.cycle_count, 0);
    assert!(worker.tick(-1).await.is_err());
    assert!(worker.recover_startup(-1).await.is_err());
    assert_no_management_records(&db);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn user_scheduler_one_plan_failure_retains_due_and_allows_other_grants() {
    let db = TestDatabase::new_sqlite_default("native-worker-isolated-failure.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    user(&db, 101, i64::MAX, true, at).await;
    let capped = Plans::save(
        &db,
        PlanSave {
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
        PlanSave {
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

    let worker = UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC);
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
async fn user_scheduler_repeated_tick_preserves_one_committed_grant() {
    let db = TestDatabase::new_sqlite_default("native-worker-idempotent.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    user(&db, 101, 0, true, at).await;
    let first = plan(&db, 101, Mode::FixedGrant, at + 1).await;
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    let worker = UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC);
    let report = worker.tick(due + 1).await.unwrap();
    assert_eq!(report.cycle_count, 1);
    let committed = Wallets::get(&db, 101).await.unwrap();
    assert_eq!(committed.amounts().available(), 2_000_000);
    assert_eq!(worker.tick(due + 2).await.unwrap().cycle_count, 0);
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), committed);
    assert_no_management_records(&db);
    db.runtime().close_and_drain().await;
}
async fn bulk(db: &TestDatabase, disabled: i64, at: i64) {
    let mut sql = String::new();
    for index in 0..=disabled {
        let id = 10_000 + index;
        let version = 20_000 + index;
        let enabled = index == disabled;
        sql.push_str(&format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({id},'bulk-{id}','Bulk',{enabled},0,{at},{at},'user','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000001',1); INSERT INTO credit_account VALUES({id},'USD',0,0,0,{at}); INSERT INTO credit_replenishment_plan VALUES({id},{version},0,TRUE,NULL,{at},{at},{at}); INSERT INTO credit_replenishment_plan_version VALUES({version},{id},'FIXED_GRANT',1000000,NULL,'DAILY','UTC',{at});"));
    }
    db.execute_transactional_fixture_batch(sql).await.unwrap();
}
#[tokio::test]
async fn user_scheduler_filters_many_disabled_due_plans_and_posts_one_wallet() {
    let db = TestDatabase::new_sqlite_default("native-worker-filter-page.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    bulk(&db, 105, at).await;

    let worker = UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC);
    let report = worker.tick(at + 1).await.unwrap();
    assert_eq!(report.timezone_plan_count, 100);
    assert_eq!((report.due_plan_count, report.cycle_count), (1, 1));
    let next = worker.tick(at + 2).await.unwrap();
    assert_eq!(next.timezone_plan_count, 6);
    assert_eq!(next.cycle_count, 0);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn user_scheduler_synchronizes_all_disabled_plans_before_startup_recovery() {
    let db = TestDatabase::new_sqlite_default("native-worker-timezone-recovery.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    bulk(&db, 105, at).await;

    let worker = UserCreditReplenishmentService::new(db.runtime(), chrono_tz::Asia::Shanghai);
    let report = worker.recover_startup(at + 1).await.unwrap();
    assert_eq!(report.timezone_plan_count, 106);
    assert_eq!(report.timezone_version_count, 106);
    assert_eq!((report.due_plan_count, report.cycle_count), (0, 0));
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
    let db = TestDatabase::new_sqlite_default("native-worker-cancelled.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    bulk(&db, 0, at).await;
    let worker = UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC);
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
async fn disabled_native_plans_wait_for_enable_and_keep_both_modes() {
    for mode in [Mode::FixedGrant, Mode::TopUpTo] {
        let db = TestDatabase::new_sqlite_default("native-worker-disabled-plan.sqlite").await;
        let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
        user(&db, 101, 0, true, at).await;
        Plans::save(
            &db,
            PlanSave {
                user_id: 101,
                expected_revision: None,
                initial_enabled: Some(false),
                rules: rules(mode, 1_000_000, None, chrono_tz::UTC),
                now: at + 1,
            },
        )
        .await
        .unwrap();
        let worker = UserCreditReplenishmentService::new(db.runtime(), chrono_tz::UTC);
        assert_eq!(
            worker
                .recover_startup(at + 86_400_000)
                .await
                .unwrap()
                .cycle_count,
            0
        );
        assert_eq!(
            Wallets::get(&db, 101).await.unwrap().amounts().available(),
            0
        );
        let enabled = Plans::set_enabled(
            &db,
            PlanToggle {
                user_id: 101,
                expected_revision: 0,
                enabled: true,
                server_timezone: chrono_tz::UTC,
                now: at + 86_400_001,
            },
        )
        .await
        .unwrap();
        assert_eq!(enabled.granted_amount_picos, 1_000_000);
        assert_eq!(enabled.snapshot.version.rules().terms().mode(), mode);
        let committed = Wallets::get(&db, 101).await.unwrap();
        assert_eq!(
            worker
                .recover_startup(at + 86_400_002)
                .await
                .unwrap()
                .cycle_count,
            0
        );
        assert_eq!(Wallets::get(&db, 101).await.unwrap(), committed);
        db.runtime().close_and_drain().await;
    }
}
#[tokio::test]
async fn configured_user_governance_restores_in_server_timezone_before_grant() {
    use crate::service::runtime::user_governance::UserGovernanceService;
    use cyder_domain::user::UserUpdateDraft;
    let db = TestDatabase::new_sqlite_default("native-worker-governance-timezone.sqlite").await;
    let at = chrono::Utc::now().timestamp_millis() - 3 * 86_400_000;
    user(&db, 101, 0, false, at).await;
    plan(&db, 101, Mode::FixedGrant, at + 1).await;
    let governance =
        UserGovernanceService::new_memory(db.runtime()).with_timezone(chrono_tz::Asia::Shanghai);
    governance
        .update_user(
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

fn assert_no_management_records(db: &TestDatabase) {
    use diesel::{QueryableByName, sql_types::BigInt};
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    let rows = cyder_database::test_support::SqliteFixtureConnection::connect(db.database_url())
        .unwrap()
        .load::<Count>("SELECT COUNT(*) AS value FROM operation_audit")
        .unwrap();
    assert_eq!(
        rows[0].value, 0,
        "automatic startup/due posting is not a management command"
    );
}
