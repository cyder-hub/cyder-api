use cyder_database::{
    TestDatabase,
    credit_account::WalletRepository as Wallets,
    credit_replenishment::{
        PlanRepository as Plans, PlanRepositoryError as Error, PlanSave as Save,
        PlanToggle as Toggle,
    },
};
use cyder_domain::credit::{
    CreditReplenishmentInterval as Interval, CreditReplenishmentMode as Mode, wallet::*,
};
use std::sync::Arc;
use tokio::sync::Barrier;
const NOW: i64 = 1_900_000_000_000;

pub(super) async fn seed(db: &TestDatabase, user: i64, balance: i64, enabled: bool) {
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({user},'plan-{user}','Plan',{enabled},0,{NOW},{NOW},'user','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000001',1); INSERT INTO user_admission_policy VALUES({user},NULL,NULL,0,{NOW},{NOW}); INSERT INTO credit_account VALUES({user},'USD',{balance},0,0,{NOW});")).await.unwrap();
    if balance > 0 {
        db.execute_batch(format!("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES({}, {user},'OPENING_GRANT',{balance},{NOW});",user+1000)).await.unwrap();
    }
}

pub(super) fn rules(
    mode: Mode,
    amount: i64,
    cap: Option<i64>,
    interval: Interval,
) -> CreditPlanRules {
    CreditPlanRules::new(
        CreditTerms::try_new(mode, amount, cap).unwrap(),
        interval,
        chrono_tz::UTC,
    )
}

