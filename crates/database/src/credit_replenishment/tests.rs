use std::sync::Arc;

use chrono::TimeZone;
use uuid::Uuid;

use super::*;
use {
    crate::{
        TestDatabase,
        api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable},
        credit_account::{CreditAccountRepository, ManagerAdjustmentInput},
    },
    cyder_domain::credit::{AccountCurrency, ManagerAmountMicros},
    cyder_domain::enums::Action,
};

fn key_payload() -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: "credit-plan-repository".to_string(),
        description: None,
        default_action: Some(Action::Allow),
        is_enabled: Some(true),
        expires_at: None,
        rate_limit_rpm: None,
        max_concurrent_requests: None,
        quota_daily_requests: None,
        quota_daily_tokens: None,
        quota_monthly_tokens: None,
        acl_rules: None,
        credit_account: CreateApiKeyCreditAccountPayload {
            currency_code: AccountCurrency::Cny,
            opening_balance_micros: 0,
            replenishment_plan: RequiredNullable(None),
        },
    }
}

fn fixed() -> CreditReplenishmentPlanPayload {
    CreditReplenishmentPlanPayload {
        mode: CreditReplenishmentMode::FixedGrant,
        interval: CreditReplenishmentInterval::Daily,
        grant_amount_micros: Some(10),
        cap_amount_micros: Some(30),
        target_amount_micros: None,
    }
}

