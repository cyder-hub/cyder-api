use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use chrono::{TimeZone, Utc};
use tokio_util::sync::CancellationToken;

use crate::service::cost_analysis::CostAnalysisTimezone;
use crate::service::lifecycle::{TaskReporter, TaskTickOutcome};

use super::{FxAutomaticRefreshOutcome, FxRateService, FxRateServiceError};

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

pub async fn run_fx_rate_worker(
    service: Arc<FxRateService>,
    timezone: CostAnalysisTimezone,
    cancellation: CancellationToken,
) {
    run_fx_rate_worker_inner(
        service,
        timezone,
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
    timezone: CostAnalysisTimezone,
    cancellation: CancellationToken,
    reporter: TaskReporter,
) {
    run_fx_rate_worker_inner(
        service,
        timezone,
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
    timezone: CostAnalysisTimezone,
    cancellation: CancellationToken,
    clock: Arc<dyn FxRateWorkerClock>,
    sleeper: Arc<dyn FxRateWorkerSleeper>,
    schedule: FxRateWorkerSchedule,
) {
    run_fx_rate_worker_inner(
        service,
        timezone,
        cancellation,
        clock,
        sleeper,
        schedule,
        None,
    )
    .await;
}

async fn run_fx_rate_worker_inner(
    service: Arc<FxRateService>,
    timezone: CostAnalysisTimezone,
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

        let attempted_at = clock.now_ms().max(0);
        let Some(server_local_date) = Utc
            .timestamp_millis_opt(attempted_at)
            .single()
            .map(|value| value.with_timezone(&timezone.timezone()).date_naive())
        else {
            report_tick(&reporter, TaskTickOutcome::Failed);
            crate::warn_event!("fx.worker_tick_failed", failure_category = "invalid_clock",);
            next_delay = failure_delay(schedule, failure_index);
            failure_index = next_failure_index(failure_index);
            continue;
        };

        match service.refresh(attempted_at, server_local_date).await {
            Ok(FxAutomaticRefreshOutcome::Succeeded { .. }) => {
                report_tick(&reporter, TaskTickOutcome::Succeeded);
                next_delay = schedule.success_interval;
                failure_index = 0;
            }
            Ok(FxAutomaticRefreshOutcome::Disabled { .. }) => {
                report_tick(&reporter, TaskTickOutcome::Succeeded);
                next_delay = schedule.disabled_interval;
                failure_index = 0;
            }
            Ok(FxAutomaticRefreshOutcome::Failed { .. }) => {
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
mod tests {
    use std::{
        collections::VecDeque,
        sync::{
            Mutex,
            atomic::{AtomicI64, AtomicUsize, Ordering},
        },
    };

    use async_trait::async_trait;
    use chrono::NaiveDate;
    use reqwest::Client;
    use tokio::sync::{Notify, Semaphore};
    use uuid::Uuid;

    use super::*;
    use crate::service::fx_rate::provider::{
        FxProviderError, FxProviderObservation, FxRateProviderAdapter,
    };
    use crate::service::lifecycle::{TaskFailureCategory, TaskId, TaskState, TaskSupervisor};
    use {
        cyder_database::{
            TestDatabase,
            fx_rate::{FxManualObservationInput, FxRateRepository},
        },
        cyder_domain::enums::{FxRateDerivation, FxRateProvider},
        cyder_domain::{
            cost::rate_card::CurrencyCode,
            fx::{FxFactCandidate, FxObservationCandidate, FxRatePair, FxRatio},
        },
    };

    struct TestClock(AtomicI64);

    impl TestClock {
        fn new(now: i64) -> Self {
            Self(AtomicI64::new(now))
        }

        fn set(&self, now: i64) {
            self.0.store(now, Ordering::Release);
        }
    }

    impl FxRateWorkerClock for TestClock {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::Acquire)
        }
    }

    struct TestSleeper {
        requested: Mutex<Vec<Duration>>,
        requested_notify: Notify,
        releases: Semaphore,
    }

    impl Default for TestSleeper {
        fn default() -> Self {
            Self {
                requested: Mutex::new(Vec::new()),
                requested_notify: Notify::new(),
                releases: Semaphore::new(0),
            }
        }
    }

    impl TestSleeper {
        async fn wait_for_request(&self, expected_count: usize) -> Duration {
            loop {
                let notified = self.requested_notify.notified();
                if let Some(duration) = self
                    .requested
                    .lock()
                    .unwrap()
                    .get(expected_count - 1)
                    .copied()
                {
                    return duration;
                }
                notified.await;
            }
        }

        fn release(&self) {
            self.releases.add_permits(1);
        }
    }

    #[async_trait]
    impl FxRateWorkerSleeper for TestSleeper {
        async fn sleep(&self, duration: Duration) {
            self.requested.lock().unwrap().push(duration);
            self.requested_notify.notify_waiters();
            self.releases.acquire().await.unwrap().forget();
        }
    }

    struct QueueProvider {
        calls: Arc<AtomicUsize>,
        responses: Mutex<VecDeque<Result<FxProviderObservation, FxProviderError>>>,
    }

    #[async_trait]
    impl FxRateProviderAdapter for QueueProvider {
        fn provider(&self) -> FxRateProvider {
            FxRateProvider::Ecb
        }

        async fn fetch(
            &self,
            _client: Arc<Client>,
            _fetched_at: i64,
            _server_local_date: NaiveDate,
        ) -> Result<FxProviderObservation, FxProviderError> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Err(FxProviderError::Transport))
        }
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 8, day).unwrap()
    }

    fn currency(value: &str) -> CurrencyCode {
        CurrencyCode::parse(value).unwrap()
    }

    fn pair(base: &str, quote: &str) -> FxRatePair {
        FxRatePair::try_new(currency(base), currency(quote)).unwrap()
    }

    fn automatic(at: i64, local_day: u32, marker: char) -> FxProviderObservation {
        let facts = vec![
            FxFactCandidate::try_new(
                pair("USD", "CNY"),
                FxRatio::try_new(7, 1).unwrap(),
                FxRateDerivation::Direct,
                vec![],
            )
            .unwrap(),
            FxFactCandidate::try_new(
                pair("CNY", "USD"),
                FxRatio::try_new(1, 7).unwrap(),
                FxRateDerivation::Inverse,
                vec![0],
            )
            .unwrap(),
        ];
        FxProviderObservation::try_new(
            FxObservationCandidate::automatic(
                FxRateProvider::Ecb,
                date(24),
                date(local_day),
                at,
                facts,
            )
            .unwrap(),
            at,
            at,
            marker.to_string().repeat(64),
            None,
        )
        .unwrap()
    }

    fn service(
        database: &TestDatabase,
        responses: Vec<Result<FxProviderObservation, FxProviderError>>,
    ) -> (Arc<FxRateService>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let service = FxRateService::with_providers(
            database.runtime(),
            Arc::new(Client::new()),
            vec![Arc::new(QueueProvider {
                calls: Arc::clone(&calls),
                responses: Mutex::new(responses.into()),
            })],
        );
        (Arc::new(service), calls)
    }

    async fn wait_for_calls(calls: &AtomicUsize, expected: usize) {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if calls.load(Ordering::Acquire) >= expected {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("FX provider did not reach {expected} calls"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_ticks_immediately_then_daily_and_shutdown_cancels_sleep() {
        let database = TestDatabase::new_sqlite_default("r76-fx-worker-daily.sqlite").await;
        let (service, calls) = service(
            &database,
            vec![Ok(automatic(100, 24, 'a')), Ok(automatic(200, 25, 'b'))],
        );
        let clock = Arc::new(TestClock::new(100));
        let sleeper = Arc::new(TestSleeper::default());
        let cancellation = CancellationToken::new();
        let worker = tokio::spawn(run_fx_rate_worker_with_clock(
            service,
            CostAnalysisTimezone::parse("UTC").unwrap(),
            cancellation.clone(),
            clock.clone(),
            sleeper.clone(),
            FxRateWorkerSchedule::default(),
        ));
        wait_for_calls(&calls, 1).await;
        assert_eq!(sleeper.wait_for_request(1).await, FX_SUCCESS_INTERVAL);
        assert_eq!(calls.load(Ordering::Acquire), 1);
        clock.set(200);
        sleeper.release();
        wait_for_calls(&calls, 2).await;
        assert_eq!(sleeper.wait_for_request(2).await, FX_SUCCESS_INTERVAL);
        cancellation.cancel();
        tokio::time::timeout(Duration::from_secs(1), worker)
            .await
            .expect("cancelled FX worker should stop")
            .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_retries_at_one_two_four_and_six_hour_cap_then_resets() {
        let database = TestDatabase::new_sqlite_default("r76-fx-worker-backoff.sqlite").await;
        let (service, calls) = service(
            &database,
            vec![
                Err(FxProviderError::Transport),
                Err(FxProviderError::Transport),
                Err(FxProviderError::Transport),
                Err(FxProviderError::Transport),
                Err(FxProviderError::Transport),
                Ok(automatic(10_000, 24, 'c')),
            ],
        );
        let clock = Arc::new(TestClock::new(1_000));
        let sleeper = Arc::new(TestSleeper::default());
        let cancellation = CancellationToken::new();
        let supervisor = TaskSupervisor::new();
        let reporter = supervisor
            .register(TaskId::FxRateRefresh, TaskId::FxRateRefresh.policy(), true)
            .unwrap();
        assert!(reporter.entered_run_body());
        let worker = tokio::spawn(run_fx_rate_worker_inner(
            service,
            CostAnalysisTimezone::parse("UTC").unwrap(),
            cancellation.clone(),
            clock.clone(),
            sleeper.clone(),
            FxRateWorkerSchedule::default(),
            Some(reporter),
        ));
        wait_for_calls(&calls, 1).await;
        assert_eq!(sleeper.wait_for_request(1).await, FX_FAILURE_BACKOFF[0]);
        assert_eq!(
            supervisor.snapshot().tasks[TaskId::FxRateRefresh.index()].state,
            TaskState::Degraded
        );
        for (expected, delay) in [
            (2, FX_FAILURE_BACKOFF[0]),
            (3, FX_FAILURE_BACKOFF[1]),
            (4, FX_FAILURE_BACKOFF[2]),
            (5, FX_FAILURE_BACKOFF[3]),
            (6, FX_FAILURE_BACKOFF[3]),
        ] {
            if expected > 2 {
                assert_eq!(sleeper.wait_for_request(expected - 1).await, delay);
            }
            clock.set(1_000 + expected as i64 * 1_000);
            sleeper.release();
            wait_for_calls(&calls, expected).await;
        }
        assert_eq!(sleeper.wait_for_request(6).await, FX_SUCCESS_INTERVAL);
        let state = FxRateRepository::load_source_state(&database)
            .await
            .unwrap();
        assert_eq!(state.last_success_at, Some(10_000));
        assert!(state.last_error_code.is_none());
        let supervised = supervisor.snapshot().tasks[TaskId::FxRateRefresh.index()];
        assert_eq!(supervised.state, TaskState::Running);
        assert_eq!(
            supervised
                .failure_counts
                .get(TaskFailureCategory::TickFailed),
            5
        );
        cancellation.cancel();
        worker.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn refresh_in_progress_is_neutral_and_preserves_supervisor_state_and_time() {
        let database = TestDatabase::new_sqlite_default("r92-fx-worker-neutral.sqlite").await;
        let (service, calls) = service(&database, vec![Ok(automatic(200, 25, 'f'))]);
        service.refresh_in_progress.store(true, Ordering::Release);
        let clock = Arc::new(TestClock::new(100));
        let sleeper = Arc::new(TestSleeper::default());
        let cancellation = CancellationToken::new();
        let supervisor = TaskSupervisor::new();
        let reporter = supervisor
            .register(TaskId::FxRateRefresh, TaskId::FxRateRefresh.policy(), true)
            .unwrap();
        assert!(reporter.entered_run_body());
        let worker = tokio::spawn(run_fx_rate_worker_inner(
            Arc::clone(&service),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            cancellation.clone(),
            clock.clone(),
            sleeper.clone(),
            FxRateWorkerSchedule::default(),
            Some(reporter),
        ));

        assert_eq!(sleeper.wait_for_request(1).await, FX_FAILURE_BACKOFF[0]);
        assert_eq!(calls.load(Ordering::Acquire), 0);
        let neutral = supervisor.snapshot().tasks[TaskId::FxRateRefresh.index()];
        assert_eq!(neutral.state, TaskState::Running);
        assert!(neutral.last_success_at.is_none());
        assert!(neutral.last_failure_at.is_none());
        assert!(neutral.failure_category.is_none());

        service.refresh_in_progress.store(false, Ordering::Release);
        clock.set(200);
        sleeper.release();
        wait_for_calls(&calls, 1).await;
        assert_eq!(sleeper.wait_for_request(2).await, FX_SUCCESS_INTERVAL);
        let recovered = supervisor.snapshot().tasks[TaskId::FxRateRefresh.index()];
        assert_eq!(recovered.state, TaskState::Running);
        assert!(recovered.last_success_at.is_some());
        assert!(recovered.last_failure_at.is_none());
        cancellation.cancel();
        worker.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn disabled_and_manual_override_ticks_never_fetch() {
        let database = TestDatabase::new_sqlite_default("r76-fx-worker-disabled.sqlite").await;
        let (service, calls) = service(&database, vec![Ok(automatic(100, 24, 'd'))]);
        FxRateRepository::configure_automatic_source(&database, 0, false, FxRateProvider::Ecb, 1)
            .await
            .unwrap();
        let cancellation = CancellationToken::new();
        let sleeper = Arc::new(TestSleeper::default());
        let worker = tokio::spawn(run_fx_rate_worker_with_clock(
            Arc::clone(&service),
            CostAnalysisTimezone::parse("UTC").unwrap(),
            cancellation.clone(),
            Arc::new(TestClock::new(2)),
            sleeper.clone(),
            FxRateWorkerSchedule::default(),
        ));
        assert_eq!(sleeper.wait_for_request(1).await, FX_DISABLED_INTERVAL);
        assert_eq!(calls.load(Ordering::Acquire), 0);
        sleeper.release();
        assert_eq!(sleeper.wait_for_request(2).await, FX_DISABLED_INTERVAL);
        assert_eq!(calls.load(Ordering::Acquire), 0);
        let state = FxRateRepository::load_source_state(&database)
            .await
            .unwrap();
        let manual = FxManualObservationInput::try_new(
            Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040512").unwrap(),
            pair("USD", "CNY"),
            FxRatio::try_new(8, 1).unwrap(),
            "operator fallback",
            3,
            date(24),
        )
        .unwrap();
        let manual = service.record_manual(manual).await.unwrap();
        assert_eq!(manual.source_state.revision, state.revision + 1);
        sleeper.release();
        assert_eq!(sleeper.wait_for_request(3).await, FX_DISABLED_INTERVAL);
        assert_eq!(calls.load(Ordering::Acquire), 0);
        cancellation.cancel();
        worker.await.unwrap();
    }

    #[tokio::test]
    async fn two_instances_and_restart_replay_one_observation_per_local_day() {
        let database = TestDatabase::new_sqlite_default("r76-fx-worker-instances.sqlite").await;
        let (first, _) = service(&database, vec![Ok(automatic(100, 24, 'e'))]);
        let (second, _) = service(&database, vec![Ok(automatic(200, 24, 'e'))]);
        let (left, right) =
            tokio::join!(first.refresh(100, date(24)), second.refresh(200, date(24)),);
        let created = [left.unwrap(), right.unwrap()]
            .into_iter()
            .map(|outcome| match outcome {
                FxAutomaticRefreshOutcome::Succeeded { result } => result.created,
                _ => panic!("both service instances should succeed"),
            })
            .filter(|created| *created)
            .count();
        assert_eq!(created, 1);

        let (restarted, _) = service(&database, vec![Ok(automatic(300, 24, 'e'))]);
        let FxAutomaticRefreshOutcome::Succeeded { result } =
            restarted.refresh(300, date(24)).await.unwrap()
        else {
            panic!("restart refresh should replay the current local-day observation");
        };
        assert!(!result.created);
        assert_eq!(result.source_state.last_success_at, Some(300));
    }
}
