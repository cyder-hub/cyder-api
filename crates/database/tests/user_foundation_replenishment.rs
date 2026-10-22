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

use cyder_database::credit_replenishment::v2::{
    PlanMutationV2, PlanRepositoryErrorV2, PlanRepositoryV2 as NativePlans, PlanSaveV2,
    PlanToggleV2,
};
use cyder_database::user::{UserWalletAdjustmentInput, UserWalletRepository};
use cyder_domain::credit::{CreditAdjustmentOperation, v2::CreditPlanInputV2};
const NOW: i64 = 1_790_424_000_000;
async fn native_owner(database: &TestDatabase, name: &str, now: i64) -> i64 {
    assert!(transition::apply(database, false).unwrap());
    upgrade_current(database).await;
    UserRepository::create_with_account(
        database,
        CreateUserInput {
            username: name.into(),
            nickname: name.into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            created_at: now,
        },
    )
    .await
    .unwrap()
    .user
    .id()
}
async fn save(
    database: &TestDatabase,
    user: i64,
    expected: Option<i64>,
    payload: CreditReplenishmentPlanPayload,
    zone: chrono_tz::Tz,
    now: i64,
) -> Result<PlanMutationV2, PlanRepositoryErrorV2> {
    let rules = CreditPlanInputV2 {
        mode: payload.mode,
        interval: payload.interval,
        grant_amount_micros: payload.grant_amount_micros,
        cap_amount_micros: payload.cap_amount_micros,
        target_amount_micros: payload.target_amount_micros,
    }
    .validate(zone)
    .unwrap();
    NativePlans::save(
        database,
        PlanSaveV2 {
            user_id: user,
            expected_revision: expected,
            initial_enabled: expected.is_none().then_some(true),
            rules,
            now,
        },
    )
    .await
}
async fn set_user(
    database: &TestDatabase,
    user: i64,
    revision: i64,
    enabled: bool,
    now: i64,
) -> Result<cyder_database::user::UserUpdateResult, cyder_database::user::UserRepositoryError> {
    UserRepository::update_in_timezone(
        database,
        user,
        revision,
        now,
        UserUpdateDraft {
            nickname: "Native plan owner".into(),
            is_enabled: enabled,
            expected_policy_revision: 1,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
        },
        chrono_tz::UTC,
    )
    .await
}
async fn deduct(database: &TestDatabase, user: i64, micros: i64, at: i64) {
    UserWalletRepository::adjust(
        database,
        UserWalletAdjustmentInput {
            user_id: user,
            operation_id: uuid::Uuid::new_v4(),
            operation: CreditAdjustmentOperation::Deduct,
            amount: ManagerAmountMicros::try_new(micros).unwrap(),
            reason: "native plan boundary".into(),
            created_at: at,
        },
    )
    .await
    .unwrap();
}
fn count(database: &TestDatabase, table: &str) -> String {
    baseline::accounting::snapshot::rows(
        database,
        &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table}"),
    )[0]
    .clone()
}

#[tokio::test]
async fn sqlite_first_plan_enable_grants_current_cycle_once() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-replenishment-first-enable.sqlite").await;
    let user = native_owner(&database, "alice", NOW).await;
    let first = save(&database, user, None, top_up(100), chrono_tz::UTC, NOW)
        .await
        .unwrap();
    assert_eq!(first.granted_amount_picos, 100_000_000);
    assert!(first.cycle.is_some());
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    let zero = NativePlans::execute_due(&database, user, chrono_tz::UTC, due)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(zero.mutation.granted_amount_picos, 0);
    assert!(zero.mutation.cycle.is_none());
    deduct(&database, user, 100, due + 1).await;
    let off = NativePlans::set_enabled(
        &database,
        PlanToggleV2 {
            user_id: user,
            expected_revision: 0,
            enabled: false,
            server_timezone: chrono_tz::UTC,
            now: due + 2,
        },
    )
    .await
    .unwrap();
    let on = NativePlans::set_enabled(
        &database,
        PlanToggleV2 {
            user_id: user,
            expected_revision: off.snapshot.plan.revision(),
            enabled: true,
            server_timezone: chrono_tz::UTC,
            now: due + 3,
        },
    )
    .await
    .unwrap();
    assert!(on.cycle.is_none());
    assert_eq!(on.granted_amount_picos, 0);
    assert_eq!(count(&database, "credit_replenishment_cycle"), "1");
    assert_eq!(
        UserRepository::get(&database, user)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        0
    );
    {
        let idle = NativePlans::execute_due(&database, user, chrono_tz::UTC, due + 4)
            .await
            .unwrap()
            .unwrap();
        assert!(!idle.processed_current_cycle);
        assert!(!idle.mutation.changed);
        assert!(idle.mutation.cycle.is_none());
    }
    database.runtime().close_and_drain().await;
}

