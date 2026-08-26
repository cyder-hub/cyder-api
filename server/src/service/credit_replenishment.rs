use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use chrono::Utc;
use chrono_tz::Tz;
use serde::Serialize;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::database::{
    credit_replenishment::{
        CreditReplenishmentRepository, CreditReplenishmentRepositoryError,
        ExecuteCreditReplenishmentCycleOutcome, VersionServerTimezoneOutcome,
    },
    runtime::DatabaseRuntime,
};
use crate::service::runtime::credit::{CreditRuntimeService, MemoryCreditRuntimeStore};

pub const CREDIT_REPLENISHMENT_TICK_INTERVAL: Duration = Duration::from_secs(60);
pub const CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT: usize = 100;
pub const CREDIT_REPLENISHMENT_CATCH_UP_LIMIT: usize = 32;
const MAX_EXISTING_CYCLE_ADVANCES_PER_PLAN: usize = 32;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct CreditReplenishmentWorkerHealth {
    pub running: bool,
    pub last_tick_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_error_code: Option<&'static str>,
    pub last_due_plan_count: usize,
    pub last_cycle_count: usize,
    pub last_grant_transaction_count: usize,
    pub last_zero_grant_cycle_count: usize,
    pub last_failed_plan_count: usize,
    pub last_backlogged_plan_count: usize,
    pub last_timezone_version_count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CreditReplenishmentTickReport {
    pub due_plan_count: usize,
    pub cycle_count: usize,
    pub grant_transaction_count: usize,
    pub zero_grant_cycle_count: usize,
    pub failed_plan_count: usize,
    pub backlogged_plan_count: usize,
    pub timezone_version_count: usize,
}

#[derive(Debug, Error)]
pub enum CreditReplenishmentServiceError {
    #[error("credit replenishment worker clock is invalid")]
    InvalidClock,
    #[error(transparent)]
    Repository(#[from] CreditReplenishmentRepositoryError),
}

pub struct CreditReplenishmentService {
    database: Arc<DatabaseRuntime>,
    server_timezone: Tz,
    due_cursor: Mutex<Option<i64>>,
    timezone_cursor: Mutex<Option<i64>>,
    health: Mutex<CreditReplenishmentWorkerHealth>,
    credit_runtime: Arc<CreditRuntimeService>,
}

impl CreditReplenishmentService {
    pub fn new(database: Arc<DatabaseRuntime>, server_timezone: Tz) -> Self {
        let credit_runtime = Arc::new(CreditRuntimeService::new(
            Arc::clone(&database),
            Arc::new(MemoryCreditRuntimeStore::default()),
        ));
        Self::new_with_credit_runtime(database, server_timezone, credit_runtime)
    }

    pub fn new_with_credit_runtime(
        database: Arc<DatabaseRuntime>,
        server_timezone: Tz,
        credit_runtime: Arc<CreditRuntimeService>,
    ) -> Self {
        Self {
            database,
            server_timezone,
            due_cursor: Mutex::new(None),
            timezone_cursor: Mutex::new(None),
            health: Mutex::new(CreditReplenishmentWorkerHealth::default()),
            credit_runtime,
        }
    }

    pub fn server_timezone(&self) -> Tz {
        self.server_timezone
    }

    pub fn health(&self) -> CreditReplenishmentWorkerHealth {
        self.health
            .lock()
            .expect("credit replenishment health mutex should not be poisoned")
            .clone()
    }

    fn set_running(&self, running: bool) {
        self.health
            .lock()
            .expect("credit replenishment health mutex should not be poisoned")
            .running = running;
    }

    fn record_list_failure(&self, now_ms: i64, error_code: &'static str) {
        let mut health = self
            .health
            .lock()
            .expect("credit replenishment health mutex should not be poisoned");
        health.last_tick_at = Some(now_ms);
        health.last_error_code = Some(error_code);
        health.last_due_plan_count = 0;
        health.last_cycle_count = 0;
        health.last_grant_transaction_count = 0;
        health.last_zero_grant_cycle_count = 0;
        health.last_failed_plan_count = 0;
        health.last_backlogged_plan_count = 0;
        health.last_timezone_version_count = 0;
    }

    fn record_report(&self, now_ms: i64, report: &CreditReplenishmentTickReport) {
        let mut health = self
            .health
            .lock()
            .expect("credit replenishment health mutex should not be poisoned");
        health.last_tick_at = Some(now_ms);
        health.last_due_plan_count = report.due_plan_count;
        health.last_cycle_count = report.cycle_count;
        health.last_grant_transaction_count = report.grant_transaction_count;
        health.last_zero_grant_cycle_count = report.zero_grant_cycle_count;
        health.last_failed_plan_count = report.failed_plan_count;
        health.last_backlogged_plan_count = report.backlogged_plan_count;
        health.last_timezone_version_count = report.timezone_version_count;
        if report.failed_plan_count == 0 {
            health.last_success_at = Some(now_ms);
            health.last_error_code = None;
        } else {
            health.last_error_code = Some("plan_execution_failed");
        }
    }

    async fn due_page(
        &self,
        now_ms: i64,
    ) -> Result<
        Vec<crate::database::credit_replenishment::DueCreditReplenishmentPlan>,
        CreditReplenishmentRepositoryError,
    > {
        let cursor = *self
            .due_cursor
            .lock()
            .expect("credit replenishment due cursor mutex should not be poisoned");
        let mut plans = CreditReplenishmentRepository::list_due(
            &self.database,
            now_ms,
            cursor,
            CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT,
        )
        .await?;
        if plans.is_empty() && cursor.is_some() {
            plans = CreditReplenishmentRepository::list_due(
                &self.database,
                now_ms,
                None,
                CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT,
            )
            .await?;
        }
        *self
            .due_cursor
            .lock()
            .expect("credit replenishment due cursor mutex should not be poisoned") =
            plans.last().map(|plan| plan.id);
        Ok(plans)
    }

    async fn version_server_timezone(
        &self,
        now_ms: i64,
    ) -> Result<usize, CreditReplenishmentRepositoryError> {
        let cursor = *self
            .timezone_cursor
            .lock()
            .expect("credit replenishment timezone cursor mutex should not be poisoned");
        let mut plans = CreditReplenishmentRepository::list_enabled(
            &self.database,
            cursor,
            CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT,
        )
        .await?;
        if plans.is_empty() && cursor.is_some() {
            plans = CreditReplenishmentRepository::list_enabled(
                &self.database,
                None,
                CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT,
            )
            .await?;
        }
        *self
            .timezone_cursor
            .lock()
            .expect("credit replenishment timezone cursor mutex should not be poisoned") =
            plans.last().map(|plan| plan.id);

        let mut versioned = 0_usize;
        for plan in plans {
            if plan
                .next_scheduled_at
                .is_some_and(|scheduled| scheduled <= now_ms)
            {
                continue;
            }
            match CreditReplenishmentRepository::version_server_timezone(
                &self.database,
                plan.id,
                self.server_timezone,
                now_ms,
            )
            .await?
            {
                VersionServerTimezoneOutcome::Appended(_) => versioned += 1,
                VersionServerTimezoneOutcome::Unchanged
                | VersionServerTimezoneOutcome::Due
                | VersionServerTimezoneOutcome::Disabled
                | VersionServerTimezoneOutcome::Closed => {}
            }
        }
        Ok(versioned)
    }

    pub async fn tick(
        &self,
        now_ms: i64,
    ) -> Result<CreditReplenishmentTickReport, CreditReplenishmentServiceError> {
        if now_ms < 0 {
            self.record_list_failure(0, "invalid_clock");
            return Err(CreditReplenishmentServiceError::InvalidClock);
        }
        let plans = match self.due_page(now_ms).await {
            Ok(plans) => plans,
            Err(error) => {
                self.record_list_failure(now_ms, "due_query_failed");
                return Err(error.into());
            }
        };
        let mut report = CreditReplenishmentTickReport {
            due_plan_count: plans.len(),
            ..CreditReplenishmentTickReport::default()
        };
        for plan in plans {
            let mut formed = 0_usize;
            let mut existing_advances = 0_usize;
            let mut still_due = false;
            loop {
                if formed >= CREDIT_REPLENISHMENT_CATCH_UP_LIMIT
                    || existing_advances >= MAX_EXISTING_CYCLE_ADVANCES_PER_PLAN
                {
                    still_due = true;
                    break;
                }
                match CreditReplenishmentRepository::execute_due_cycle(
                    &self.database,
                    plan.id,
                    now_ms,
                )
                .await
                {
                    Ok(ExecuteCreditReplenishmentCycleOutcome::Applied {
                        cycle,
                        next_scheduled_at,
                    }) => {
                        if let Err(error) = self
                            .credit_runtime
                            .publish_account(plan.credit_account_id)
                            .await
                        {
                            crate::warn_event!(
                                "credit_runtime.post_commit_publish_failed",
                                source = "credit_replenishment",
                                credit_account_id = plan.credit_account_id,
                                error = error.to_string(),
                            );
                        }
                        formed += 1;
                        report.cycle_count += 1;
                        if cycle.credit_transaction_id.is_some() {
                            report.grant_transaction_count += 1;
                        } else {
                            report.zero_grant_cycle_count += 1;
                        }
                        if next_scheduled_at > now_ms {
                            break;
                        }
                    }
                    Ok(ExecuteCreditReplenishmentCycleOutcome::AdvancedExisting {
                        next_scheduled_at,
                    }) => {
                        existing_advances += 1;
                        if next_scheduled_at > now_ms {
                            break;
                        }
                    }
                    Ok(ExecuteCreditReplenishmentCycleOutcome::NotDue { .. })
                    | Ok(ExecuteCreditReplenishmentCycleOutcome::Disabled)
                    | Ok(ExecuteCreditReplenishmentCycleOutcome::Closed) => break,
                    Err(_) => {
                        report.failed_plan_count += 1;
                        break;
                    }
                }
            }
            if still_due {
                report.backlogged_plan_count += 1;
            }
        }
        match self.version_server_timezone(now_ms).await {
            Ok(count) => report.timezone_version_count = count,
            Err(_) => report.failed_plan_count += 1,
        }
        self.record_report(now_ms, &report);
        if report.failed_plan_count > 0 {
            crate::warn_event!(
                "credit_replenishment.worker_tick_degraded",
                failed_plan_count = report.failed_plan_count,
                backlogged_plan_count = report.backlogged_plan_count,
            );
        } else {
            crate::debug_event!(
                "credit_replenishment.worker_tick_completed",
                due_plan_count = report.due_plan_count,
                cycle_count = report.cycle_count,
                backlogged_plan_count = report.backlogged_plan_count,
                timezone_version_count = report.timezone_version_count,
            );
        }
        Ok(report)
    }
}

pub trait CreditReplenishmentWorkerClock: Send + Sync {
    fn now_ms(&self) -> i64;
}

#[async_trait]
pub trait CreditReplenishmentWorkerSleeper: Send + Sync {
    async fn sleep(&self, duration: Duration);
}

#[derive(Default)]
pub struct SystemCreditReplenishmentWorkerClock;

impl CreditReplenishmentWorkerClock for SystemCreditReplenishmentWorkerClock {
    fn now_ms(&self) -> i64 {
        Utc::now().timestamp_millis().max(0)
    }
}

#[derive(Default)]
pub struct TokioCreditReplenishmentWorkerSleeper;

#[async_trait]
impl CreditReplenishmentWorkerSleeper for TokioCreditReplenishmentWorkerSleeper {
    async fn sleep(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }
}

pub async fn run_credit_replenishment_worker(
    service: Arc<CreditReplenishmentService>,
    cancellation: CancellationToken,
) {
    run_credit_replenishment_worker_with_clock(
        service,
        cancellation,
        Arc::new(SystemCreditReplenishmentWorkerClock),
        Arc::new(TokioCreditReplenishmentWorkerSleeper),
        CREDIT_REPLENISHMENT_TICK_INTERVAL,
    )
    .await;
}

pub async fn run_credit_replenishment_worker_with_clock(
    service: Arc<CreditReplenishmentService>,
    cancellation: CancellationToken,
    clock: Arc<dyn CreditReplenishmentWorkerClock>,
    sleeper: Arc<dyn CreditReplenishmentWorkerSleeper>,
    interval: Duration,
) {
    service.set_running(true);
    loop {
        if cancellation.is_cancelled() {
            break;
        }
        let now_ms = clock.now_ms();
        if service.tick(now_ms).await.is_err() {
            crate::warn_event!(
                "credit_replenishment.worker_tick_failed",
                failure_category = "storage_or_clock",
            );
        }
        tokio::select! {
            biased;
            () = cancellation.cancelled() => break,
            () = sleeper.sleep(interval) => {}
        }
    }
    service.set_running(false);
}

#[cfg(test)]
mod tests {
    use std::{
        future::pending,
        sync::{
            Mutex,
            atomic::{AtomicI64, Ordering},
        },
    };

    use chrono::TimeZone;
    use tokio::sync::Notify;

    use super::*;
    use crate::{
        credit::AccountCurrency,
        database::{
            TestDatabase,
            api_key::{
                ApiKey, CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable,
            },
            credit_account::CreditAccountRepository,
            credit_replenishment::{CreditReplenishmentPlanPayload, CreditReplenishmentRepository},
        },
        schema::enum_def::{Action, CreditReplenishmentInterval, CreditReplenishmentMode},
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
        let key = ApiKey::create_test_aggregate(database.runtime().as_ref(), &key_payload(name))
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
        let (api_key_id, account_id, _) =
            create_plan(&database, "worker-catch-up", created_at).await;
        database
            .execute_unbounded_fixture_batch(format!(
                "UPDATE api_key SET is_enabled = FALSE WHERE id = {api_key_id}"
            ))
            .await;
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
        assert_eq!(
            ApiKey::delete(database.runtime().as_ref(), api_key_id)
                .await
                .unwrap(),
            1
        );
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
}