#[tokio::test]
async fn sqlite_plan_replace_disable_and_revision_contract_is_versioned() {
    let database =
        TestDatabase::new_sqlite_source16_default("r76-credit-plan-repository.sqlite").await;
    let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(),
    )
    .await
    .unwrap();
    let account_id = created.detail.credit_account.id;
    // Migrate the retained Key/account before invoking the current User-owned
    // plan commands. The account ID and all financial/version assertions stay.
    drop(
        crate::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
            AccountCurrency::Cny,
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    let now = chrono::Utc::now().timestamp_millis();

    use crate::credit_replenishment::v2::{
        PlanRepositoryErrorV2, PlanRepositoryV2 as Plans, PlanSaveV2, PlanToggleV2,
    };
    use cyder_domain::credit::v2::{CreditErrorV2, CreditPlanInputV2};
    let user_id = crate::api_key::ApiKeyRepository::get_by_id(&database, created.detail.id)
        .await
        .unwrap()
        .user_id;
    assert_ne!(
        user_id, account_id,
        "the migrated plan must resolve real User ownership"
    );
    let rules = CreditPlanInputV2 {
        mode: CreditReplenishmentMode::FixedGrant,
        interval: CreditReplenishmentInterval::Daily,
        grant_amount_micros: Some(10),
        cap_amount_micros: Some(30),
        target_amount_micros: None,
    }
    .validate(chrono_tz::Asia::Shanghai)
    .unwrap();
    let first = Plans::save(
        &database,
        PlanSaveV2 {
            user_id,
            expected_revision: None,
            initial_enabled: Some(true),
            rules: rules.clone(),
            now,
        },
    )
    .await
    .unwrap();
    assert_eq!(first.snapshot.plan.revision(), 0);
    assert_eq!(first.snapshot.version.user_id(), user_id);
    assert!(first.snapshot.plan.enabled());
    assert_eq!(first.granted_amount_picos, 10_000_000);
    assert!(matches!(
        Plans::save(
            &database,
            PlanSaveV2 {
                user_id,
                expected_revision: Some(1),
                initial_enabled: None,
                rules,
                now: now + 1
            }
        )
        .await,
        Err(PlanRepositoryErrorV2::Domain(CreditErrorV2::Conflict))
    ));
    let disabled = Plans::set_enabled(
        &database,
        PlanToggleV2 {
            user_id,
            expected_revision: 0,
            enabled: false,
            server_timezone: chrono_tz::Asia::Shanghai,
            now: now + 2,
        },
    )
    .await
    .unwrap();
    assert_eq!(disabled.snapshot.plan.revision(), 1);
    assert!(!disabled.snapshot.plan.enabled());
    assert_eq!(disabled.snapshot.version, first.snapshot.version);
    let top_up = CreditPlanInputV2 {
        mode: CreditReplenishmentMode::TopUpTo,
        interval: CreditReplenishmentInterval::Monthly,
        grant_amount_micros: None,
        cap_amount_micros: None,
        target_amount_micros: Some(50),
    }
    .validate(chrono_tz::Asia::Shanghai)
    .unwrap();
    let edited = Plans::save(
        &database,
        PlanSaveV2 {
            user_id,
            expected_revision: Some(1),
            initial_enabled: None,
            rules: top_up,
            now: now + 3,
        },
    )
    .await
    .unwrap();
    assert_eq!(edited.snapshot.plan.revision(), 2);
    assert!(
        !edited.snapshot.plan.enabled(),
        "saving preserves an independently disabled switch"
    );
    assert_ne!(edited.snapshot.version.id(), first.snapshot.version.id());
    assert!(edited.cycle.is_none());
    let enabled = Plans::set_enabled(
        &database,
        PlanToggleV2 {
            user_id,
            expected_revision: 2,
            enabled: true,
            server_timezone: chrono_tz::Asia::Shanghai,
            now: now + 4,
        },
    )
    .await
    .unwrap();
    assert_eq!(enabled.snapshot.plan.revision(), 3);
    assert!(enabled.snapshot.plan.enabled());
    assert_eq!(enabled.snapshot.version, edited.snapshot.version);
    assert!(
        enabled.cycle.is_none(),
        "interval editing already skipped the new current period"
    );
    let disabled = Plans::set_enabled(
        &database,
        PlanToggleV2 {
            user_id,
            expected_revision: 3,
            enabled: false,
            server_timezone: chrono_tz::Asia::Shanghai,
            now: now + 5,
        },
    )
    .await
    .unwrap();
    let read = Plans::get(&database, user_id).await.unwrap().unwrap();
    assert_eq!(read, disabled.snapshot);
    assert_eq!(read.plan.revision(), 4);
    assert!(!read.plan.enabled());
    assert_eq!(read.plan.next_scheduled_at(), None);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_source_account_close_disables_its_retained_plan() {
    // Account closing belongs to the frozen pre-User source schema. Current
    // User-owned plan disable is covered above without calling that old API.
    let database =
        TestDatabase::new_sqlite_source16_default("source-credit-plan-close.sqlite").await;
    let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(),
    )
    .await
    .unwrap();
    let account_id = created.detail.credit_account.id;
    let now = chrono::Utc::now().timestamp_millis();
    let plan = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        0,
        fixed(),
        chrono_tz::UTC,
        now,
    )
    .await
    .unwrap();
    assert_eq!(plan.revision, 1);
    CreditAccountRepository::close(database.runtime().as_ref(), account_id, now + 1)
        .await
        .unwrap();
    let closed =
        CreditReplenishmentRepository::load_by_account(database.runtime().as_ref(), account_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(closed.revision, 2);
    assert_eq!(closed.latest_version.version_no, 1);
    assert!(!closed.enabled);
    assert_eq!(closed.next_scheduled_at, None);
}

