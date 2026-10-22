use super::*;
use crate::service::{
    fx_rate::{FxRateFetcher, provider::FxProviderError},
    lifecycle::{TaskFailureCategory, TaskId, TaskState, TaskSupervisor},
};
use async_trait::async_trait;
use chrono::NaiveDate;
use cyder_database::{TestDatabase, fx_rate::v2::FxRateRepositoryV2 as Repository};
use cyder_domain::fx::{
    FxRatio,
    v2::{FxFactCandidateV2, FxSourceV2},
};
use reqwest::Client;
use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicI64, AtomicUsize, Ordering},
    },
};
use tokio::sync::{Notify, Semaphore};

const NOW: i64 = 1_900_000_000_000;
struct TestClock(AtomicI64);
impl TestClock {
    fn new() -> Self {
        Self(AtomicI64::new(NOW))
    }
    fn set(&self, at: i64) {
        self.0.store(at, Ordering::Release)
    }
}
impl FxRateWorkerClock for TestClock {
    fn now_ms(&self) -> i64 {
        self.0.load(Ordering::Acquire)
    }
}
struct TestSleeper {
    requested: Mutex<Vec<Duration>>,
    notify: Notify,
    releases: Semaphore,
}
impl Default for TestSleeper {
    fn default() -> Self {
        Self {
            requested: Mutex::new(Vec::new()),
            notify: Notify::new(),
            releases: Semaphore::new(0),
        }
    }
}
impl TestSleeper {
    async fn wait(&self, index: usize) -> Duration {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let notified = self.notify.notified();
                if let Some(delay) = self.requested.lock().unwrap().get(index - 1).copied() {
                    return delay;
                }
                notified.await;
            }
        })
        .await
        .expect("FX worker completion receipt")
    }
    fn release(&self) {
        self.releases.add_permits(1)
    }
}
#[async_trait]
impl FxRateWorkerSleeper for TestSleeper {
    async fn sleep(&self, delay: Duration) {
        self.requested.lock().unwrap().push(delay);
        self.notify.notify_waiters();
        self.releases.acquire().await.unwrap().forget();
    }
}
struct QueueFetcher {
    calls: AtomicUsize,
    responses: Mutex<VecDeque<Result<FxFactCandidateV2, FxProviderError>>>,
}
#[async_trait]
impl FxRateFetcher for QueueFetcher {
    async fn fetch(&self, _: Arc<Client>, _: i64) -> Result<FxFactCandidateV2, FxProviderError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("bounded fixture response")
    }
}
fn automatic(day: u32) -> FxFactCandidateV2 {
    let d = NaiveDate::from_ymd_opt(2026, 10, day).unwrap();
    FxFactCandidateV2::ecb(
        d,
        FxRatio::try_new(1, 1).unwrap(),
        d,
        FxRatio::try_new(7, 1).unwrap(),
    )
    .unwrap()
}
fn service(
    db: &TestDatabase,
    responses: Vec<Result<FxFactCandidateV2, FxProviderError>>,
    clock: Arc<TestClock>,
) -> (Arc<FxRateService>, Arc<QueueFetcher>) {
    let fetcher = Arc::new(QueueFetcher {
        calls: AtomicUsize::new(0),
        responses: Mutex::new(responses.into()),
    });
    (
        Arc::new(FxRateService::with_fetcher(
            db.runtime(),
            Arc::new(Client::new()),
            fetcher.clone(),
            Arc::new(move || clock.now_ms()),
        )),
        fetcher,
    )
}
fn supervisor() -> (Arc<TaskSupervisor>, TaskReporter) {
    let supervisor = TaskSupervisor::new();
    let reporter = supervisor
        .register(TaskId::FxRateRefresh, TaskId::FxRateRefresh.policy(), true)
        .unwrap();
    assert!(reporter.entered_run_body());
    (supervisor, reporter)
}

