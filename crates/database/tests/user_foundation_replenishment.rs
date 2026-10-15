#[path = "fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
mod baseline;
#[path = "fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

use chrono::{TimeZone, Utc};
use cyder_database::{
    TestDatabase,
    credit_replenishment::user::{UserCreditReplenishmentRepository, UserCycleOutcome},
    user::{CreateUserInput, UserRepository},
};
use cyder_domain::{
    credit::{AccountCurrency, CreditReplenishmentPlanPayload, ManagerAmountMicros},
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode},
    user::UserUpdateDraft,
};

fn top_up(target: i64) -> CreditReplenishmentPlanPayload {
    CreditReplenishmentPlanPayload {
        mode: CreditReplenishmentMode::TopUpTo,
        interval: CreditReplenishmentInterval::Daily,
        grant_amount_micros: None,
        cap_amount_micros: None,
        target_amount_micros: Some(target),
    }
}

fn fixed(grant: i64, cap: i64) -> CreditReplenishmentPlanPayload {
    CreditReplenishmentPlanPayload {
        mode: CreditReplenishmentMode::FixedGrant,
        interval: CreditReplenishmentInterval::Daily,
        grant_amount_micros: Some(grant),
        cap_amount_micros: Some(cap),
        target_amount_micros: None,
    }
}

async fn upgrade_current(database: &TestDatabase) {
    // This current-repository fixture has a valid synthetic credential before
    // crossing the frozen User-login boundary; the source17 baseline is intact.
    database.execute_batch("UPDATE manager_credential SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture',credential_epoch='00000000-0000-4000-8000-000000000001'").await.unwrap();
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
        database.database_url(), std::time::Duration::from_secs(5), database.runtime().id_generator().as_ref(), AccountCurrency::Usd,
    ).expect("owned current-repository fixture should upgrade successfully"));
}