#[tokio::test]
async fn sqlite_five_missed_cycles_are_atomic_capped_and_zero_grants_keep_receipts() {
    let database =
        TestDatabase::new_sqlite_source16_default("r76-credit-plan-catch-up.sqlite").await;
    let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(),
    )
    .await
    .unwrap();
    let account_id = created.detail.credit_account.id;
    let created_at = Utc
        .with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let due_at = Utc
        .with_ymd_and_hms(2030, 8, 25, 0, 0, 0)
        .unwrap()
        .timestamp_millis();
    let plan = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        0,
        fixed(),
        chrono_tz::UTC,
        created_at,
    )
    .await
    .unwrap();

    let mut grants = Vec::new();
    let mut transactions = Vec::new();
    for expected_day in 21..=25 {
        let outcome = CreditReplenishmentRepository::execute_due_cycle(
            database.runtime().as_ref(),
            plan.id,
            due_at,
        )
        .await
        .unwrap();
        let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } = outcome else {
            panic!("missed cycle should be applied")
        };
        assert_eq!(
            cycle.local_cycle_key,
            format!("DAILY:2030-08-{expected_day}")
        );
        assert_eq!(cycle.timezone, "UTC");
        assert_eq!(
            cycle
                .balance_before_picos
                .checked_add(cycle.granted_amount_picos)
                .unwrap(),
            cycle.balance_after_picos
        );
        grants.push(cycle.granted_amount_picos);
        transactions.push(cycle.credit_transaction_id);
    }
    assert_eq!(grants, vec![10_000_000, 10_000_000, 10_000_000, 0, 0]);
    assert_eq!(transactions.iter().filter(|id| id.is_some()).count(), 3);
    assert!(matches!(
        CreditReplenishmentRepository::execute_due_cycle(
            database.runtime().as_ref(),
            plan.id,
            due_at,
        )
        .await
        .unwrap(),
        ExecuteCreditReplenishmentCycleOutcome::NotDue { .. }
    ));
    let account = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.projection.available_amount_picos, 30_000_000);
    assert_eq!(account.projection.revision, 3);
}

#[tokio::test]
async fn sqlite_top_up_repairs_negative_balance_without_deducting_above_target() {
    let database = TestDatabase::new_sqlite_source16_default("r76-credit-plan-top-up.sqlite").await;
    let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(),
    )
    .await
    .unwrap();
    let account_id = created.detail.credit_account.id;
    let now_ms = Utc::now().timestamp_millis();
    CreditAccountRepository::adjust(
        database.runtime().as_ref(),
        ManagerAdjustmentInput {
            account_id,
            operation_id: Uuid::from_u128(1),
            operation: cyder_domain::credit::CreditAdjustmentOperation::Deduct,
            amount: ManagerAmountMicros::try_new(10).unwrap(),
            reason: "create negative balance".to_string(),
            created_at: now_ms + 1,
        },
    )
    .await
    .unwrap();
    let plan = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        0,
        CreditReplenishmentPlanPayload {
            mode: CreditReplenishmentMode::TopUpTo,
            interval: CreditReplenishmentInterval::Daily,
            grant_amount_micros: None,
            cap_amount_micros: None,
            target_amount_micros: Some(25),
        },
        chrono_tz::UTC,
        now_ms + 2,
    )
    .await
    .unwrap();
    let due_at = plan.next_scheduled_at.unwrap();
    let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
        CreditReplenishmentRepository::execute_due_cycle(
            database.runtime().as_ref(),
            plan.id,
            due_at,
        )
        .await
        .unwrap()
    else {
        panic!("top-up cycle should apply")
    };
    assert_eq!(cycle.balance_before_picos, -10_000_000);
    assert_eq!(cycle.granted_amount_picos, 35_000_000);
    assert_eq!(cycle.balance_after_picos, 25_000_000);

    let next_due =
        CreditReplenishmentRepository::load_by_account(database.runtime().as_ref(), account_id)
            .await
            .unwrap()
            .unwrap()
            .next_scheduled_at
            .unwrap();
    let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
        CreditReplenishmentRepository::execute_due_cycle(
            database.runtime().as_ref(),
            plan.id,
            next_due,
        )
        .await
        .unwrap()
    else {
        panic!("no-op top-up cycle should still form a receipt")
    };
    assert_eq!(cycle.granted_amount_picos, 0);
    assert_eq!(cycle.balance_before_picos, 25_000_000);
    assert_eq!(cycle.balance_after_picos, 25_000_000);
    assert!(cycle.credit_transaction_id.is_none());
}

