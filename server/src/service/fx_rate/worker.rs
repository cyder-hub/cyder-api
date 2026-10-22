use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use chrono::Utc;
use tokio_util::sync::CancellationToken;

use crate::service::lifecycle::{TaskReporter, TaskTickOutcome};

use super::{FxRateService, FxRateServiceError, FxRefreshOutcome};

pub const FX_SUCCESS_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
pub const FX_DISABLED_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
pub const FX_FAILURE_BACKOFF: [Duration; 4] = [
    Duration::from_secs(60 * 60),
    Duration::from_secs(2 * 60 * 60),
    Duration::from_secs(4 * 60 * 60),
    Duration::from_secs(6 * 60 * 60),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxRateWorkerSchedule {
    pub success_interval: Duration,
    pub disabled_interval: Duration,
    pub failure_backoff: [Duration; 4],
}

impl Default for FxRateWorkerSchedule {
    fn default() -> Self {
        Self {
            success_interval: FX_SUCCESS_INTERVAL,
            disabled_interval: FX_DISABLED_INTERVAL,
            failure_backoff: FX_FAILURE_BACKOFF,
        }
    }
}

pub trait FxRateWorkerClock: Send + Sync {
    fn now_ms(&self) -> i64;
}

#[async_trait]
pub trait FxRateWorkerSleeper: Send + Sync {
    async fn sleep(&self, duration: Duration);
}

#[derive(Default)]
pub struct SystemFxRateWorkerClock;

impl FxRateWorkerClock for SystemFxRateWorkerClock {
    fn now_ms(&self) -> i64 {
        Utc::now().timestamp_millis().max(0)
    }
}

#[derive(Default)]
pub struct TokioFxRateWorkerSleeper;

#[async_trait]
impl FxRateWorkerSleeper for TokioFxRateWorkerSleeper {
    async fn sleep(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }
}

pub async fn run_fx_rate_worker(service: Arc<FxRateService>, cancellation: CancellationToken) {
    run_fx_rate_worker_inner(
        service,
        cancellation,
        Arc::new(SystemFxRateWorkerClock),
        Arc::new(TokioFxRateWorkerSleeper),
        FxRateWorkerSchedule::default(),
        None,
    )
    .await;
}

pub(crate) async fn run_supervised_fx_rate_worker(
    service: Arc<FxRateService>,
    cancellation: CancellationToken,
    reporter: TaskReporter,
) {
    run_fx_rate_worker_inner(
        service,
        cancellation,
        Arc::new(SystemFxRateWorkerClock),
        Arc::new(TokioFxRateWorkerSleeper),
        FxRateWorkerSchedule::default(),
        Some(reporter),
    )
    .await;
}

pub async fn run_fx_rate_worker_with_clock(
    service: Arc<FxRateService>,
    cancellation: CancellationToken,
    clock: Arc<dyn FxRateWorkerClock>,
    sleeper: Arc<dyn FxRateWorkerSleeper>,
    schedule: FxRateWorkerSchedule,
) {
    run_fx_rate_worker_inner(service, cancellation, clock, sleeper, schedule, None).await;
}

async fn run_fx_rate_worker_inner(
    service: Arc<FxRateService>,
    cancellation: CancellationToken,
    clock: Arc<dyn FxRateWorkerClock>,
    sleeper: Arc<dyn FxRateWorkerSleeper>,
    schedule: FxRateWorkerSchedule,
    reporter: Option<TaskReporter>,
) {
    let mut next_delay = Duration::ZERO;
    let mut failure_index = 0_usize;
    loop {
        if next_delay.is_zero() {
            if cancellation.is_cancelled() {
                break;
            }
        } else {
            tokio::select! {
                biased;
                () = cancellation.cancelled() => break,
                () = sleeper.sleep(next_delay) => {}
            }
        }

        let attempted_at = clock.now_ms();
        if attempted_at < 0 {
            report_tick(&reporter, TaskTickOutcome::Failed);
            crate::warn_event!("fx.worker_tick_failed", failure_category = "invalid_clock",);
            next_delay = failure_delay(schedule, failure_index);
            failure_index = next_failure_index(failure_index);
            continue;
        }

        match service.refresh_at(attempted_at).await {
            Ok(FxRefreshOutcome::Succeeded { .. }) => {
                report_tick(&reporter, TaskTickOutcome::Succeeded);
                next_delay = schedule.success_interval;
                failure_index = 0;
            }
            Ok(FxRefreshOutcome::Disabled { .. }) => {
                report_tick(&reporter, TaskTickOutcome::Succeeded);
                next_delay = schedule.disabled_interval;
                failure_index = 0;
            }
            Ok(FxRefreshOutcome::Discarded { .. }) => {
                report_tick(&reporter, TaskTickOutcome::Neutral);
                next_delay = schedule.disabled_interval;
                failure_index = 0;
            }
            Ok(FxRefreshOutcome::Failed { .. }) => {
                report_tick(&reporter, TaskTickOutcome::Failed);
                next_delay = failure_delay(schedule, failure_index);
                failure_index = next_failure_index(failure_index);
            }
            Err(FxRateServiceError::RefreshInProgress) => {
                report_tick(&reporter, TaskTickOutcome::Neutral);
                crate::debug_event!("fx.worker_tick_skipped", reason = "refresh_in_progress",);
                next_delay = failure_delay(schedule, failure_index);
                failure_index = next_failure_index(failure_index);
            }
            Err(_) => {
                report_tick(&reporter, TaskTickOutcome::Failed);
                crate::warn_event!(
                    "fx.worker_tick_failed",
                    failure_category = "storage_or_integrity",
                );
                next_delay = failure_delay(schedule, failure_index);
                failure_index = next_failure_index(failure_index);
            }
        }
    }
}

fn report_tick(reporter: &Option<TaskReporter>, outcome: TaskTickOutcome) {
    if let Some(reporter) = reporter {
        reporter.report_tick_outcome(outcome);
    }
}

fn failure_delay(schedule: FxRateWorkerSchedule, index: usize) -> Duration {
    schedule.failure_backoff[index.min(schedule.failure_backoff.len() - 1)]
}

fn next_failure_index(index: usize) -> usize {
    (index + 1).min(FX_FAILURE_BACKOFF.len() - 1)
}

#[cfg(test)]
mod tests;
