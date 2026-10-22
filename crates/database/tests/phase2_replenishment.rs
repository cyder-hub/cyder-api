use cyder_database::{
    TestDatabase,
    credit_account::v2::WalletRepositoryV2 as Wallets,
    credit_replenishment::v2::{
        PlanRepositoryErrorV2 as Error, PlanRepositoryV2 as Plans, PlanSaveV2 as Save,
        PlanToggleV2 as Toggle,
    },
    operation_audit::DatabaseMutationAudit,
    test_support::phase2_source28_postgres as pg,
};
use cyder_domain::{
    credit::{CreditReplenishmentInterval as Interval, CreditReplenishmentMode as Mode, v2::*},
    operation_audit::{
        AuditSummary, AuditedOperation, OperationActor, OperationId, OperationKind, OperationLinks,
        OperationTarget,
    },
    user::{UserIdentity, UserRole},
};
use std::sync::Arc;
use tokio::sync::Barrier;
const NOW: i64 = 1_900_000_000_000;
async fn fresh_pg() -> TestDatabase {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated phase2 PostgreSQL17");
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    TestDatabase::new_postgres(&url).await
}
async fn seed(db: &TestDatabase, user: i64, balance: i64, enabled: bool) {
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({user},'plan-{user}','Plan',{enabled},0,{NOW},{NOW},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO user_admission_policy VALUES({user},NULL,NULL,0,{NOW},{NOW}); INSERT INTO credit_account VALUES({user},'USD',{balance},0,0,0,{NOW});")).await.unwrap();
    if balance > 0 {
        db.execute_batch(format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES({}, {user},'OPENING_GRANT',{balance},{NOW});",user+1000)).await.unwrap();
    }
}
fn rules(mode: Mode, amount: i64, cap: Option<i64>, interval: Interval) -> CreditPlanRulesV2 {
    CreditPlanRulesV2::new(
        CreditTermsV2::try_new(mode, amount, cap).unwrap(),
        interval,
        chrono_tz::UTC,
    )
}
fn create(user_id: i64, mode: Mode, enabled: bool) -> Save {
    Save {
        user_id,
        expected_revision: None,
        initial_enabled: Some(enabled),
        rules: rules(mode, 10_000_000, None, Interval::Daily),
        now: NOW + 1,
    }
}
fn toggle(user_id: i64, revision: i64, enabled: bool, now: i64) -> Toggle {
    Toggle {
        user_id,
        expected_revision: revision,
        enabled,
        server_timezone: chrono_tz::UTC,
        now,
    }
}
async fn count(db: &TestDatabase, table: &str) -> i64 {
    use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::BigInt};
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    assert!(
        [
            "credit_replenishment_plan_version",
            "credit_replenishment_cycle",
            "credit_transaction"
        ]
        .contains(&table)
    );
    let sql = format!("SELECT COUNT(*) AS value FROM {table}");
    match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            diesel::sql_query(sql)
                .get_result::<Count>(
                    &mut diesel::SqliteConnection::establish(db.database_url()).unwrap(),
                )
                .unwrap()
                .value
        }
        cyder_database::runtime::DatabaseBackendKind::Postgres => {
            diesel::sql_query(sql)
                .get_result::<Count>(
                    &mut diesel::PgConnection::establish(db.database_url()).unwrap(),
                )
                .unwrap()
                .value
        }
    }
}