#[tokio::test]
async fn sqlite_cycle_failpoint_rolls_back_and_two_workers_form_one_due_receipt() {
    let database =
        TestDatabase::new_sqlite_source16_default("r76-credit-plan-concurrent.sqlite").await;
    let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(),
    )
    .await
    .unwrap();
    let account_id = created.detail.credit_account.id;
    let plan = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        0,
        fixed(),
        chrono_tz::UTC,
        Utc.with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
            .unwrap()
            .timestamp_millis(),
    )
    .await
    .unwrap();
    let due_at = plan.next_scheduled_at.unwrap();
    assert!(matches!(
        CreditReplenishmentRepository::execute_due_cycle_with_failpoint(
            database.runtime().as_ref(),
            plan.id,
            due_at,
            CreditReplenishmentFailpoint::AfterCycleInsert,
        )
        .await,
        Err(CreditReplenishmentRepositoryError::InjectedFailure)
    ));
    let unchanged = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unchanged.projection.revision, 0);

    let runtime = database.runtime();
    let left = tokio::spawn({
        let runtime = Arc::clone(&runtime);
        async move { CreditReplenishmentRepository::execute_due_cycle(&runtime, plan.id, due_at).await }
    });
    let right = tokio::spawn({
        let runtime = Arc::clone(&runtime);
        async move { CreditReplenishmentRepository::execute_due_cycle(&runtime, plan.id, due_at).await }
    });
    let outcomes = [left.await.unwrap().unwrap(), right.await.unwrap().unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                ExecuteCreditReplenishmentCycleOutcome::Applied { .. }
            ))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(
                outcome,
                ExecuteCreditReplenishmentCycleOutcome::NotDue { .. }
            ))
            .count(),
        1
    );
}

#[tokio::test]
async fn sqlite_timezone_change_waits_for_old_missed_cycles_then_versions_future_boundary() {
    let database =
        TestDatabase::new_sqlite_source16_default("r76-credit-plan-timezone.sqlite").await;
    let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(),
    )
    .await
    .unwrap();
    let account_id = created.detail.credit_account.id;
    let created_at = Utc
        .with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let catch_up_at = Utc
        .with_ymd_and_hms(2030, 8, 21, 0, 0, 0)
        .unwrap()
        .timestamp_millis();
    let plan = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        0,
        fixed(),
        chrono_tz::UTC,
        created_at,
    )
    .await
    .unwrap();
    assert_eq!(
        CreditReplenishmentRepository::version_server_timezone(
            database.runtime().as_ref(),
            plan.id,
            chrono_tz::Asia::Shanghai,
            catch_up_at,
        )
        .await
        .unwrap(),
        VersionServerTimezoneOutcome::Due
    );
    let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
        CreditReplenishmentRepository::execute_due_cycle(
            database.runtime().as_ref(),
            plan.id,
            catch_up_at,
        )
        .await
        .unwrap()
    else {
        panic!("old UTC cycle should catch up")
    };
    assert_eq!(cycle.timezone, "UTC");
    let transitioned = CreditReplenishmentRepository::version_server_timezone(
        database.runtime().as_ref(),
        plan.id,
        chrono_tz::Asia::Shanghai,
        catch_up_at,
    )
    .await
    .unwrap();
    let VersionServerTimezoneOutcome::Appended(transitioned) = transitioned else {
        panic!("future timezone version should append")
    };
    assert_eq!(transitioned.revision, 2);
    assert_eq!(transitioned.latest_version.version_no, 2);
    assert_eq!(transitioned.latest_version.timezone, "Asia/Shanghai");
    assert!(transitioned.latest_version.effective_from > catch_up_at);
    assert_eq!(
        transitioned.next_scheduled_at,
        Some(transitioned.latest_version.effective_from)
    );
}