#[tokio::test]
async fn worker_ticks_immediately_then_daily_and_shutdown_cancels_sleep() {
    let db = TestDatabase::new_sqlite_default("phase2-fx-worker-daily.sqlite").await;
    let clock = Arc::new(TestClock::new());
    let (fx, calls) = service(
        &db,
        vec![Ok(automatic(19)), Ok(automatic(20))],
        clock.clone(),
    );
    let sleeper = Arc::new(TestSleeper::default());
    let cancel = CancellationToken::new();
    let worker = tokio::spawn(run_fx_rate_worker_with_clock(
        fx.clone(),
        cancel.clone(),
        clock.clone(),
        sleeper.clone(),
        Default::default(),
    ));
    assert_eq!(sleeper.wait(1).await, FX_SUCCESS_INTERVAL);
    assert_eq!(calls.calls.load(Ordering::Acquire), 1);
    clock.set(NOW + 86_400_000);
    sleeper.release();
    assert_eq!(sleeper.wait(2).await, FX_SUCCESS_INTERVAL);
    assert_eq!(calls.calls.load(Ordering::Acquire), 2);
    assert_eq!(
        Repository::list(&db, None, 200).await.unwrap().items.len(),
        1,
        "provider date alone does not create another fact"
    );
    cancel.cancel();
    tokio::time::timeout(Duration::from_secs(1), worker)
        .await
        .unwrap()
        .unwrap();
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn worker_retries_at_one_two_four_and_six_hour_cap_then_resets() {
    let db = TestDatabase::new_sqlite_default("phase2-fx-worker-backoff.sqlite").await;
    let clock = Arc::new(TestClock::new());
    let (fx, calls) = service(
        &db,
        vec![Err(FxProviderError::Transport); 5]
            .into_iter()
            .chain([Ok(automatic(20))])
            .collect(),
        clock.clone(),
    );
    let sleeper = Arc::new(TestSleeper::default());
    let cancel = CancellationToken::new();
    let (owner, reporter) = supervisor();
    let worker = tokio::spawn(run_fx_rate_worker_inner(
        fx.clone(),
        cancel.clone(),
        clock.clone(),
        sleeper.clone(),
        Default::default(),
        Some(reporter),
    ));
    for (index, delay) in [
        FX_FAILURE_BACKOFF[0],
        FX_FAILURE_BACKOFF[1],
        FX_FAILURE_BACKOFF[2],
        FX_FAILURE_BACKOFF[3],
        FX_FAILURE_BACKOFF[3],
        FX_SUCCESS_INTERVAL,
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(sleeper.wait(index + 1).await, delay);
        assert_eq!(calls.calls.load(Ordering::Acquire), index + 1);
        if index < 5 {
            assert_eq!(
                owner.snapshot().tasks[TaskId::FxRateRefresh.index()].state,
                TaskState::Degraded
            );
            clock.set(NOW + (index as i64 + 1) * 1000);
            sleeper.release();
        }
    }
    let state = fx.state().await.unwrap();
    assert_eq!(state.refresh.last_success_at(), Some(NOW + 5000));
    assert!(state.refresh.last_error_code().is_none());
    let task = owner.snapshot().tasks[TaskId::FxRateRefresh.index()];
    assert_eq!(task.state, TaskState::Running);
    assert_eq!(task.failure_counts.get(TaskFailureCategory::TickFailed), 5);
    cancel.cancel();
    worker.await.unwrap();
    db.runtime().close_and_drain().await;
}
struct BlockingFetcher {
    entered: Notify,
    release: Semaphore,
    calls: AtomicUsize,
}
#[async_trait]
impl FxRateFetcher for BlockingFetcher {
    async fn fetch(&self, _: Arc<Client>, _: i64) -> Result<FxFactCandidateV2, FxProviderError> {
        self.calls.fetch_add(1, Ordering::Acquire);
        self.entered.notify_one();
        self.release.acquire().await.unwrap().forget();
        Ok(automatic(20))
    }
}
#[tokio::test]
async fn refresh_in_progress_is_neutral_and_preserves_supervisor_state_and_time() {
    let db = TestDatabase::new_sqlite_default("phase2-fx-worker-neutral.sqlite").await;
    let clock = Arc::new(TestClock::new());
    let fetcher = Arc::new(BlockingFetcher {
        entered: Notify::new(),
        release: Semaphore::new(0),
        calls: AtomicUsize::new(0),
    });
    let time = clock.clone();
    let fx = Arc::new(FxRateService::with_fetcher(
        db.runtime(),
        Arc::new(Client::new()),
        fetcher.clone(),
        Arc::new(move || time.now_ms()),
    ));
    let first = fx.clone();
    let refresh = tokio::spawn(async move { first.refresh().await });
    tokio::time::timeout(Duration::from_secs(5), fetcher.entered.notified())
        .await
        .unwrap();
    let sleeper = Arc::new(TestSleeper::default());
    let cancel = CancellationToken::new();
    let (owner, reporter) = supervisor();
    let worker = tokio::spawn(run_fx_rate_worker_inner(
        fx.clone(),
        cancel.clone(),
        clock.clone(),
        sleeper.clone(),
        Default::default(),
        Some(reporter),
    ));
    assert_eq!(sleeper.wait(1).await, FX_FAILURE_BACKOFF[0]);
    let task = owner.snapshot().tasks[TaskId::FxRateRefresh.index()];
    assert_eq!(task.state, TaskState::Running);
    assert!(
        task.last_success_at.is_none()
            && task.last_failure_at.is_none()
            && task.failure_category.is_none()
    );
    assert_eq!(fetcher.calls.load(Ordering::Acquire), 1);
    fetcher.release.add_permits(2);
    assert!(matches!(
        refresh.await.unwrap().unwrap(),
        FxRefreshOutcome::Succeeded { .. }
    ));
    clock.set(NOW + 1000);
    sleeper.release();
    assert_eq!(sleeper.wait(2).await, FX_SUCCESS_INTERVAL);
    let task = owner.snapshot().tasks[TaskId::FxRateRefresh.index()];
    assert_eq!(task.state, TaskState::Running);
    assert!(task.last_success_at.is_some());
    assert!(task.last_failure_at.is_none());
    cancel.cancel();
    worker.await.unwrap();
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn disabled_and_manual_override_ticks_never_fetch() {
    let db = TestDatabase::new_sqlite_default("phase2-fx-worker-disabled.sqlite").await;
    let clock = Arc::new(TestClock::new());
    let (fx, calls) = service(&db, vec![], clock.clone());
    let state = fx.state().await.unwrap();
    let off = fx.toggle(state.control.pair(), false).await.unwrap();
    let sleeper = Arc::new(TestSleeper::default());
    let cancel = CancellationToken::new();
    let worker = tokio::spawn(run_fx_rate_worker_with_clock(
        fx.clone(),
        cancel.clone(),
        clock.clone(),
        sleeper.clone(),
        Default::default(),
    ));
    assert_eq!(sleeper.wait(1).await, FX_DISABLED_INTERVAL);
    clock.set(NOW + 1);
    let manual = fx
        .manual(
            off.state.pair(),
            FxFactCandidateV2::manual(FxRatio::try_new(8, 1).unwrap(), Some("operator fallback"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        manual.state.pair().revision(),
        off.state.pair().revision(),
        "fact adoption does not change an already disabled switch"
    );
    for n in 2..=3 {
        sleeper.release();
        assert_eq!(sleeper.wait(n).await, FX_DISABLED_INTERVAL)
    }
    assert_eq!(calls.calls.load(Ordering::Acquire), 0);
    assert_eq!(
        fx.state()
            .await
            .unwrap()
            .control
            .current()
            .unwrap()
            .candidate()
            .source(),
        FxSourceV2::Manual
    );
    cancel.cancel();
    worker.await.unwrap();
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn two_instances_and_restart_reuse_current_value_without_persisted_fetch_history() {
    let db = TestDatabase::new_sqlite_default("phase2-fx-worker-instances.sqlite").await;
    let clock = Arc::new(TestClock::new());
    let (first, _) = service(&db, vec![Ok(automatic(19))], clock.clone());
    let (second, _) = service(&db, vec![Ok(automatic(19))], clock.clone());
    let (a, b) = tokio::join!(first.refresh(), second.refresh());
    let created = [a.unwrap(), b.unwrap()]
        .into_iter()
        .map(|o| match o {
            FxRefreshOutcome::Succeeded { result, .. } => usize::from(result.created),
            FxRefreshOutcome::Discarded { .. } => 0,
            _ => panic!("concurrent fetch outcome"),
        })
        .sum::<usize>();
    assert_eq!(created, 1);
    clock.set(NOW + 100);
    let (restarted, _) = service(&db, vec![Ok(automatic(21))], clock.clone());
    assert_eq!(restarted.process_status(), Default::default());
    let FxRefreshOutcome::Succeeded { result, state } = restarted.refresh().await.unwrap() else {
        panic!("new process refresh")
    };
    assert!(!result.created);
    assert_eq!(state.refresh.last_success_at(), Some(NOW + 100));
    assert_eq!(result.state.current().unwrap().effective_at(), NOW);
    assert_eq!(
        Repository::list(&db, None, 200).await.unwrap().items.len(),
        1
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn invalid_clock_never_fetches_or_manufactures_a_zero_attempt() {
    let db = TestDatabase::new_sqlite_default("phase2-fx-worker-clock.sqlite").await;
    let clock = Arc::new(TestClock::new());
    clock.set(-1);
    let (fx, calls) = service(&db, vec![Ok(automatic(20))], clock.clone());
    let sleeper = Arc::new(TestSleeper::default());
    let cancel = CancellationToken::new();
    let (owner, reporter) = supervisor();
    let worker = tokio::spawn(run_fx_rate_worker_inner(
        fx.clone(),
        cancel.clone(),
        clock.clone(),
        sleeper.clone(),
        Default::default(),
        Some(reporter),
    ));
    assert_eq!(sleeper.wait(1).await, FX_FAILURE_BACKOFF[0]);
    assert_eq!(calls.calls.load(Ordering::Acquire), 0);
    assert_eq!(fx.process_status(), Default::default());
    assert_eq!(
        owner.snapshot().tasks[TaskId::FxRateRefresh.index()].state,
        TaskState::Degraded
    );
    clock.set(NOW);
    sleeper.release();
    assert_eq!(sleeper.wait(2).await, FX_SUCCESS_INTERVAL);
    cancel.cancel();
    worker.await.unwrap();
    db.runtime().close_and_drain().await;
}