pub(super) fn create(user_id: i64, mode: Mode, enabled: bool) -> Save {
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

async fn create_edit_switch(db: TestDatabase) {
    for (id, mode) in [(101, Mode::FixedGrant), (102, Mode::TopUpTo)] {
        seed(&db, id, 3_000_000, true).await;
        let first = Plans::save(&db, create(id, mode, true)).await.unwrap();
        let amount = if mode == Mode::FixedGrant {
            10_000_000
        } else {
            7_000_000
        };
        assert_eq!(first.previous_version_id, None);
        assert_eq!(first.previous_enabled, None);
        assert_posted_reference(&db, &first);
        assert_eq!(first.granted_amount_picos, amount);
        assert_eq!(first.wallet.amounts().available(), 3_000_000 + amount);
        assert_eq!(
            first.cycle.as_ref().unwrap().execution_reason(),
            CreditCycleReason::PlanEnabled
        );
        assert_eq!(first.snapshot.plan.revision(), 0);
        assert!(first.snapshot.plan.next_scheduled_at().unwrap() > NOW);
        let original = first.snapshot;
        let version_id = original.version.id();
        let off = Plans::set_enabled(&db, toggle(id, 0, false, NOW + 2))
            .await
            .unwrap();
        assert_eq!(off.previous_version_id, Some(version_id));
        assert_eq!(off.previous_enabled, Some(true));
        assert!(off.transaction_id.is_none());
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
        assert!(noop.transaction_id.is_none());
        assert_eq!(noop.snapshot, on.snapshot);
        assert!(matches!(
            Plans::set_enabled(&db, toggle(id, 2, true, NOW + 5)).await,
            Err(Error::Domain(CreditError::Conflict))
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

async fn log_failure_and_financial_atomicity(db: TestDatabase) {
    seed(&db, 101, 0, true).await;
    seed(&db, 102, 0, true).await;
    insert_fault(&db, "operation_audit", true).await;
    let first = Plans::save(&db, create(101, Mode::FixedGrant, true))
        .await
        .unwrap();
    assert!(first.changed);
    assert_eq!(first.snapshot.plan.revision(), 0);
    assert!(first.snapshot.plan.enabled());
    assert_eq!(first.granted_amount_picos, 10_000_000);
    assert_eq!(first.wallet.amounts().available(), 10_000_000);
    assert!(first.cycle.is_some());

    insert_fault(&db, "credit_transaction", true).await;
    assert!(
        Plans::save(&db, create(102, Mode::FixedGrant, true))
            .await
            .is_err()
    );
    assert!(Plans::get(&db, 102).await.unwrap().is_none());
    assert_eq!(
        Wallets::get(&db, 102).await.unwrap().amounts().available(),
        0
    );
    assert_eq!(count(&db, "credit_replenishment_plan_version").await, 1);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 1);
    assert_eq!(count(&db, "credit_transaction").await, 1);
    insert_fault(&db, "credit_transaction", false).await;
    let retried = Plans::save(&db, create(102, Mode::FixedGrant, true))
        .await
        .unwrap();
    assert_eq!(retried.wallet.amounts().available(), 10_000_000);
    assert_eq!(count(&db, "credit_replenishment_plan_version").await, 2);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 2);
    assert_eq!(count(&db, "credit_transaction").await, 2);

    let off = Plans::set_enabled(&db, toggle(101, 0, false, NOW + 2))
        .await
        .unwrap();
    assert!(off.changed);
    let noop = Plans::set_enabled(&db, toggle(101, 1, false, NOW + 3))
        .await
        .unwrap();
    assert!(!noop.changed);
    assert_eq!(noop.wallet, off.wallet);
    assert_eq!(noop.snapshot, off.snapshot);
    assert!(
        Plans::set_enabled(&db, toggle(101, 0, true, NOW + 4))
            .await
            .is_err()
    );
    assert_eq!(Plans::get(&db, 101).await.unwrap().unwrap(), off.snapshot);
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
            Err(Error::Domain(CreditError::Conflict)) => conflict += 1,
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
            Err(Error::Domain(CreditError::Conflict)) => conflict += 1,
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
        Err(Error::Domain(CreditError::Overflow))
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
        cyder_database::user::UserRepositoryError::Plan(Error::Domain(CreditError::Overflow))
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

async fn insert_fault(db: &TestDatabase, table: &str, enabled: bool) {
    assert!(matches!(table, "operation_audit" | "credit_transaction"));
    let name = format!("fail_{table}");
    let sql = match (db.backend(), enabled) {
        (cyder_database::runtime::DatabaseBackendKind::Sqlite, true) => format!(
            "CREATE TRIGGER {name} BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT, 'synthetic insert fault'); END;"
        ),
        (cyder_database::runtime::DatabaseBackendKind::Sqlite, false) => {
            format!("DROP TRIGGER {name};")
        }
        (cyder_database::runtime::DatabaseBackendKind::Postgres, true) => format!(
            "CREATE FUNCTION {name}() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'synthetic insert fault'; END $$; CREATE TRIGGER {name} BEFORE INSERT ON {table} FOR EACH ROW EXECUTE FUNCTION {name}();"
        ),
        (cyder_database::runtime::DatabaseBackendKind::Postgres, false) => {
            format!("DROP TRIGGER {name} ON {table}; DROP FUNCTION {name}();")
        }
    };
    db.execute_batch(sql).await.unwrap();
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

fn assert_posted_reference(
    db: &TestDatabase,
    result: &cyder_database::credit_replenishment::PlanMutation,
) {
    use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::BigInt};
    #[derive(QueryableByName)]
    struct Row {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    let id = result.transaction_id.expect("real posted grant ID");
    let cycle = result.cycle.as_ref().unwrap();
    let sql = format!(
        "SELECT COUNT(*) AS value FROM credit_transaction WHERE id={id} AND replenishment_cycle_id={} AND user_id={} AND amount_picos={}",
        cycle.id(),
        cycle.user_id(),
        result.granted_amount_picos
    );
    let row = match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => diesel::sql_query(&sql)
            .get_result::<Row>(&mut diesel::SqliteConnection::establish(db.database_url()).unwrap())
            .unwrap(),
        cyder_database::runtime::DatabaseBackendKind::Postgres => diesel::sql_query(&sql)
            .get_result::<Row>(&mut diesel::PgConnection::establish(db.database_url()).unwrap())
            .unwrap(),
    };
    assert_eq!(row.value, 1);
}

both!(
    sqlite_create_edit_switch,
    postgres_create_edit_switch,
    create_edit_switch
);
both!(
    sqlite_zero_is_processed_and_save_preserves_due,
    postgres_zero_is_processed_and_save_preserves_due,
    zero_is_processed_and_save_preserves_due
);
both!(
    sqlite_disabled_creation_and_zero_reenable,
    postgres_disabled_creation_and_zero_reenable,
    disabled_creation_and_zero_reenable
);
both!(
    sqlite_log_failure_and_financial_atomicity,
    postgres_log_failure_and_financial_atomicity,
    log_failure_and_financial_atomicity
);
both!(
    sqlite_concurrent_create_and_toggle,
    postgres_concurrent_create_and_toggle,
    concurrent_create_and_toggle
);
both!(
    sqlite_overflow_and_owner_constraints,
    postgres_overflow_and_owner_constraints,
    overflow_and_owner_constraints
);
both!(
    sqlite_user_disable_restore,
    postgres_user_disable_restore,
    user_disable_restore
);
both!(
    sqlite_user_posting_failure_is_atomic,
    postgres_user_posting_failure_is_atomic,
    user_posting_failure_is_atomic
);
both!(
    sqlite_user_disable_enable_interleaving,
    postgres_user_disable_enable_interleaving,
    user_disable_enable_interleaving
);

#[path = "plan_cases/scheduler_cases.rs"]
mod scheduler_cases;

async fn timezone_sync_commits_before_stale_management_cas(db: TestDatabase) {
    for (user, save) in [(101, true), (102, false)] {
        seed(&db, user, 0, true).await;
        let original = Plans::save(&db, create(user, Mode::FixedGrant, false))
            .await
            .unwrap();
        let timezone = chrono_tz::Asia::Shanghai;
        let result = if save {
            Plans::save(
                &db,
                Save {
                    expected_revision: Some(0),
                    initial_enabled: None,
                    rules: original.snapshot.version.rules().with_timezone(timezone),
                    now: NOW + 2,
                    ..create(user, Mode::FixedGrant, false)
                },
            )
            .await
        } else {
            Plans::set_enabled(
                &db,
                Toggle {
                    server_timezone: timezone,
                    ..toggle(user, 0, true, NOW + 2)
                },
            )
            .await
        };
        assert!(matches!(result, Err(Error::Domain(CreditError::Conflict))));
        let synchronized = Plans::get(&db, user).await.unwrap().unwrap();
        assert_eq!(synchronized.plan.revision(), 1);
        assert!(!synchronized.plan.enabled());
        assert_eq!(synchronized.plan.next_scheduled_at(), None);
        assert_eq!(synchronized.version.rules().timezone(), timezone);
        assert_ne!(synchronized.version.id(), original.snapshot.version.id());
        assert_eq!(Wallets::get(&db, user).await.unwrap(), original.wallet);
        let retry = Plans::set_enabled(
            &db,
            Toggle {
                server_timezone: timezone,
                ..toggle(user, 1, false, NOW + 3)
            },
        )
        .await
        .unwrap();
        assert!(!retry.changed);
        assert_eq!(retry.snapshot, synchronized);
    }
    assert_eq!(count(&db, "credit_replenishment_plan_version").await, 4);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 0);
    assert_eq!(count(&db, "credit_transaction").await, 0);
    db.runtime().close_and_drain().await;
}

both!(
    sqlite_timezone_sync_survives_stale_cas,
    postgres_timezone_sync_survives_stale_cas,
    timezone_sync_commits_before_stale_management_cas
);