#[tokio::test]
async fn sqlite_plan_update_preserves_due_old_version_and_applies_new_terms_only_in_future() {
    let database =
        TestDatabase::new_sqlite_source16_default("r76-credit-plan-update-boundary.sqlite").await;
    let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(),
    )
    .await
    .unwrap();
    let account_id = created.detail.credit_account.id;
    let created_at = Utc
        .with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let update_at = Utc
        .with_ymd_and_hms(2030, 8, 22, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let first = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        0,
        fixed(),
        chrono_tz::UTC,
        created_at,
    )
    .await
    .unwrap();
    let updated = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        1,
        CreditReplenishmentPlanPayload {
            mode: CreditReplenishmentMode::TopUpTo,
            interval: CreditReplenishmentInterval::Daily,
            grant_amount_micros: None,
            cap_amount_micros: None,
            target_amount_micros: Some(50),
        },
        chrono_tz::UTC,
        update_at,
    )
    .await
    .unwrap();
    assert_eq!(updated.next_scheduled_at, first.next_scheduled_at);
    assert_eq!(updated.latest_version.version_no, 2);
    assert_eq!(
        updated.latest_version.effective_from,
        Utc.with_ymd_and_hms(2030, 8, 23, 0, 0, 0)
            .unwrap()
            .timestamp_millis()
    );

    for day in 21..=22 {
        let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
            CreditReplenishmentRepository::execute_due_cycle(
                database.runtime().as_ref(),
                first.id,
                update_at,
            )
            .await
            .unwrap()
        else {
            panic!("old cycle should catch up")
        };
        assert_eq!(cycle.plan_version_no, 1);
        assert_eq!(cycle.local_cycle_key, format!("DAILY:2030-08-{day}"));
        assert_eq!(cycle.granted_amount_picos, 10_000_000);
    }
    let future_at = updated.latest_version.effective_from;
    let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
        CreditReplenishmentRepository::execute_due_cycle(
            database.runtime().as_ref(),
            first.id,
            future_at,
        )
        .await
        .unwrap()
    else {
        panic!("new plan version should apply at its future boundary")
    };
    assert_eq!(cycle.plan_version_no, 2);
    assert_eq!(cycle.granted_amount_picos, 30_000_000);
    assert_eq!(cycle.balance_after_picos, 50_000_000);
}

#[tokio::test]
async fn sqlite_due_plan_scan_uses_full_keyset_when_timestamps_match() {
    let database = TestDatabase::new_sqlite_source16_default("r76-credit-plan-keyset.sqlite").await;
    let created_at = Utc
        .with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let mut due_at = None;
    for ordinal in 1..=3 {
        let mut payload = key_payload();
        payload.name = format!("credit-plan-keyset-{ordinal}");
        let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
            database.runtime().as_ref(),
            &payload,
        )
        .await
        .unwrap();
        let plan = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            created.detail.credit_account.id,
            0,
            fixed(),
            chrono_tz::UTC,
            created_at,
        )
        .await
        .unwrap();
        due_at = Some(plan.next_scheduled_at.unwrap());
    }
    let due_at = due_at.unwrap();
    let first =
        CreditReplenishmentRepository::list_due(database.runtime().as_ref(), due_at, None, 2)
            .await
            .unwrap();
    assert_eq!(first.len(), 2);
    assert!(first.iter().all(|plan| plan.next_scheduled_at == due_at));
    assert!(first.windows(2).all(|pair| pair[0].id < pair[1].id));
    let last = first.last().unwrap();
    let second = CreditReplenishmentRepository::list_due(
        database.runtime().as_ref(),
        due_at,
        Some(CreditReplenishmentDueCursor {
            next_scheduled_at: last.next_scheduled_at,
            id: last.id,
        }),
        2,
    )
    .await
    .unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].next_scheduled_at, due_at);
    assert!(second[0].id > last.id);
    assert!(matches!(
        CreditReplenishmentRepository::list_due(database.runtime().as_ref(), due_at, None, 101,)
            .await,
        Err(CreditReplenishmentRepositoryError::Validation(_))
    ));
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres17_replenishment_cycle_matches_sqlite_atomic_contract() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PostgreSQL 17 test database");
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, "cyder_schema_test", "postgres");
    let database = TestDatabase::new_postgres_source16(&database_url).await;
    let created = crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(),
    )
    .await
    .unwrap();
    let plan = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        created.detail.credit_account.id,
        0,
        fixed(),
        chrono_tz::UTC,
        Utc.with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
            .unwrap()
            .timestamp_millis(),
    )
    .await
    .unwrap();
    let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
        CreditReplenishmentRepository::execute_due_cycle(
            database.runtime().as_ref(),
            plan.id,
            plan.next_scheduled_at.unwrap(),
        )
        .await
        .unwrap()
    else {
        panic!("PostgreSQL due cycle should apply")
    };
    assert_eq!(cycle.granted_amount_picos, 10_000_000);
    assert!(cycle.credit_transaction_id.is_some());
}