#[tokio::test]
async fn sqlite_first_plan_enable_grants_current_cycle_once() {
    let database = TestDatabase::new_sqlite_default("user-replenishment-first-enable.sqlite").await;
    assert!(transition::apply(&database, false).unwrap());
    upgrade_current(&database).await;
    let now = Utc
        .with_ymd_and_hms(2026, 9, 26, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let owner = UserRepository::create_with_account(
        &database,
        CreateUserInput {
            username: "alice".to_owned(),
            nickname: "Alice".to_owned(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: now,
        },
    )
    .await
    .unwrap();
    let result = UserCreditReplenishmentRepository::replace(
        &database,
        owner.account_id,
        0,
        top_up(100),
        chrono_tz::UTC,
        now,
    )
    .await
    .unwrap();
    let cycle = result.enable_cycle.unwrap();
    assert_eq!(cycle.granted_amount_picos, 100_000_000);
    assert_eq!(cycle.credit_transaction_id.is_some(), true);
    let rows = baseline::accounting::snapshot::rows(
        &database,
        "SELECT execution_reason||':'||CAST(executed_at AS TEXT) AS value FROM credit_replenishment_cycle",
    );
    assert_eq!(rows, [format!("PLAN_ENABLED:{now}")]);
    let tomorrow = now + 86_400_000;
    assert!(matches!(
        UserCreditReplenishmentRepository::execute_due(&database, result.plan.id, tomorrow, false)
            .await
            .unwrap(),
        UserCycleOutcome::Advanced { .. }
    ));
    assert_eq!(
        baseline::accounting::snapshot::rows(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_cycle"
        ),
        ["1"]
    );
    database.execute_batch(format!(
        "UPDATE credit_balance_projection SET available_amount_picos=0,revision=revision+1 WHERE credit_account_id={}",owner.account_id
    )).await.unwrap();
    assert_eq!(
        UserCreditReplenishmentRepository::execute_due(
            &database,
            result.plan.id,
            tomorrow + 1,
            false
        )
        .await
        .unwrap(),
        UserCycleOutcome::NotDue,
    );
    let disabled = UserCreditReplenishmentRepository::disable(
        &database,
        owner.account_id,
        result.plan.revision,
        tomorrow + 2,
    )
    .await
    .unwrap();
    let reenabling = UserCreditReplenishmentRepository::replace(
        &database,
        owner.account_id,
        disabled.revision,
        top_up(100),
        chrono_tz::UTC,
        tomorrow + 3,
    )
    .await
    .unwrap();
    assert_eq!(
        reenabling.enable_cycle.unwrap().granted_amount_picos,
        100_000_000
    );
    assert_eq!(
        baseline::accounting::snapshot::rows(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_cycle"
        ),
        ["2"]
    );
    database.runtime().close_and_drain().await;
}

async fn assert_user_disable_and_concurrent_reenable(database: &TestDatabase) {
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    let now = Utc
        .with_ymd_and_hms(2026, 9, 26, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let owner = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "bob".to_owned(),
            nickname: "Bob".to_owned(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: now,
        },
    )
    .await
    .unwrap();
    let plan = UserCreditReplenishmentRepository::replace(
        database,
        owner.account_id,
        0,
        top_up(100),
        chrono_tz::UTC,
        now,
    )
    .await
    .unwrap()
    .plan;
    let disabled = UserCreditReplenishmentRepository::update_user(
        database,
        owner.user.id(),
        0,
        now + 1,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "Bob".to_owned(),
            is_enabled: false,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    assert!(!disabled.update.user.is_enabled());
    assert!(disabled.enable_cycle.is_none());
    let tomorrow = now + 86_400_000;
    database.execute_batch(format!(
        "UPDATE credit_balance_projection SET available_amount_picos=-50000000,revision=revision+1 WHERE credit_account_id={}",owner.account_id
    )).await.unwrap();
    assert!(
        UserCreditReplenishmentRepository::list_due(database, tomorrow, None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        UserCreditReplenishmentRepository::execute_due(database, plan.id, tomorrow, false)
            .await
            .unwrap(),
        UserCycleOutcome::UserDisabled
    );
    let (enable, due) = tokio::join!(
        UserCreditReplenishmentRepository::update_user(
            database,
            owner.user.id(),
            1,
            tomorrow,
            UserUpdateDraft {
                expected_policy_revision: 1,
                nickname: "Bob".to_owned(),
                is_enabled: true,
                rate_limit_rpm: None,
                max_concurrent_requests: None
            }
        ),
        UserCreditReplenishmentRepository::execute_due(database, plan.id, tomorrow, false),
    );
    let enable = enable.unwrap();
    assert!(enable.update.reenabled);
    assert_eq!(
        enable.enable_cycle.unwrap().granted_amount_picos,
        150_000_000
    );
    assert!(matches!(
        due.unwrap(),
        UserCycleOutcome::UserDisabled | UserCycleOutcome::NotDue
    ));
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_cycle"
        ),
        ["2"]
    );
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT execution_reason AS value FROM credit_replenishment_cycle ORDER BY created_at"
        ),
        ["PLAN_ENABLED", "USER_ENABLED"]
    );
    let repeat = UserCreditReplenishmentRepository::update_user(
        database,
        owner.user.id(),
        2,
        tomorrow + 1,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "Bob".to_owned(),
            is_enabled: true,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    assert!(!repeat.update.reenabled);
    assert!(repeat.enable_cycle.is_none());
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_disabled_user_is_filtered_and_reenable_grant_is_atomic_with_worker() {
    let database = TestDatabase::new_sqlite_default("user-replenishment-reenable.sqlite").await;
    assert_user_disable_and_concurrent_reenable(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_disabled_user_is_filtered_and_reenable_grant_is_atomic_with_worker() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_user_disable_and_concurrent_reenable(&database).await;
}

async fn assert_fixed_recovery_skips_and_zero_cycle_is_retained(database: &TestDatabase) {
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    let zone = chrono_tz::America::New_York;
    let created = Utc
        .with_ymd_and_hms(2026, 3, 7, 17, 0, 0)
        .unwrap()
        .timestamp_millis();
    let owner = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "carol".to_owned(),
            nickname: "Carol".to_owned(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: created,
        },
    )
    .await
    .unwrap();
    let plan = UserCreditReplenishmentRepository::replace(
        database,
        owner.account_id,
        0,
        fixed(100, 100),
        zone,
        created,
    )
    .await
    .unwrap();
    assert!(plan.enable_cycle.is_none());
    let recovery = Utc
        .with_ymd_and_hms(2026, 3, 8, 16, 0, 0)
        .unwrap()
        .timestamp_millis();
    let skipped =
        UserCreditReplenishmentRepository::execute_due(database, plan.plan.id, recovery, true)
            .await
            .unwrap();
    let UserCycleOutcome::Advanced { next_scheduled_at } = skipped else {
        panic!("fixed recovery must skip")
    };
    assert_eq!(
        next_scheduled_at,
        Utc.with_ymd_and_hms(2026, 3, 9, 4, 0, 0)
            .unwrap()
            .timestamp_millis()
    );
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_cycle"
        ),
        ["0"]
    );
    assert_eq!(UserCreditReplenishmentRepository::execute_due(
        database,plan.plan.id,recovery+1,false,
    ).await.unwrap(),UserCycleOutcome::NotDue);
    let normal = Utc
        .with_ymd_and_hms(2026, 3, 9, 16, 0, 0)
        .unwrap()
        .timestamp_millis();
    let UserCycleOutcome::Applied { cycle, .. } =
        UserCreditReplenishmentRepository::execute_due(database, plan.plan.id, normal, false)
            .await
            .unwrap()
    else {
        panic!("current fixed cycle should grant")
    };
    assert_eq!(cycle.granted_amount_picos, 100_000_000);
    assert_eq!(cycle.credit_transaction_id.is_some(), true);
    let at_cap = Utc
        .with_ymd_and_hms(2026, 3, 10, 16, 0, 0)
        .unwrap()
        .timestamp_millis();
    let UserCycleOutcome::Applied { cycle, .. } =
        UserCreditReplenishmentRepository::execute_due(database, plan.plan.id, at_cap, false)
            .await
            .unwrap()
    else {
        panic!("fixed zero cycle should be recorded")
    };
    assert_eq!(cycle.granted_amount_picos, 0);
    assert!(cycle.credit_transaction_id.is_none());
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT execution_reason AS value FROM credit_replenishment_cycle ORDER BY created_at"
        ),
        ["SCHEDULED", "SCHEDULED"]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_fixed_recovery_skips_dst_boundary_and_records_zero_at_cap() {
    let database = TestDatabase::new_sqlite_default("user-replenishment-fixed-dst.sqlite").await;
    assert_fixed_recovery_skips_and_zero_cycle_is_retained(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_fixed_recovery_skips_dst_boundary_and_records_zero_at_cap() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_fixed_recovery_skips_and_zero_cycle_is_retained(&database).await;
}

async fn assert_top_up_overflow_rolls_back_plan_cycle_and_ledger(database: &TestDatabase) {
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    let now = Utc
        .with_ymd_and_hms(2026, 9, 26, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let owner = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "dora".to_owned(),
            nickname: "Dora".to_owned(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: now,
        },
    )
    .await
    .unwrap();
    database.execute_batch(format!(
        "UPDATE credit_balance_projection SET available_amount_picos={} WHERE credit_account_id={}",
        i64::MIN,owner.account_id
    )).await.unwrap();
    assert!(
        UserCreditReplenishmentRepository::replace(
            database,
            owner.account_id,
            0,
            top_up(100),
            chrono_tz::UTC,
            now,
        )
        .await
        .is_err()
    );
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_plan"
        ),
        ["0"]
    );
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_cycle"
        ),
        ["0"]
    );
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        ["0"]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_top_up_overflow_rolls_back_plan_cycle_and_ledger() {
    let database = TestDatabase::new_sqlite_default("user-replenishment-rollback.sqlite").await;
    assert_top_up_overflow_rolls_back_plan_cycle_and_ledger(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_top_up_overflow_rolls_back_plan_cycle_and_ledger() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_top_up_overflow_rolls_back_plan_cycle_and_ledger(&database).await;
}

async fn assert_legacy_zero_cycle_remains_a_dedup_receipt(database: &TestDatabase) {
    baseline::seed(database).await;
    assert!(transition::apply(database, false).unwrap());
    database.execute_batch(
        "UPDATE credit_replenishment_plan SET enabled=FALSE,next_scheduled_at=NULL,revision=1,updated_at=101 WHERE id=700"
    ).await.unwrap();
    let before = baseline::accounting::snapshot::rows(
        database,
        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction",
    );
    let result =
        UserCreditReplenishmentRepository::replace(database, 91, 1, top_up(5), chrono_tz::UTC, 102)
            .await
            .unwrap();
    assert_eq!(result.plan.id, 700);
    assert!(result.enable_cycle.is_none());
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_cycle WHERE plan_id=700"
        ),
        ["1"]
    );
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(granted_amount_picos AS TEXT) AS value FROM credit_replenishment_cycle WHERE plan_id=700"
        ),
        ["0"]
    );
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        before
    );
    assert!(
        database
            .execute_batch(
                "UPDATE credit_replenishment_cycle SET execution_reason='PLAN_ENABLED' WHERE id=702"
            )
            .await
            .is_err()
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_legacy_zero_cycle_blocks_new_same_period_top_up() {
    let database = TestDatabase::new_sqlite_default("user-replenishment-legacy-zero.sqlite").await;
    assert_legacy_zero_cycle_remains_a_dedup_receipt(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_legacy_zero_cycle_blocks_new_same_period_top_up() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_legacy_zero_cycle_remains_a_dedup_receipt(&database).await;
}

async fn assert_future_plan_edit_is_not_used_by_current_enable(database: &TestDatabase) {
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    let now = Utc
        .with_ymd_and_hms(2026, 9, 26, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let owner = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "erin".to_owned(),
            nickname: "Erin".to_owned(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: now,
        },
    )
    .await
    .unwrap();
    let fixed_plan = UserCreditReplenishmentRepository::replace(
        database,
        owner.account_id,
        0,
        fixed(100, 100),
        chrono_tz::UTC,
        now,
    )
    .await
    .unwrap()
    .plan;
    let edited = UserCreditReplenishmentRepository::replace(
        database,
        owner.account_id,
        fixed_plan.revision,
        top_up(200),
        chrono_tz::UTC,
        now + 1,
    )
    .await
    .unwrap();
    assert!(edited.enable_cycle.is_none());
    assert_eq!(edited.plan.id, fixed_plan.id);
    let disabled = UserCreditReplenishmentRepository::update_user(
        database,
        owner.user.id(),
        0,
        now + 2,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "Erin".to_owned(),
            is_enabled: false,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    assert!(!disabled.update.user.is_enabled());
    let enabled = UserCreditReplenishmentRepository::update_user(
        database,
        owner.user.id(),
        1,
        now + 3,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "Erin".to_owned(),
            is_enabled: true,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    assert!(enabled.update.reenabled);
    assert!(
        enabled.enable_cycle.is_none(),
        "current fixed version must govern enable"
    );
    let tomorrow = now + 86_400_000;
    let UserCycleOutcome::Applied { cycle, .. } =
        UserCreditReplenishmentRepository::execute_due(database, fixed_plan.id, tomorrow, false)
            .await
            .unwrap()
    else {
        panic!("future top-up version must apply at its boundary")
    };
    assert_eq!(cycle.granted_amount_picos, 200_000_000);
    assert_eq!(cycle.plan_version_id, edited.plan.latest_version.id);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_future_plan_edit_does_not_change_current_enable_terms() {
    let database =
        TestDatabase::new_sqlite_default("user-replenishment-future-version.sqlite").await;
    assert_future_plan_edit_is_not_used_by_current_enable(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_future_plan_edit_does_not_change_current_enable_terms() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_future_plan_edit_is_not_used_by_current_enable(&database).await;
}

async fn assert_failed_user_reenable_rolls_back_status_and_money(database: &TestDatabase) {
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    let now = Utc
        .with_ymd_and_hms(2026, 9, 26, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let owner = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "flora".to_owned(),
            nickname: "Flora".to_owned(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: now,
        },
    )
    .await
    .unwrap();
    UserCreditReplenishmentRepository::replace(
        database,
        owner.account_id,
        0,
        top_up(100),
        chrono_tz::UTC,
        now,
    )
    .await
    .unwrap();
    UserCreditReplenishmentRepository::update_user(
        database,
        owner.user.id(),
        0,
        now + 1,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "Flora".to_owned(),
            is_enabled: false,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    database.execute_batch(format!(
        "UPDATE credit_balance_projection SET available_amount_picos={} WHERE credit_account_id={}",
        i64::MIN,owner.account_id
    )).await.unwrap();
    let tomorrow = now + 86_400_000;
    assert!(
        UserCreditReplenishmentRepository::update_user(
            database,
            owner.user.id(),
            1,
            tomorrow,
            UserUpdateDraft {
                expected_policy_revision: 1,
                nickname: "Flora".to_owned(),
                is_enabled: true,
                rate_limit_rpm: None,
                max_concurrent_requests: None
            }
        )
        .await
        .is_err()
    );
    let after = UserRepository::get(database, owner.user.id())
        .await
        .unwrap();
    assert!(!after.user.is_enabled());
    assert_eq!(after.user.revision(), 1);
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_cycle"
        ),
        ["1"]
    );
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction"
        ),
        ["1"]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_failed_user_reenable_rolls_back_status_and_money() {
    let database =
        TestDatabase::new_sqlite_default("user-replenishment-reenable-rollback.sqlite").await;
    assert_failed_user_reenable_rolls_back_status_and_money(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_failed_user_reenable_rolls_back_status_and_money() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_failed_user_reenable_rolls_back_status_and_money(&database).await;
}

async fn assert_plan_can_be_enabled_for_disabled_user_without_grant(database: &TestDatabase) {
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    let now = Utc
        .with_ymd_and_hms(2026, 9, 26, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let owner = UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: "george".to_owned(),
            nickname: "George".to_owned(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: now,
        },
    )
    .await
    .unwrap();
    UserCreditReplenishmentRepository::update_user(
        database,
        owner.user.id(),
        0,
        now + 1,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "George".to_owned(),
            is_enabled: false,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    let plan = UserCreditReplenishmentRepository::replace(
        database,
        owner.account_id,
        0,
        top_up(100),
        chrono_tz::UTC,
        now + 2,
    )
    .await
    .unwrap();
    assert!(plan.plan.enabled);
    assert!(plan.enable_cycle.is_none());
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_cycle"
        ),
        ["0"]
    );
    let enabled = UserCreditReplenishmentRepository::update_user(
        database,
        owner.user.id(),
        1,
        now + 3,
        UserUpdateDraft {
            expected_policy_revision: 1,
            nickname: "George".to_owned(),
            is_enabled: true,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        enabled.enable_cycle.unwrap().granted_amount_picos,
        100_000_000
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_plan_can_be_enabled_for_disabled_user_without_grant() {
    let database =
        TestDatabase::new_sqlite_default("user-replenishment-disabled-first.sqlite").await;
    assert_plan_can_be_enabled_for_disabled_user_without_grant(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_plan_can_be_enabled_for_disabled_user_without_grant() {
    let url = baseline::accounting::dedicated_postgres_url(baseline::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, baseline::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_plan_can_be_enabled_for_disabled_user_without_grant(&database).await;
}
