use std::{
    future::pending,
    sync::{
        Mutex,
        atomic::{AtomicI64, Ordering},
    },
};

use chrono::TimeZone;
use tokio::sync::{Notify, Semaphore};

use super::*;
use crate::service::lifecycle::{TaskFailureCategory, TaskId, TaskState, TaskSupervisor};
use {
    cyder_database::{
        TestDatabase,
        api_key::{
            CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable,
            UpdateApiKeyMetadataPayload,
        },
        credit_account::CreditAccountRepository,
        credit_replenishment::CreditReplenishmentRepository,
    },
    cyder_domain::credit::{AccountCurrency, CreditReplenishmentPlanPayload},
    cyder_domain::enums::{Action, CreditReplenishmentInterval, CreditReplenishmentMode},
};

fn key_payload(name: &str) -> CreateApiKeyPayload {
    CreateApiKeyPayload {
        name: name.to_string(),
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

fn fixed_plan() -> CreditReplenishmentPlanPayload {
    CreditReplenishmentPlanPayload {
        mode: CreditReplenishmentMode::FixedGrant,
        interval: CreditReplenishmentInterval::Daily,
        grant_amount_micros: Some(10),
        cap_amount_micros: Some(30),
        target_amount_micros: None,
    }
}

async fn create_plan(database: &TestDatabase, name: &str, created_at: i64) -> (i64, i64, i64) {
    let key = cyder_database::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &key_payload(name),
    )
    .await
    .unwrap();
    let account_id = key.detail.credit_account.id;
    let plan = CreditReplenishmentRepository::replace(
        database.runtime().as_ref(),
        account_id,
        0,
        fixed_plan(),
        chrono_tz::UTC,
        created_at,
    )
    .await
    .unwrap();
    (key.detail.id, account_id, plan.id)
}

#[tokio::test]
async fn tick_catches_up_oldest_first_restarts_idempotently_and_disabled_key_continues() {
    let database = TestDatabase::new_sqlite_default("r76-credit-worker-catch-up.sqlite").await;
    let created_at = Utc
        .with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let due_at = Utc
        .with_ymd_and_hms(2030, 8, 25, 0, 0, 0)
        .unwrap()
        .timestamp_millis();
    let (api_key_id, account_id, _) = create_plan(&database, "worker-catch-up", created_at).await;
    cyder_database::api_key::ApiKeyRepository::update_metadata(
        database.runtime().as_ref(),
        api_key_id,
        &UpdateApiKeyMetadataPayload {
            expected_revision: 0,
            is_enabled: Some(false),
            ..Default::default()
        },
    )
    .await
    .expect("disabled API key version should append");
    let credit_runtime = Arc::new(CreditRuntimeService::new(
        database.runtime(),
        Arc::new(MemoryCreditRuntimeStore::default()),
    ));
    let service = CreditReplenishmentService::new_with_credit_runtime(
        database.runtime(),
        chrono_tz::UTC,
        Arc::clone(&credit_runtime),
    );
    let report = service.tick(due_at).await.unwrap();
    assert_eq!(report.due_plan_count, 1);
    assert_eq!(report.cycle_count, 5);
    assert_eq!(report.grant_transaction_count, 3);
    assert_eq!(report.zero_grant_cycle_count, 2);
    assert_eq!(report.failed_plan_count, 0);
    assert_eq!(report.backlogged_plan_count, 0);
    let account = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(account.projection.available_amount_picos, 30_000_000);
    assert_eq!(
        credit_runtime
            .snapshot(account_id)
            .await
            .unwrap()
            .unwrap()
            .facts
            .available_amount_picos,
        30_000_000
    );

    let restarted = CreditReplenishmentService::new(database.runtime(), chrono_tz::UTC);
    let replay = restarted.tick(due_at).await.unwrap();
    assert_eq!(replay.cycle_count, 0);
    assert_eq!(replay.grant_transaction_count, 0);
    assert_eq!(
        CreditAccountRepository::load(database.runtime().as_ref(), account_id)
            .await
            .unwrap()
            .unwrap()
            .projection,
        account.projection
    );
}

#[tokio::test]
async fn tick_limits_each_plan_to_thirty_two_receipts_and_closed_account_stops() {
    let database = TestDatabase::new_sqlite_default("r76-credit-worker-limit.sqlite").await;
    let created_at = Utc
        .with_ymd_and_hms(2030, 1, 1, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let due_at = Utc
        .with_ymd_and_hms(2030, 3, 20, 0, 0, 0)
        .unwrap()
        .timestamp_millis();
    let (api_key_id, _, _) = create_plan(&database, "worker-limit", created_at).await;
    let service = CreditReplenishmentService::new(database.runtime(), chrono_tz::UTC);
    let first = service.tick(due_at).await.unwrap();
    assert_eq!(first.cycle_count, CREDIT_REPLENISHMENT_CATCH_UP_LIMIT);
    assert_eq!(first.backlogged_plan_count, 1);
    let second = service.tick(due_at).await.unwrap();
    assert_eq!(second.cycle_count, CREDIT_REPLENISHMENT_CATCH_UP_LIMIT);
    cyder_database::api_key::ApiKeyVersionedWriter::delete_and_close_account(
        database.runtime().as_ref(),
        api_key_id,
        0,
        due_at.saturating_add(1),
    )
    .await
    .unwrap();
    let after_delete = service.tick(due_at).await.unwrap();
    assert_eq!(after_delete.cycle_count, 0);
}

struct TestClock(AtomicI64);

impl CreditReplenishmentWorkerClock for TestClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::Acquire)
    }
}

