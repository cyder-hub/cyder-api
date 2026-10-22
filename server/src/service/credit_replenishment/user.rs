//! Current29 scheduler. Startup synchronizes every retained plan before due
//! recovery. Every grant entry independently checks timezone under User locks.
use super::{CREDIT_REPLENISHMENT_DUE_PLAN_LIMIT as PAGE, CREDIT_REPLENISHMENT_TICK_INTERVAL};
use crate::service::{
    lifecycle::{TaskReporter, TaskTickOutcome},
    runtime::credit::CreditRuntimeService,
};
use async_trait::async_trait;
use chrono::Utc;
use chrono_tz::Tz;
use cyder_database::{
    credit_replenishment::v2::{
        DueCursorV2, DuePlanV2, PlanMaintenanceV2, PlanRepositoryErrorV2 as Error,
        PlanRepositoryV2 as Plans,
    },
    runtime::DatabaseRuntime,
};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

#[async_trait]
pub(crate) trait UserWalletPublisher: Send + Sync {
    async fn publish_user(&self, user_id: i64) -> Result<(), String>;
}
#[async_trait]
impl UserWalletPublisher for CreditRuntimeService {
    async fn publish_user(&self, user_id: i64) -> Result<(), String> {
        CreditRuntimeService::publish_user(self, user_id)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct UserReplenishmentTickReport {
    pub due_plan_count: usize,
    pub cycle_count: usize,
    pub grant_transaction_count: usize,
    pub zero_grant_count: usize,
    pub advanced_count: usize,
    pub failed_plan_count: usize,
    pub publish_failure_count: usize,
    pub timezone_plan_count: usize,
    pub timezone_version_count: usize,
}
pub(crate) struct UserCreditReplenishmentService {
    database: Arc<DatabaseRuntime>,
    timezone: Tz,
    publisher: Arc<dyn UserWalletPublisher>,
    due_cursor: Mutex<Option<DueCursorV2>>,
    timezone_cursor: Mutex<Option<i64>>,
    scan_gate: tokio::sync::Mutex<()>,
}
impl UserCreditReplenishmentService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        timezone: Tz,
        publisher: Arc<dyn UserWalletPublisher>,
    ) -> Self {
        Self {
            database,
            timezone,
            publisher,
            due_cursor: Mutex::new(None),
            timezone_cursor: Mutex::new(None),
            scan_gate: tokio::sync::Mutex::new(()),
        }
    }
    #[cfg(test)]
    pub(crate) async fn tick(&self, now: i64) -> Result<UserReplenishmentTickReport, Error> {
        self.tick_owned(now, &CancellationToken::new()).await
    }
    async fn tick_owned(
        &self,
        now: i64,
        cancellation: &CancellationToken,
    ) -> Result<UserReplenishmentTickReport, Error> {
        let _gate = self.scan_gate.lock().await;
        Self::validate_clock(now)?;
        let mut report = UserReplenishmentTickReport::default();
        if cancellation.is_cancelled() {
            return Ok(report);
        }
        // One page of all plans, including disabled plans/Users, on each tick.
        let cursor = *self
            .timezone_cursor
            .lock()
            .expect("timezone cursor poisoned");
        let mut users = Plans::list_users(&self.database, cursor, PAGE).await?;
        if users.is_empty() && cursor.is_some() {
            users = Plans::list_users(&self.database, None, PAGE).await?;
        }
        *self
            .timezone_cursor
            .lock()
            .expect("timezone cursor poisoned") = users.last().copied();
        for user_id in users {
            if cancellation.is_cancelled() {
                return Ok(report);
            }
            self.synchronize(user_id, now, &mut report).await;
        }
        let cursor = *self.due_cursor.lock().expect("due cursor poisoned");
        let mut due = Plans::list_due(&self.database, now, cursor, PAGE).await?;
        if due.is_empty() && cursor.is_some() {
            due = Plans::list_due(&self.database, now, None, PAGE).await?;
        }
        *self.due_cursor.lock().expect("due cursor poisoned") = due.last().copied().map(Into::into);
        for plan in due {
            if cancellation.is_cancelled() {
                return Ok(report);
            }
            self.execute(plan, now, &mut report).await;
        }
        Ok(report)
    }
    fn validate_clock(now: i64) -> Result<(), Error> {
        if now < 0 {
            Err(cyder_domain::credit::v2::CreditErrorV2::Invalid("User worker clock").into())
        } else {
            Ok(())
        }
    }
    async fn synchronize(&self, user_id: i64, now: i64, report: &mut UserReplenishmentTickReport) {
        report.timezone_plan_count += 1;
        match Plans::sync_timezone(&self.database, user_id, self.timezone, now).await {
            Ok(Some(result)) => {
                report.timezone_version_count += usize::from(result.timezone_versioned)
            }
            Ok(None) => {}
            Err(error) => {
                report.failed_plan_count += 1;
                crate::warn_event!(
                    "credit_replenishment.user_timezone_failed",
                    user_id = user_id,
                    timezone_failure = error.to_string()
                );
            }
        }
    }
    async fn execute(&self, plan: DuePlanV2, now: i64, report: &mut UserReplenishmentTickReport) {
        report.due_plan_count += 1;
        match Plans::execute_due(&self.database, plan.user_id, self.timezone, now).await {
            Ok(Some(PlanMaintenanceV2 {
                mutation,
                timezone_versioned,
                processed_current_cycle,
            })) => {
                report.timezone_version_count += usize::from(timezone_versioned);
                if mutation.cycle.is_some() {
                    report.cycle_count += 1;
                    report.grant_transaction_count += 1;
                    // Publication happens after commit. The existing credit
                    // reconciliation owner repairs an unsuccessful publication
                    // from the wallet; it never retries a financial operation.
                    if let Err(error) = self.publisher.publish_user(plan.user_id).await {
                        report.publish_failure_count += 1;
                        crate::warn_event!(
                            "credit_replenishment.user_wallet_publish_failed",
                            user_id = plan.user_id,
                            publisher_failure = error
                        );
                    }
                } else if processed_current_cycle {
                    report.zero_grant_count += 1;
                } else if mutation.changed {
                    report.advanced_count += 1;
                }
            }
            Ok(None) => {}
            Err(error) => {
                report.failed_plan_count += 1;
                crate::warn_event!(
                    "credit_replenishment.user_plan_failed",
                    user_id = plan.user_id,
                    plan_failure = error.to_string()
                );
            }
        }
    }
    #[cfg(test)]
    pub(crate) async fn recover_startup(
        &self,
        now: i64,
    ) -> Result<UserReplenishmentTickReport, Error> {
        self.recover_startup_owned(now, &CancellationToken::new())
            .await
    }
    async fn recover_startup_owned(
        &self,
        now: i64,
        cancellation: &CancellationToken,
    ) -> Result<UserReplenishmentTickReport, Error> {
        let _gate = self.scan_gate.lock().await;
        Self::validate_clock(now)?;
        let mut report = UserReplenishmentTickReport::default();
        if cancellation.is_cancelled() {
            return Ok(report);
        }
        // Each pass advances its complete key and never wraps in this recovery.
        // Failures retain the durable due key for a subsequent tick. No fixed
        // mode exception, missed-cycle loop, or startup-only monetary rule.
        let upper = Plans::last_user_id(&self.database).await?;
        let mut after = None;
        loop {
            if cancellation.is_cancelled() {
                return Ok(report);
            }
            let users = Plans::list_users(&self.database, after, PAGE)
                .await?
                .into_iter()
                .filter(|id| upper.is_some_and(|last| *id <= last))
                .collect::<Vec<_>>();
            if users.is_empty() {
                break;
            }
            for user_id in &users {
                if cancellation.is_cancelled() {
                    return Ok(report);
                }
                self.synchronize(*user_id, now, &mut report).await;
            }
            after = users.last().copied();
            tokio::task::yield_now().await;
        }
        let mut after = None;
        loop {
            if cancellation.is_cancelled() {
                return Ok(report);
            }
            let due = Plans::list_due(&self.database, now, after, PAGE).await?;
            if due.is_empty() {
                break;
            }
            after = due.last().copied().map(Into::into);
            for plan in due {
                if cancellation.is_cancelled() {
                    return Ok(report);
                }
                self.execute(plan, now, &mut report).await;
            }
            tokio::task::yield_now().await;
        }
        Ok(report)
    }
    pub(crate) async fn run_supervised(
        self: Arc<Self>,
        cancellation: CancellationToken,
        reporter: TaskReporter,
    ) {
        if cancellation.is_cancelled() {
            return;
        }
        match self
            .recover_startup_owned(Utc::now().timestamp_millis(), &cancellation)
            .await
        {
            Ok(report) => {
                reporter.report_tick_outcome(
                    if report.failed_plan_count == 0 && report.publish_failure_count == 0 {
                        TaskTickOutcome::Succeeded
                    } else {
                        TaskTickOutcome::Failed
                    },
                );
            }
            Err(error) => {
                reporter.report_tick_outcome(TaskTickOutcome::Failed);
                crate::warn_event!(
                    "credit_replenishment.user_startup_recovery_failed",
                    startup_recovery_failure = error.to_string()
                );
            }
        }
        loop {
            tokio::select! {biased;()=cancellation.cancelled()=>break,()=tokio::time::sleep(CREDIT_REPLENISHMENT_TICK_INTERVAL)=>{}}
            match self
                .tick_owned(Utc::now().timestamp_millis(), &cancellation)
                .await
            {
                Ok(report) => {
                    reporter.report_tick_outcome(
                        if report.failed_plan_count == 0 && report.publish_failure_count == 0 {
                            TaskTickOutcome::Succeeded
                        } else {
                            TaskTickOutcome::Failed
                        },
                    );
                }
                Err(error) => {
                    reporter.report_tick_outcome(TaskTickOutcome::Failed);
                    crate::warn_event!(
                        "credit_replenishment.user_tick_failed",
                        tick_failure = error.to_string()
                    );
                }
            }
        }
    }
}
#[cfg(test)]
mod tests;