fn audit(id: i64, user_id: i64, kind: OperationKind, at: i64) -> DatabaseMutationAudit {
    DatabaseMutationAudit::new(
        AuditedOperation::new(
            OperationId::new(id).unwrap(),
            OperationActor::from_verified_identity(
                UserIdentity::try_new(7, "phase2_plan_admin").unwrap(),
                UserRole::Admin,
            )
            .unwrap(),
            kind,
            OperationTarget::UserPlan { user_id, id: None },
            AuditSummary::Plan { is_enabled: false },
            at,
            None,
            OperationLinks::default(),
        )
        .unwrap(),
    )
    .unwrap()
}
async fn create_edit_switch(db: TestDatabase) {
    for (id, mode) in [(101, Mode::FixedGrant), (102, Mode::TopUpTo)] {
        seed(&db, id, 3_000_000, true).await;
        let first = Plans::save(&db, create(id, mode, true)).await.unwrap();
        let amount = if mode == Mode::FixedGrant {
            10_000_000
        } else {
            7_000_000
        };
        assert_eq!(first.granted_amount_picos, amount);
        assert_eq!(first.wallet.amounts().available(), 3_000_000 + amount);
        assert_eq!(
            first.cycle.as_ref().unwrap().execution_reason(),
            CreditCycleReasonV2::PlanEnabled
        );
        assert_eq!(first.snapshot.plan.revision(), 0);
        assert!(first.snapshot.plan.next_scheduled_at().unwrap() > NOW);
        let original = first.snapshot;
        let version_id = original.version.id();
        let off = Plans::set_enabled(&db, toggle(id, 0, false, NOW + 2))
            .await
            .unwrap();
        assert_eq!(off.snapshot.version.id(), version_id);
        assert!(off.snapshot.plan.next_scheduled_at().is_none());
        let saved = Plans::save(
            &db,
            Save {
                expected_revision: Some(1),
                initial_enabled: None,
                rules: rules(
                    Mode::FixedGrant,
                    20_000_000,
                    Some(2_000_000),
                    Interval::Daily,
                ),
                now: NOW + 3,
                ..create(id, mode, false)
            },
        )
        .await
        .unwrap();
        assert!(!saved.snapshot.plan.enabled());
        assert_eq!(saved.snapshot.plan.revision(), 2);
        assert!(saved.cycle.is_none());
        assert_ne!(saved.snapshot.version.id(), version_id);
        assert_eq!(
            saved.snapshot.plan.last_processed_cycle_key(),
            original.plan.last_processed_cycle_key()
        );
        let on = Plans::set_enabled(&db, toggle(id, 2, true, NOW + 4))
            .await
            .unwrap();
        assert!(on.cycle.is_none());
        assert_eq!(on.wallet, off.wallet);
        assert_eq!(on.snapshot.version, saved.snapshot.version);
        let noop = Plans::set_enabled(&db, toggle(id, 3, true, NOW + 5))
            .await
            .unwrap();
        assert!(!noop.changed);
        assert_eq!(noop.snapshot, on.snapshot);
        assert!(matches!(
            Plans::set_enabled(&db, toggle(id, 2, true, NOW + 5)).await,
            Err(Error::Domain(CreditErrorV2::Conflict))
        ));
        let noop_save = Plans::save(
            &db,
            Save {
                expected_revision: Some(3),
                initial_enabled: None,
                rules: saved.snapshot.version.rules().clone(),
                now: NOW + 5,
                ..create(id, mode, false)
            },
        )
        .await
        .unwrap();
        assert!(!noop_save.changed);
        assert_eq!(noop_save.snapshot, on.snapshot);
        assert!(
            Plans::save(
                &db,
                Save {
                    expected_revision: Some(3),
                    ..create(id, mode, true)
                }
            )
            .await
            .is_err()
        );
    }
    assert_eq!(count(&db, "credit_replenishment_plan_version").await, 4);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 2);
    assert_eq!(count(&db, "credit_transaction").await, 4);
    db.runtime().close_and_drain().await;
}
async fn zero_is_processed_and_save_preserves_due(db: TestDatabase) {
    seed(&db, 101, 20_000_000, true).await;
    let first = Plans::save(&db, create(101, Mode::TopUpTo, true))
        .await
        .unwrap();
    assert!(first.cycle.is_none());
    assert_eq!(first.wallet.revision(), 0);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 0);
    assert_eq!(count(&db, "credit_transaction").await, 1);
    let next = first.snapshot.plan.next_scheduled_at().unwrap();
    let saved = Plans::save(
        &db,
        Save {
            expected_revision: Some(0),
            initial_enabled: None,
            rules: rules(Mode::FixedGrant, 1_000_000, None, Interval::Daily),
            now: next + 1,
            ..create(101, Mode::FixedGrant, true)
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.snapshot.plan.next_scheduled_at(), Some(next));
    assert_eq!(
        saved.snapshot.plan.last_processed_cycle_key(),
        first.snapshot.plan.last_processed_cycle_key()
    );
    assert!(saved.cycle.is_none());
    let interval = Plans::save(
        &db,
        Save {
            expected_revision: Some(1),
            initial_enabled: None,
            rules: rules(Mode::FixedGrant, 1_000_000, None, Interval::Weekly),
            now: next + 2,
            ..create(101, Mode::FixedGrant, true)
        },
    )
    .await
    .unwrap();
    assert!(interval.cycle.is_none());
    assert_eq!(
        interval
            .snapshot
            .plan
            .last_processed_cycle_key()
            .unwrap()
            .interval(),
        Interval::Weekly
    );
    assert!(interval.snapshot.plan.next_scheduled_at().unwrap() > next + 2);
    db.runtime().close_and_drain().await;
}
async fn disabled_creation_and_zero_reenable(db: TestDatabase) {
    seed(&db, 101, 20_000_000, true).await;
    seed(&db, 102, 0, false).await;
    let first = Plans::save(&db, create(101, Mode::TopUpTo, false))
        .await
        .unwrap();
    assert!(first.snapshot.plan.last_processed_cycle_key().is_none());
    let on = Plans::set_enabled(&db, toggle(101, 0, true, NOW + 2))
        .await
        .unwrap();
    assert!(on.cycle.is_none());
    assert!(on.snapshot.plan.last_processed_cycle_key().is_some());
    let off = Plans::set_enabled(&db, toggle(101, 1, false, NOW + 3))
        .await
        .unwrap();
    let on = Plans::set_enabled(&db, toggle(101, 2, true, NOW + 4))
        .await
        .unwrap();
    assert!(on.cycle.is_none());
    assert_eq!(on.wallet, off.wallet);
    let paused = Plans::save(&db, create(102, Mode::FixedGrant, true))
        .await
        .unwrap();
    assert!(paused.snapshot.plan.enabled());
    assert!(paused.snapshot.plan.last_processed_cycle_key().is_none());
    assert!(paused.snapshot.plan.next_scheduled_at().is_none());
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 0);
    db.runtime().close_and_drain().await;
}
async fn audited_actual_results_and_rollback(db: TestDatabase) {
    seed(&db, 101, 0, true).await;
    seed(&db, 102, 0, true).await;
    let first = Plans::save_audited(
        &db,
        create(101, Mode::FixedGrant, true),
        audit(900, 101, OperationKind::UserPlanReplace, NOW + 1),
    )
    .await
    .unwrap();
    let actual = first.committed_audit.unwrap();
    assert_eq!(actual.operation().revision(), Some(0));
    assert_eq!(
        actual.operation().summary(),
        &AuditSummary::Plan { is_enabled: true }
    );
    // Reusing an append-only audit identity fails after provisional rule,
    // wallet, cycle and ledger writes. All of them must roll back together.
    let result = Plans::save_audited(
        &db,
        create(102, Mode::FixedGrant, true),
        audit(900, 102, OperationKind::UserPlanReplace, NOW + 1),
    )
    .await;
    assert!(result.is_err());
    assert!(Plans::get(&db, 102).await.unwrap().is_none());
    assert_eq!(
        Wallets::get(&db, 102).await.unwrap().amounts().available(),
        0
    );
    assert_eq!(count(&db, "credit_replenishment_plan_version").await, 1);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 1);
    assert_eq!(count(&db, "credit_transaction").await, 1);
    let bad = Plans::set_enabled_audited(
        &db,
        toggle(101, 0, false, NOW + 2),
        audit(901, 101, OperationKind::UserPlanEnable, NOW + 2),
    )
    .await;
    assert!(bad.is_err());
    assert!(Plans::get(&db, 101).await.unwrap().unwrap().plan.enabled());
    let off = Plans::set_enabled_audited(
        &db,
        toggle(101, 0, false, NOW + 2),
        audit(901, 101, OperationKind::UserPlanDisable, NOW + 2),
    )
    .await
    .unwrap();
    assert!(off.committed_audit.is_some());
    let noop = Plans::set_enabled_audited(
        &db,
        toggle(101, 1, false, NOW + 3),
        audit(902, 101, OperationKind::UserPlanDisable, NOW + 3),
    )
    .await
    .unwrap();
    assert!(noop.committed_audit.is_none());
    assert!(
        OperationActor::from_verified_identity(
            UserIdentity::try_new(8, "manager").unwrap(),
            UserRole::Manager
        )
        .and_then(|actor| AuditedOperation::new(
            OperationId::new(903).unwrap(),
            actor,
            OperationKind::UserPlanEnable,
            OperationTarget::UserPlan {
                user_id: 101,
                id: None
            },
            AuditSummary::Plan { is_enabled: true },
            NOW,
            None,
            OperationLinks::default()
        ))
        .is_err()
    );
    db.runtime().close_and_drain().await;
}
async fn concurrent_create_and_toggle(db: TestDatabase) {
    seed(&db, 101, 0, true).await;
    let gate = Arc::new(Barrier::new(3));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let db = db.clone();
        let gate = gate.clone();
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            Plans::save(&db, create(101, Mode::FixedGrant, false)).await
        }));
    }
    gate.wait().await;
    let mut ok = 0;
    let mut conflict = 0;
    for h in handles {
        match h.await.unwrap() {
            Ok(_) => ok += 1,
            Err(Error::Domain(CreditErrorV2::Conflict)) => conflict += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!((ok, conflict), (1, 1));
    let gate = Arc::new(Barrier::new(3));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let db = db.clone();
        let gate = gate.clone();
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            Plans::set_enabled(&db, toggle(101, 0, true, NOW + 2)).await
        }));
    }
    gate.wait().await;
    let mut ok = 0;
    let mut conflict = 0;
    for h in handles {
        match h.await.unwrap() {
            Ok(_) => ok += 1,
            Err(Error::Domain(CreditErrorV2::Conflict)) => conflict += 1,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!((ok, conflict), (1, 1));
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 1);
    assert_eq!(count(&db, "credit_replenishment_plan_version").await, 1);
    assert_eq!(
        Wallets::get(&db, 101).await.unwrap().amounts().available(),
        10_000_000
    );
    db.runtime().close_and_drain().await;
}
async fn overflow_and_owner_constraints(db: TestDatabase) {
    seed(&db, 101, i64::MAX, true).await;
    seed(&db, 102, 0, true).await;
    assert!(matches!(
        Plans::save(&db, create(101, Mode::FixedGrant, true)).await,
        Err(Error::Domain(CreditErrorV2::Overflow))
    ));
    assert!(Plans::get(&db, 101).await.unwrap().is_none());
    assert_eq!(count(&db, "credit_replenishment_plan_version").await, 0);
    assert_eq!(Wallets::get(&db, 101).await.unwrap().revision(), 0);
    let a = Plans::save(&db, create(101, Mode::FixedGrant, false))
        .await
        .unwrap();
    let b = Plans::save(&db, create(102, Mode::FixedGrant, false))
        .await
        .unwrap();
    assert!(
        db.execute_batch(format!(
            "UPDATE credit_replenishment_plan SET current_version_id={} WHERE user_id=101",
            b.snapshot.version.id()
        ))
        .await
        .is_err()
    );
    assert!(
        db.execute_batch(format!(
            "UPDATE credit_replenishment_plan_version SET amount_picos=1 WHERE id={}",
            a.snapshot.version.id()
        ))
        .await
        .is_err()
    );
    assert_eq!(
        Plans::get(&db, 101).await.unwrap().unwrap().version,
        a.snapshot.version
    );
    db.runtime().close_and_drain().await;
}
macro_rules! both {
    ($sqlite:ident,$postgres:ident,$case:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $case(TestDatabase::new_sqlite_default(concat!(stringify!($sqlite), ".sqlite")).await)
                .await;
        }
        #[tokio::test]
        #[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
        async fn $postgres() {
            $case(fresh_pg().await).await;
        }
    };
}
fn user_draft(enabled: bool) -> cyder_domain::user::UserUpdateDraft {
    cyder_domain::user::UserUpdateDraft {
        nickname: "Plan".into(),
        is_enabled: enabled,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        expected_policy_revision: 0,
    }
}
async fn user_disable_restore(db: TestDatabase) {
    use cyder_database::user::UserRepository as Users;
    for (user, mode) in [(101, Mode::FixedGrant), (102, Mode::TopUpTo)] {
        seed(&db, user, 0, false).await;
        let first = Plans::save(&db, create(user, mode, true)).await.unwrap();
        assert!(first.cycle.is_none());
        let enabled = Users::update(&db, user, 0, NOW + 2, user_draft(true))
            .await
            .unwrap();
        assert!(enabled.reenabled);
        let plan = Plans::get(&db, user).await.unwrap().unwrap();
        assert_eq!(plan.plan.revision(), 0);
        let wallet = Wallets::get(&db, user).await.unwrap();
        assert_eq!(wallet.amounts().available(), 10_000_000);
        let disabled = Users::update(&db, user, 1, NOW + 3, user_draft(false))
            .await
            .unwrap();
        assert!(!disabled.reenabled);
        let off = Plans::get(&db, user).await.unwrap().unwrap();
        assert!(off.plan.enabled());
        assert_eq!(
            off.plan.last_processed_cycle_key(),
            plan.plan.last_processed_cycle_key()
        );
        assert!(off.plan.next_scheduled_at().is_none());
        assert_eq!(off.plan.revision(), 0);
        Users::update(&db, user, 2, NOW + 4, user_draft(true))
            .await
            .unwrap();
        assert_eq!(Wallets::get(&db, user).await.unwrap(), wallet);
        // A manually disabled plan remains disabled when its User returns.
        Plans::set_enabled(&db, toggle(user, 0, false, NOW + 5))
            .await
            .unwrap();
        Users::update(&db, user, 3, NOW + 6, user_draft(false))
            .await
            .unwrap();
        Users::update(&db, user, 4, NOW + 7, user_draft(true))
            .await
            .unwrap();
        let off = Plans::get(&db, user).await.unwrap().unwrap();
        assert!(!off.plan.enabled());
        assert!(off.plan.next_scheduled_at().is_none());
        assert_eq!(off.plan.revision(), 1);
        assert_eq!(Wallets::get(&db, user).await.unwrap(), wallet);
    }
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 2);
    db.runtime().close_and_drain().await;
}
async fn user_posting_failure_is_atomic(db: TestDatabase) {
    use cyder_database::user::UserRepository as Users;
    seed(&db, 101, i64::MAX, false).await;
    let first = Plans::save(&db, create(101, Mode::FixedGrant, true))
        .await
        .unwrap();
    let mut draft = user_draft(true);
    draft.rate_limit_rpm = Some(12);
    let error = Users::update(&db, 101, 0, NOW + 2, draft)
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        cyder_database::user::UserRepositoryError::Plan(Error::Domain(CreditErrorV2::Overflow))
    ));
    assert!(!Users::get_root(&db, 101).await.unwrap().is_enabled());
    assert_eq!(Users::get_root(&db, 101).await.unwrap().revision(), 0);
    assert_eq!(Plans::get(&db, 101).await.unwrap().unwrap(), first.snapshot);
    assert_eq!(
        cyder_database::user_admission_policy::UserAdmissionPolicyRepository::get(&db, 101)
            .await
            .unwrap()
            .revision(),
        0
    );
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 0);
    assert_eq!(Wallets::get(&db, 101).await.unwrap().revision(), 0);
    db.runtime().close_and_drain().await;
}
async fn user_disable_enable_interleaving(db: TestDatabase) {
    use cyder_database::user::UserRepository as Users;
    seed(&db, 101, 0, true).await;
    Plans::save(&db, create(101, Mode::FixedGrant, false))
        .await
        .unwrap();
    let gate = Arc::new(Barrier::new(3));
    let disabling = {
        let db = db.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.wait().await;
            Users::update(&db, 101, 0, NOW + 2, user_draft(false)).await
        })
    };
    let enabling = {
        let db = db.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.wait().await;
            Plans::set_enabled(&db, toggle(101, 0, true, NOW + 2)).await
        })
    };
    gate.wait().await;
    disabling.await.unwrap().unwrap();
    enabling.await.unwrap().unwrap();
    let final_plan = Plans::get(&db, 101).await.unwrap().unwrap();
    assert!(final_plan.plan.enabled());
    assert!(final_plan.plan.next_scheduled_at().is_none());
    assert_eq!(final_plan.plan.revision(), 1);
    assert!(!Users::get_root(&db, 101).await.unwrap().is_enabled());
    let balance = Wallets::get(&db, 101).await.unwrap().amounts().available();
    assert!(balance == 0 || balance == 10_000_000);
    assert_eq!(
        count(&db, "credit_replenishment_cycle").await,
        if balance == 0 { 0 } else { 1 }
    );
    Users::update(&db, 101, 1, NOW + 3, user_draft(true))
        .await
        .unwrap();
    assert_eq!(
        Wallets::get(&db, 101).await.unwrap().amounts().available(),
        10_000_000
    );
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 1);
    db.runtime().close_and_drain().await;
}
both!(
    sqlite_user_disable_restore,
    postgres_user_disable_restore,
    user_disable_restore
);
both!(
    sqlite_user_posting_failure,
    postgres_user_posting_failure,
    user_posting_failure_is_atomic
);
both!(
    sqlite_user_status_race,
    postgres_user_status_race,
    user_disable_enable_interleaving
);
both!(
    sqlite_create_edit_switch,
    postgres_create_edit_switch,
    create_edit_switch
);
both!(
    sqlite_zero_and_due_preservation,
    postgres_zero_and_due_preservation,
    zero_is_processed_and_save_preserves_due
);
both!(
    sqlite_disabled_and_zero_reenable,
    postgres_disabled_and_zero_reenable,
    disabled_creation_and_zero_reenable
);
both!(
    sqlite_audit_atomicity,
    postgres_audit_atomicity,
    audited_actual_results_and_rollback
);
both!(
    sqlite_concurrent_cas,
    postgres_concurrent_cas,
    concurrent_create_and_toggle
);
both!(
    sqlite_overflow_and_owner,
    postgres_overflow_and_owner,
    overflow_and_owner_constraints
);

#[path = "phase2_replenishment/scheduler.rs"]
mod scheduler;