async fn assert_user_disable_and_concurrent_reenable(database: &TestDatabase) {
    let user = native_owner(database, "bob", NOW).await;
    let initial = save(database, user, None, top_up(100), chrono_tz::UTC, NOW)
        .await
        .unwrap();
    let due = initial.snapshot.plan.next_scheduled_at().unwrap();
    let disabled = set_user(database, user, 0, false, NOW + 1).await.unwrap();
    assert!(!disabled.user.is_enabled());
    deduct(database, user, 150, NOW + 2).await;
    assert!(
        NativePlans::list_due(database, due, None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    {
        let idle = NativePlans::execute_due(database, user, chrono_tz::UTC, due)
            .await
            .unwrap()
            .unwrap();
        assert!(!idle.processed_current_cycle);
        assert!(!idle.mutation.changed);
        assert!(idle.mutation.cycle.is_none());
    }
    let (enable, work) = tokio::join!(
        set_user(database, user, 1, true, due),
        NativePlans::execute_due(database, user, chrono_tz::UTC, due)
    );
    assert!(enable.unwrap().reenabled);
    let raced = work.unwrap().unwrap();
    assert!(!raced.processed_current_cycle);
    assert!(raced.mutation.cycle.is_none());
    let wallet = UserRepository::get(database, user).await.unwrap().wallet;
    assert_eq!(wallet.amounts().available(), 100_000_000);
    assert_eq!(count(database, "credit_replenishment_cycle"), "2");
    assert_eq!(
        baseline::accounting::snapshot::rows(
            database,
            "SELECT execution_reason AS value FROM credit_replenishment_cycle ORDER BY executed_at"
        ),
        ["PLAN_ENABLED", "USER_ENABLED"]
    );
    assert!(
        !set_user(database, user, 2, true, due + 1)
            .await
            .unwrap()
            .reenabled
    );
    assert_eq!(
        UserRepository::get(database, user).await.unwrap().wallet,
        wallet
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_disabled_user_is_filtered_and_reenable_grant_is_atomic_with_worker() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-replenishment-reenable.sqlite").await;
    assert_user_disable_and_concurrent_reenable(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_disabled_user_is_filtered_and_reenable_grant_is_atomic_with_worker() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_user_disable_and_concurrent_reenable(&database).await;
}

async fn assert_fixed_recovery_skips_and_zero_cycle_is_retained(database: &TestDatabase) {
    // Historical case name retained for recovery tracking. Both modes now process
    // startup's current cycle; zero grants advance only the persistent key.
    let zone = chrono_tz::America::New_York;
    let now = Utc
        .with_ymd_and_hms(2026, 3, 7, 17, 0, 0)
        .unwrap()
        .timestamp_millis();
    let user = native_owner(database, "carol", now).await;
    let initial = save(database, user, None, fixed(100, 100), zone, now)
        .await
        .unwrap();
    assert_eq!(initial.granted_amount_picos, 100_000_000);
    assert!(initial.cycle.is_some());
    let recovery = Utc
        .with_ymd_and_hms(2026, 3, 8, 16, 0, 0)
        .unwrap()
        .timestamp_millis();
    let zero = NativePlans::execute_due(database, user, zone, recovery)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(zero.mutation.granted_amount_picos, 0);
    assert!(zero.mutation.cycle.is_none());
    assert_eq!(
        zero.mutation.snapshot.plan.next_scheduled_at(),
        Some(
            Utc.with_ymd_and_hms(2026, 3, 9, 4, 0, 0)
                .unwrap()
                .timestamp_millis()
        )
    );
    assert_eq!(count(database, "credit_replenishment_cycle"), "1");
    deduct(database, user, 100, recovery + 1).await;
    {
        let idle = NativePlans::execute_due(database, user, zone, recovery + 2)
            .await
            .unwrap()
            .unwrap();
        assert!(!idle.processed_current_cycle);
        assert!(!idle.mutation.changed);
        assert!(idle.mutation.cycle.is_none());
    }
    let normal = recovery + 86_400_000;
    let grant = NativePlans::execute_due(database, user, zone, normal)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(grant.mutation.granted_amount_picos, 100_000_000);
    assert!(grant.mutation.cycle.is_some());
    let zero = NativePlans::execute_due(database, user, zone, normal + 86_400_000)
        .await
        .unwrap()
        .unwrap();
    assert!(zero.mutation.cycle.is_none());
    assert_eq!(count(database, "credit_replenishment_cycle"), "2");
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_fixed_recovery_skips_dst_boundary_and_records_zero_at_cap() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-replenishment-fixed-dst.sqlite").await;
    assert_fixed_recovery_skips_and_zero_cycle_is_retained(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_fixed_recovery_skips_dst_boundary_and_records_zero_at_cap() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_fixed_recovery_skips_and_zero_cycle_is_retained(&database).await;
}

async fn assert_top_up_overflow_rolls_back_plan_cycle_and_ledger(database: &TestDatabase) {
    let user = native_owner(database, "dora", NOW).await;
    database
        .execute_batch(format!(
            "UPDATE credit_account SET available_amount_picos={} WHERE user_id={user}",
            i64::MIN
        ))
        .await
        .unwrap();
    assert!(
        save(database, user, None, top_up(100), chrono_tz::UTC, NOW)
            .await
            .is_err()
    );
    for table in [
        "credit_replenishment_plan",
        "credit_replenishment_plan_version",
        "credit_replenishment_cycle",
        "credit_transaction",
    ] {
        assert_eq!(count(database, table), "0", "{table}");
    }
    assert_eq!(
        UserRepository::get(database, user)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        i64::MIN
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_top_up_overflow_rolls_back_plan_cycle_and_ledger() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-replenishment-rollback.sqlite").await;
    assert_top_up_overflow_rolls_back_plan_cycle_and_ledger(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_top_up_overflow_rolls_back_plan_cycle_and_ledger() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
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
    let database =
        TestDatabase::new_sqlite_source16_default("user-replenishment-legacy-zero.sqlite").await;
    assert_legacy_zero_cycle_remains_a_dedup_receipt(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_legacy_zero_cycle_blocks_new_same_period_top_up() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_legacy_zero_cycle_remains_a_dedup_receipt(&database).await;
}

async fn assert_future_plan_edit_is_not_used_by_current_enable(database: &TestDatabase) {
    // No future rules remain: save changes current immediately, preserving the
    // processed key and due boundary without granting on save or same-period restore.
    let user = native_owner(database, "erin", NOW).await;
    let initial = save(database, user, None, fixed(100, 100), chrono_tz::UTC, NOW)
        .await
        .unwrap();
    let edited = save(
        database,
        user,
        Some(0),
        top_up(200),
        chrono_tz::UTC,
        NOW + 1,
    )
    .await
    .unwrap();
    assert!(edited.cycle.is_none());
    assert_eq!(edited.granted_amount_picos, 0);
    assert_ne!(edited.snapshot.version.id(), initial.snapshot.version.id());
    assert_eq!(
        edited.snapshot.plan.next_scheduled_at(),
        initial.snapshot.plan.next_scheduled_at()
    );
    set_user(database, user, 0, false, NOW + 2).await.unwrap();
    set_user(database, user, 1, true, NOW + 3).await.unwrap();
    assert_eq!(
        UserRepository::get(database, user)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        100_000_000
    );
    let grant = NativePlans::execute_due(
        database,
        user,
        chrono_tz::UTC,
        initial.snapshot.plan.next_scheduled_at().unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(grant.mutation.granted_amount_picos, 100_000_000);
    assert_eq!(
        grant.mutation.cycle.unwrap().plan_version_id(),
        edited.snapshot.version.id()
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_future_plan_edit_does_not_change_current_enable_terms() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-replenishment-future-version.sqlite").await;
    assert_future_plan_edit_is_not_used_by_current_enable(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_future_plan_edit_does_not_change_current_enable_terms() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_future_plan_edit_is_not_used_by_current_enable(&database).await;
}

async fn assert_failed_user_reenable_rolls_back_status_and_money(database: &TestDatabase) {
    let user = native_owner(database, "flora", NOW).await;
    let initial = save(database, user, None, top_up(100), chrono_tz::UTC, NOW)
        .await
        .unwrap();
    set_user(database, user, 0, false, NOW + 1).await.unwrap();
    database
        .execute_batch(format!(
            "UPDATE credit_account SET available_amount_picos={} WHERE user_id={user}",
            i64::MIN
        ))
        .await
        .unwrap();
    let before = UserRepository::get(database, user).await.unwrap();
    let plan_before = NativePlans::get(database, user).await.unwrap().unwrap();
    assert!(
        set_user(
            database,
            user,
            1,
            true,
            initial.snapshot.plan.next_scheduled_at().unwrap()
        )
        .await
        .is_err()
    );
    assert_eq!(UserRepository::get(database, user).await.unwrap(), before);
    assert_eq!(
        NativePlans::get(database, user).await.unwrap().unwrap(),
        plan_before
    );
    assert_eq!(count(database, "credit_replenishment_cycle"), "1");
    assert_eq!(count(database, "credit_transaction"), "1");
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_failed_user_reenable_rolls_back_status_and_money() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-replenishment-reenable-rollback.sqlite")
            .await;
    assert_failed_user_reenable_rolls_back_status_and_money(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_failed_user_reenable_rolls_back_status_and_money() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_failed_user_reenable_rolls_back_status_and_money(&database).await;
}

async fn assert_plan_can_be_enabled_for_disabled_user_without_grant(database: &TestDatabase) {
    let user = native_owner(database, "george", NOW).await;
    set_user(database, user, 0, false, NOW + 1).await.unwrap();
    let saved = save(database, user, None, top_up(100), chrono_tz::UTC, NOW + 2)
        .await
        .unwrap();
    assert!(saved.snapshot.plan.enabled());
    assert!(saved.cycle.is_none());
    assert!(saved.snapshot.plan.next_scheduled_at().is_none());
    assert_eq!(count(database, "credit_replenishment_cycle"), "0");
    set_user(database, user, 1, true, NOW + 3).await.unwrap();
    assert_eq!(count(database, "credit_replenishment_cycle"), "1");
    assert_eq!(
        UserRepository::get(database, user)
            .await
            .unwrap()
            .wallet
            .amounts()
            .available(),
        100_000_000
    );
    assert_eq!(
        NativePlans::get(database, user)
            .await
            .unwrap()
            .unwrap()
            .plan
            .revision(),
        0
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_plan_can_be_enabled_for_disabled_user_without_grant() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-replenishment-disabled-first.sqlite").await;
    assert_plan_can_be_enabled_for_disabled_user_without_grant(&database).await;
}

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_plan_can_be_enabled_for_disabled_user_without_grant() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_plan_can_be_enabled_for_disabled_user_without_grant(&database).await;
}