struct BlockingSleeper {
    durations: Mutex<Vec<Duration>>,
    entered: Notify,
}

struct ControllableSleeper {
    durations: Mutex<Vec<Duration>>,
    changed: Notify,
    releases: Semaphore,
}

impl ControllableSleeper {
    async fn wait_for_count(&self, expected: usize) {
        loop {
            let changed = self.changed.notified();
            if self
                .durations
                .lock()
                .expect("test sleeper mutex should not be poisoned")
                .len()
                >= expected
            {
                return;
            }
            changed.await;
        }
    }

    fn release(&self) {
        self.releases.add_permits(1);
    }
}

#[async_trait]
impl CreditReplenishmentWorkerSleeper for ControllableSleeper {
    async fn sleep(&self, duration: Duration) {
        self.durations
            .lock()
            .expect("test sleeper mutex should not be poisoned")
            .push(duration);
        self.changed.notify_waiters();
        self.releases.acquire().await.unwrap().forget();
    }
}

#[async_trait]
impl CreditReplenishmentWorkerSleeper for BlockingSleeper {
    async fn sleep(&self, duration: Duration) {
        self.durations
            .lock()
            .expect("test sleeper mutex should not be poisoned")
            .push(duration);
        self.entered.notify_one();
        pending::<()>().await;
    }
}

#[tokio::test]
async fn worker_runs_immediately_sleeps_sixty_seconds_and_shutdown_joins_without_long_sleep() {
    let database = TestDatabase::new_sqlite_default("r76-credit-worker-lifecycle.sqlite").await;
    let service = Arc::new(CreditReplenishmentService::new(
        database.runtime(),
        chrono_tz::Asia::Shanghai,
    ));
    let clock = Arc::new(TestClock(AtomicI64::new(1_800_000_000_000)));
    let sleeper = Arc::new(BlockingSleeper {
        durations: Mutex::new(Vec::new()),
        entered: Notify::new(),
    });
    let cancellation = CancellationToken::new();
    let worker = tokio::spawn(run_credit_replenishment_worker_with_clock(
        Arc::clone(&service),
        cancellation.clone(),
        clock,
        Arc::clone(&sleeper) as Arc<dyn CreditReplenishmentWorkerSleeper>,
        CREDIT_REPLENISHMENT_TICK_INTERVAL,
    ));
    sleeper.entered.notified().await;
    assert_eq!(
        *sleeper
            .durations
            .lock()
            .expect("test sleeper mutex should not be poisoned"),
        vec![Duration::from_secs(60)]
    );
    let running = service.health();
    assert!(running.running);
    assert_eq!(running.last_tick_at, Some(1_800_000_000_000));
    assert_eq!(running.last_success_at, Some(1_800_000_000_000));
    cancellation.cancel();
    worker.await.unwrap();
    assert!(!service.health().running);
}

