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

use crate::service::lifecycle::{TaskReporter, TaskTickOutcome};
use crate::service::runtime::credit::{CreditRuntimeService, MemoryCreditRuntimeStore};
use cyder_database::{
    credit_replenishment::{
        CreditReplenishmentDueCursor, CreditReplenishmentRepository,
        CreditReplenishmentRepositoryError, ExecuteCreditReplenishmentCycleOutcome,
        VersionServerTimezoneOutcome,
    },
    runtime::DatabaseRuntime,
};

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
    due_cursor: Mutex<Option<CreditReplenishmentDueCursor>>,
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
        Vec<cyder_database::credit_replenishment::DueCreditReplenishmentPlan>,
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
            plans.last().map(|plan| CreditReplenishmentDueCursor {
                next_scheduled_at: plan.next_scheduled_at,
                id: plan.id,
            });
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
                        if let Err(_error) = self
                            .credit_runtime
                            .publish_account(plan.credit_account_id)
                            .await
                        {
                            crate::warn_event!(
                                "credit_runtime.post_commit_publish_failed",
                                source = "credit_replenishment",
                                credit_account_id = plan.credit_account_id,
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
    run_credit_replenishment_worker_inner(
        service,
        cancellation,
        Arc::new(SystemCreditReplenishmentWorkerClock),
        Arc::new(TokioCreditReplenishmentWorkerSleeper),
        CREDIT_REPLENISHMENT_TICK_INTERVAL,
        None,
    )
    .await;
}

pub(crate) async fn run_supervised_credit_replenishment_worker(
    service: Arc<CreditReplenishmentService>,
    cancellation: CancellationToken,
    reporter: TaskReporter,
) {
    run_credit_replenishment_worker_inner(
        service,
        cancellation,
        Arc::new(SystemCreditReplenishmentWorkerClock),
        Arc::new(TokioCreditReplenishmentWorkerSleeper),
        CREDIT_REPLENISHMENT_TICK_INTERVAL,
        Some(reporter),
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
    run_credit_replenishment_worker_inner(service, cancellation, clock, sleeper, interval, None)
        .await;
}

async fn run_credit_replenishment_worker_inner(
    service: Arc<CreditReplenishmentService>,
    cancellation: CancellationToken,
    clock: Arc<dyn CreditReplenishmentWorkerClock>,
    sleeper: Arc<dyn CreditReplenishmentWorkerSleeper>,
    interval: Duration,
    reporter: Option<TaskReporter>,
) {
    service.set_running(true);
    let _running = CreditReplenishmentWorkerRunningGuard(Arc::clone(&service));
    loop {
        if cancellation.is_cancelled() {
            break;
        }
        let now_ms = clock.now_ms();
        match service.tick(now_ms).await {
            Ok(report) => {
                if let Some(reporter) = &reporter {
                    let outcome = if report.failed_plan_count == 0 {
                        TaskTickOutcome::Succeeded
                    } else {
                        TaskTickOutcome::Failed
                    };
                    reporter.report_tick_outcome(outcome);
                }
            }
            Err(_) => {
                if let Some(reporter) = &reporter {
                    reporter.report_tick_outcome(TaskTickOutcome::Failed);
                }
                crate::warn_event!(
                    "credit_replenishment.worker_tick_failed",
                    failure_category = "storage_or_clock",
                );
            }
        }
        tokio::select! {
            biased;
            () = cancellation.cancelled() => break,
            () = sleeper.sleep(interval) => {}
        }
    }
}

struct CreditReplenishmentWorkerRunningGuard(Arc<CreditReplenishmentService>);

impl Drop for CreditReplenishmentWorkerRunningGuard {
    fn drop(&mut self) {
        self.0.set_running(false);
    }
}

#[cfg(test)]
mod tests;
