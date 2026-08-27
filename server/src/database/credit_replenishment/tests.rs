use std::sync::Arc;

use chrono::TimeZone;
use uuid::Uuid;

use super::*;
use crate::{
    database::{
        TestDatabase,
        api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable},
        credit_account::{CreditAccountRepository, ManagerAdjustmentInput},
    },
    domain::credit::{AccountCurrency, ManagerAmountMicros},
    schema::enum_def::Action,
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
    let database = TestDatabase::new_sqlite_default("r76-credit-plan-repository.sqlite").await;
    let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(),
    )
    .await
    .unwrap();
    let account_id = created.detail.credit_account.id;

    let first = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        0,
        fixed(),
        chrono_tz::Asia::Shanghai,
        1_777_000_000_000,
    )
    .await
    .unwrap();
    assert_eq!(first.revision, 1);
    assert_eq!(first.current_version.version, 1);
    assert!(first.enabled);
    assert!(matches!(
        CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            account_id,
            0,
            fixed(),
            chrono_tz::Asia::Shanghai,
            1_777_000_000_001,
        )
        .await,
        Err(CreditReplenishmentRepositoryError::RevisionConflict {
            expected: 0,
            actual: 1
        })
    ));

    let disabled = CreditReplenishmentRepository::disable(
        database.runtime().as_ref(),
        account_id,
        1,
        1_777_000_000_002,
    )
    .await
    .unwrap();
    assert_eq!(disabled.revision, 2);
    assert!(!disabled.enabled);
    assert_eq!(disabled.current_version.version, 1);

    let top_up = CreditReplenishmentPlanPayload {
        mode: CreditReplenishmentMode::TopUpTo,
        interval: CreditReplenishmentInterval::Monthly,
        grant_amount_micros: None,
        cap_amount_micros: None,
        target_amount_micros: Some(50),
    };
    let reenabled = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        2,
        top_up,
        chrono_tz::UTC,
        1_777_000_000_003,
    )
    .await
    .unwrap();
    assert_eq!(reenabled.revision, 3);
    assert_eq!(reenabled.current_version.version, 2);
    assert!(reenabled.enabled);
}

#[tokio::test]
async fn sqlite_five_missed_cycles_are_atomic_capped_and_zero_grants_keep_receipts() {
    let database = TestDatabase::new_sqlite_default("r76-credit-plan-catch-up.sqlite").await;
    let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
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
    let database = TestDatabase::new_sqlite_default("r76-credit-plan-top-up.sqlite").await;
    let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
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
            operation: crate::domain::credit::CreditAdjustmentOperation::Deduct,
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
    let database = TestDatabase::new_sqlite_default("r76-credit-plan-concurrent.sqlite").await;
    let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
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
    let database = TestDatabase::new_sqlite_default("r76-credit-plan-timezone.sqlite").await;
    let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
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
    assert_eq!(transitioned.current_version.version, 2);
    assert_eq!(transitioned.current_version.timezone, "Asia/Shanghai");
    assert!(transitioned.current_version.effective_from > catch_up_at);
    assert_eq!(
        transitioned.next_scheduled_at,
        Some(transitioned.current_version.effective_from)
    );
}

#[tokio::test]
async fn sqlite_plan_update_preserves_due_old_version_and_applies_new_terms_only_in_future() {
    let database = TestDatabase::new_sqlite_default("r76-credit-plan-update-boundary.sqlite").await;
    let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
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
    assert_eq!(updated.current_version.version, 2);
    assert_eq!(
        updated.current_version.effective_from,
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
        assert_eq!(cycle.plan_version, 1);
        assert_eq!(cycle.local_cycle_key, format!("DAILY:2030-08-{day}"));
        assert_eq!(cycle.granted_amount_picos, 10_000_000);
    }
    let future_at = updated.current_version.effective_from;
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
    assert_eq!(cycle.plan_version, 2);
    assert_eq!(cycle.granted_amount_picos, 30_000_000);
    assert_eq!(cycle.balance_after_picos, 50_000_000);
}

#[tokio::test]
async fn sqlite_due_plan_scan_is_stable_keyset_bounded_to_one_hundred() {
    let database = TestDatabase::new_sqlite_default("r76-credit-plan-keyset.sqlite").await;
    let mut sql = String::new();
    for ordinal in 1_i64..=101 {
        let api_key_id = 10_000 + ordinal;
        let account_id = 20_000 + ordinal;
        let plan_id = 30_000 + ordinal;
        let version_id = 40_000 + ordinal;
        sql.push_str(&format!(
            "INSERT INTO api_key (
                    id, api_key_hash, key_prefix, key_last4, name, default_action,
                    is_enabled, created_at, updated_at
                 ) VALUES (
                    {api_key_id}, 'due-hash-{ordinal}', 'cyde', 'last',
                    'due-key-{ordinal}', 'ALLOW', TRUE, 1, 1
                 );
                 INSERT INTO credit_account (
                    id, api_key_id, currency, status, revision, created_at, updated_at
                 ) VALUES ({account_id}, {api_key_id}, 'CNY', 'OPEN', 0, 1, 1);
                 INSERT INTO credit_replenishment_plan (
                    id, credit_account_id, revision, enabled, next_scheduled_at,
                    created_at, updated_at
                 ) VALUES ({plan_id}, {account_id}, 1, TRUE, 100, 1, 1);
                 INSERT INTO credit_replenishment_plan_version (
                    id, plan_id, version, mode, amount_picos, cap_amount_picos,
                    interval_kind, timezone, effective_from, created_at
                 ) VALUES (
                    {version_id}, {plan_id}, 1, 'FIXED_GRANT', 1, 1,
                    'DAILY', 'UTC', 1, 1
                 );"
        ));
    }
    database.execute_unbounded_fixture_batch(sql).await;

    let started = std::time::Instant::now();
    let first =
        CreditReplenishmentRepository::list_due(database.runtime().as_ref(), 100, None, 100)
            .await
            .unwrap();
    assert_eq!(first.len(), 100);
    assert!(first.windows(2).all(|pair| pair[0].id < pair[1].id));
    eprintln!(
        "R7.6 performance: fixture=100 missed replenishment cycles scan; elapsed_ms={}; query_count={}; peak_rss_kib={}",
        started.elapsed().as_millis(),
        CREDIT_REPLENISHMENT_DUE_SCAN_QUERY_COUNT,
        crate::database::test_support::process_peak_resident_kib().unwrap_or(0),
    );
    let second = CreditReplenishmentRepository::list_due(
        database.runtime().as_ref(),
        100,
        Some(first.last().unwrap().id),
        100,
    )
    .await
    .unwrap();
    assert_eq!(second.len(), 1);
    assert!(second[0].id > first.last().unwrap().id);
    assert!(matches!(
        CreditReplenishmentRepository::list_due(database.runtime().as_ref(), 100, None, 101,).await,
        Err(CreditReplenishmentRepositoryError::Validation(_))
    ));
}

#[tokio::test]
#[ignore = "requires dedicated PostgreSQL 17 database; executed by Task 21"]
async fn postgres17_replenishment_cycle_matches_sqlite_atomic_contract() {
    let database_url = std::env::var("CYDER_R76_POSTGRES_MIGRATION_TEST_URL").expect(
        "CYDER_R76_POSTGRES_MIGRATION_TEST_URL must target the dedicated PG17 test database",
    );
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_r76_migration_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    let created = crate::database::api_key::ApiKeyRepository::create_test_aggregate(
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