#[tokio::test]
async fn supervised_worker_reports_tick_failure_then_recovery_without_changing_schedule() {
    let database = TestDatabase::new_sqlite_default("r92-credit-worker-supervision.sqlite").await;
    let service = Arc::new(CreditReplenishmentService::new(
        database.runtime(),
        chrono_tz::UTC,
    ));
    let clock = Arc::new(TestClock(AtomicI64::new(-1)));
    let sleeper = Arc::new(ControllableSleeper {
        durations: Mutex::new(Vec::new()),
        changed: Notify::new(),
        releases: Semaphore::new(0),
    });
    let cancellation = CancellationToken::new();
    let supervisor = TaskSupervisor::new();
    let reporter = supervisor
        .register(
            TaskId::CreditReplenishment,
            TaskId::CreditReplenishment.policy(),
            true,
        )
        .unwrap();
    assert!(reporter.entered_run_body());
    let worker = tokio::spawn(run_credit_replenishment_worker_inner(
        Arc::clone(&service),
        cancellation.clone(),
        clock.clone(),
        Arc::clone(&sleeper) as Arc<dyn CreditReplenishmentWorkerSleeper>,
        CREDIT_REPLENISHMENT_TICK_INTERVAL,
        Some(reporter),
    ));

    sleeper.wait_for_count(1).await;
    let failed = supervisor.snapshot().tasks[TaskId::CreditReplenishment.index()];
    assert_eq!(failed.state, TaskState::Degraded);
    assert_eq!(
        failed.failure_counts.get(TaskFailureCategory::TickFailed),
        1
    );
    clock.0.store(1_800_000_000_000, Ordering::Release);
    sleeper.release();
    sleeper.wait_for_count(2).await;
    let recovered = supervisor.snapshot().tasks[TaskId::CreditReplenishment.index()];
    assert_eq!(recovered.state, TaskState::Running);
    assert!(recovered.last_success_at.is_some());
    assert!(recovered.last_failure_at.is_some());
    assert_eq!(
        *sleeper
            .durations
            .lock()
            .expect("test sleeper mutex should not be poisoned"),
        vec![
            CREDIT_REPLENISHMENT_TICK_INTERVAL,
            CREDIT_REPLENISHMENT_TICK_INTERVAL
        ]
    );

    cancellation.cancel();
    worker.await.unwrap();
    assert!(!service.health().running);
}

#[tokio::test]
async fn supervised_worker_treats_partial_replenishment_report_as_failed_tick() {
    let database =
        TestDatabase::new_sqlite_default("r92-credit-worker-partial-failure.sqlite").await;
    let created_at = Utc
        .with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
        .unwrap()
        .timestamp_millis();
    let due_at = Utc
        .with_ymd_and_hms(2030, 8, 25, 0, 0, 0)
        .unwrap()
        .timestamp_millis();
    let (_, _, plan_id) = create_plan(&database, "worker-partial-failure", created_at).await;
    database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO credit_replenishment_plan_version \
             (id, plan_id, version_no, schema_version, mode, amount_picos, cap_amount_picos, interval_kind, timezone, effective_from, created_at) \
             SELECT id + 1, plan_id, version_no + 1, schema_version, mode, amount_picos, cap_amount_picos, interval_kind, \
                    'Invalid/Timezone', effective_from, created_at \
             FROM credit_replenishment_plan_version WHERE plan_id = {plan_id}"
        ))
        .await;

    let service = Arc::new(CreditReplenishmentService::new(
        database.runtime(),
        chrono_tz::UTC,
    ));
    let clock = Arc::new(TestClock(AtomicI64::new(due_at)));
    let sleeper = Arc::new(ControllableSleeper {
        durations: Mutex::new(Vec::new()),
        changed: Notify::new(),
        releases: Semaphore::new(0),
    });
    let cancellation = CancellationToken::new();
    let supervisor = TaskSupervisor::new();
    let reporter = supervisor
        .register(
            TaskId::CreditReplenishment,
            TaskId::CreditReplenishment.policy(),
            true,
        )
        .unwrap();
    assert!(reporter.entered_run_body());
    let worker = tokio::spawn(run_credit_replenishment_worker_inner(
        Arc::clone(&service),
        cancellation.clone(),
        clock,
        Arc::clone(&sleeper) as Arc<dyn CreditReplenishmentWorkerSleeper>,
        CREDIT_REPLENISHMENT_TICK_INTERVAL,
        Some(reporter),
    ));

    sleeper.wait_for_count(1).await;
    let health = service.health();
    assert!(health.last_failed_plan_count > 0);
    assert_eq!(health.last_error_code, Some("plan_execution_failed"));
    let task = supervisor.snapshot().tasks[TaskId::CreditReplenishment.index()];
    assert_eq!(task.state, TaskState::Degraded);
    assert!(task.last_success_at.is_none());
    assert!(task.last_failure_at.is_some());
    assert_eq!(task.failure_counts.get(TaskFailureCategory::TickFailed), 1);

    cancellation.cancel();
    worker.await.unwrap();
    assert!(!service.health().running);
}
