use chrono::NaiveDate;
use cyder_database::TestDatabase;
use cyder_domain::fx::FxRatio;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicI64, AtomicUsize},
};
use tokio::sync::{Notify, Semaphore};

use super::provider::FxProviderError;
use super::{FxRateFetcher, FxRateService, FxRateServiceError, FxRefreshOutcome};
use async_trait::async_trait;
use cyder_database::fx_rate::FxRateRepository as Repository;
use cyder_domain::fx::{FxFactCandidate, FxRefreshErrorCode};
use reqwest::Client;
use std::sync::{Arc, Mutex, atomic::Ordering};

const NOW: i64 = 1_900_000_000_000;
fn candidate(n: i64, date: &str) -> FxFactCandidate {
    let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
    FxFactCandidate::ecb(
        date,
        FxRatio::try_new(1, 1).unwrap(),
        date,
        FxRatio::try_new(n, 1).unwrap(),
    )
    .unwrap()
}
struct QueueFetcher {
    responses: Mutex<VecDeque<Result<FxFactCandidate, FxProviderError>>>,
    calls: AtomicUsize,
}
#[async_trait]
impl FxRateFetcher for QueueFetcher {
    async fn fetch(&self, _: Arc<Client>, _: i64) -> Result<FxFactCandidate, FxProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("mock response")
    }
}
struct BlockingFetcher {
    entered: Notify,
    release: Semaphore,
    calls: AtomicUsize,
    fail: bool,
}
#[async_trait]
impl FxRateFetcher for BlockingFetcher {
    async fn fetch(&self, _: Arc<Client>, _: i64) -> Result<FxFactCandidate, FxProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.entered.notify_one();
        self.release.acquire().await.unwrap().forget();
        if self.fail {
            Err(FxProviderError::Timeout)
        } else {
            Ok(candidate(8, "2026-10-21"))
        }
    }
}
fn service(
    db: &TestDatabase,
    fetcher: Arc<dyn FxRateFetcher>,
    clock: Arc<AtomicI64>,
) -> Arc<FxRateService> {
    Arc::new(FxRateService::with_fetcher(
        db.runtime(),
        Arc::new(Client::new()),
        fetcher,
        Arc::new(move || clock.load(Ordering::SeqCst)),
    ))
}
async fn entered(fetcher: &BlockingFetcher) {
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        fetcher.entered.notified(),
    )
    .await
    .unwrap();
}
fn blocking(fail: bool) -> Arc<BlockingFetcher> {
    Arc::new(BlockingFetcher {
        entered: Notify::new(),
        release: Semaphore::new(0),
        calls: AtomicUsize::new(0),
        fail,
    })
}

#[tokio::test]
async fn offline_refresh_keeps_the_committed_preset_available_for_dispatch() {
    let db = TestDatabase::new_sqlite_default("native-fx-preset-offline.sqlite").await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let fetcher = Arc::new(QueueFetcher {
        responses: Mutex::new([Err(FxProviderError::Timeout)].into()),
        calls: AtomicUsize::new(0),
    });
    let fx = service(&db, fetcher.clone(), clock.clone());
    fx.state().await.unwrap();
    let (_, preset) = fx.freeze().await.unwrap();
    assert_eq!(preset.candidate(), &FxFactCandidate::preset());
    let FxRefreshOutcome::Failed { error_code, state } = fx.refresh().await.unwrap() else {
        panic!("offline refresh");
    };
    assert_eq!(error_code, FxRefreshErrorCode::FetchTimeout);
    assert_eq!(state.control.current(), Some(&preset));
    assert_eq!(state.control.pair().revision(), 0);
    assert_eq!(state.refresh.last_attempt_at(), Some(NOW));
    assert_eq!(state.refresh.last_success_at(), None);
    assert_eq!(fx.freeze().await.unwrap().1, preset);
    assert_eq!(
        Repository::list(&db, None, 10).await.unwrap().items,
        [preset.clone()]
    );
    let restarted = service(&db, fetcher.clone(), clock);
    assert_eq!(restarted.state().await.unwrap().refresh, Default::default());
    assert_eq!(restarted.freeze().await.unwrap().1, preset);
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 1);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn same_value_date_change_updates_only_process_success_and_restart_has_no_fetch_history() {
    let db = TestDatabase::new_sqlite_default("native-fx-process.sqlite").await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let fetcher = Arc::new(QueueFetcher {
        responses: Mutex::new(
            [
                Ok(candidate(7, "2026-10-19")),
                Ok(candidate(7, "2026-10-20")),
                Err(FxProviderError::Timeout),
            ]
            .into(),
        ),
        calls: AtomicUsize::new(0),
    });
    let fx = service(&db, fetcher.clone(), clock.clone());
    let initial = fx.state().await.unwrap();
    let preset = initial.control.current().unwrap().clone();
    assert_eq!(preset.candidate(), &FxFactCandidate::preset());
    assert_eq!(initial.refresh, Default::default());
    let FxRefreshOutcome::Succeeded {
        result: first,
        state: first_state,
    } = fx.refresh().await.unwrap()
    else {
        panic!("first publish")
    };
    assert!(first.created);
    let fact = first.state.current().unwrap().clone();
    assert_eq!(fact.effective_at(), NOW);
    assert_eq!(first_state.refresh.last_success_at(), Some(NOW));
    clock.store(NOW + 10, Ordering::SeqCst);
    let FxRefreshOutcome::Succeeded {
        result: second,
        state,
    } = fx.refresh().await.unwrap()
    else {
        panic!("same-value fetch")
    };
    assert!(!second.created && !second.changed);
    assert_eq!(second.state, first.state);
    assert_eq!(state.refresh.last_attempt_at(), Some(NOW + 10));
    assert_eq!(state.refresh.last_success_at(), Some(NOW + 10));
    assert_eq!(
        state
            .control
            .current()
            .unwrap()
            .candidate()
            .provider_date()
            .unwrap()
            .to_string(),
        "2026-10-19"
    );
    clock.store(NOW + 20, Ordering::SeqCst);
    let FxRefreshOutcome::Failed { error_code, state } = fx.refresh().await.unwrap() else {
        panic!("fetch failure")
    };
    assert_eq!(error_code, FxRefreshErrorCode::FetchTimeout);
    assert_eq!(state.control, first.state);
    assert_eq!(state.refresh.last_success_at(), Some(NOW + 10));
    assert_eq!(state.refresh.last_attempt_at(), Some(NOW + 20));
    assert_eq!(
        state.refresh.last_error_code(),
        Some(FxRefreshErrorCode::FetchTimeout)
    );
    assert_eq!(
        Repository::list(&db, None, 200).await.unwrap().items,
        [fact.clone(), preset]
    );
    let restarted = service(&db, fetcher.clone(), clock.clone())
        .state()
        .await
        .unwrap();
    assert_eq!(restarted.control, first.state);
    assert_eq!(
        restarted.refresh,
        Default::default(),
        "no database fact timestamp is a current-process fetch success"
    );
    clock.store(NOW + 30, Ordering::SeqCst);
    let saved = fx
        .manual(
            state.control.pair(),
            FxFactCandidate::manual(FxRatio::try_new(7, 1).unwrap(), None).unwrap(),
        )
        .await
        .unwrap();
    assert!(saved.created);
    assert!(!saved.state.automatic_enabled());
    assert!(matches!(
        fx.refresh().await.unwrap(),
        FxRefreshOutcome::Disabled { .. }
    ));
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 3);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn one_fetch_is_adopted_after_validation_and_a_busy_attempt_is_neutral() {
    let db = TestDatabase::new_sqlite_default("native-fx-inflight.sqlite").await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let fetcher = blocking(false);
    let fx = service(&db, fetcher.clone(), clock.clone());
    let owner = fx.clone();
    let task = tokio::spawn(async move { owner.refresh().await });
    entered(&fetcher).await;
    let before = fx.process_status();
    assert!(matches!(
        fx.refresh().await.unwrap_err(),
        FxRateServiceError::RefreshInProgress
    ));
    assert_eq!(fx.process_status(), before);
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 1);
    clock.store(NOW + 7, Ordering::SeqCst);
    fetcher.release.add_permits(1);
    let FxRefreshOutcome::Succeeded { result, state } = task.await.unwrap().unwrap() else {
        panic!("validated result")
    };
    assert_eq!(result.state.current().unwrap().effective_at(), NOW + 7);
    assert_eq!(state.refresh.last_attempt_at(), Some(NOW));
    assert_eq!(state.refresh.last_success_at(), Some(NOW + 7));
    assert_eq!(
        state.control.pair().revision(),
        0,
        "fetch history never increments the toggle revision"
    );
    db.runtime().close_and_drain().await;
}

async fn stale_result(fail: bool) {
    let db = TestDatabase::new_sqlite_default(if fail {
        "native-fx-stale-failure.sqlite"
    } else {
        "native-fx-stale-success.sqlite"
    })
    .await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let fetcher = blocking(fail);
    let fx = service(&db, fetcher.clone(), clock.clone());
    let owner = fx.clone();
    let task = tokio::spawn(async move { owner.refresh().await });
    entered(&fetcher).await;
    clock.store(NOW + 1, Ordering::SeqCst);
    let expected = fx.state().await.unwrap().control.pair();
    let saved = fx
        .manual(
            expected,
            FxFactCandidate::manual(FxRatio::try_new(7, 1).unwrap(), Some("operator override"))
                .unwrap(),
        )
        .await
        .unwrap();
    clock.store(NOW + 5, Ordering::SeqCst);
    fetcher.release.add_permits(1);
    let FxRefreshOutcome::Discarded { state } = task.await.unwrap().unwrap() else {
        panic!("in-flight result must be discarded")
    };
    assert_eq!(state.control, saved.state);
    assert_eq!(state.refresh.last_success_at(), None);
    assert_eq!(state.refresh.last_error_code(), None);
    assert_eq!(
        Repository::list(&db, None, 200).await.unwrap().items.len(),
        2
    );
    assert!(matches!(
        fx.refresh().await.unwrap(),
        FxRefreshOutcome::Disabled { .. }
    ));
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 1);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn manual_save_discards_a_late_success() {
    stale_result(false).await
}
#[tokio::test]
async fn manual_save_discards_a_late_failure() {
    stale_result(true).await
}

#[tokio::test]
async fn cancellation_releases_single_flight_without_claiming_success() {
    let db = TestDatabase::new_sqlite_default("native-fx-cancel.sqlite").await;
    let clock = Arc::new(AtomicI64::new(NOW));
    let fetcher = blocking(false);
    let fx = service(&db, fetcher.clone(), clock.clone());
    let owner = fx.clone();
    let task = tokio::spawn(async move { owner.refresh().await });
    entered(&fetcher).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(fx.process_status().last_success_at(), None);
    let state = fx.state().await.unwrap();
    assert_eq!(
        state.control.current().unwrap().candidate(),
        &FxFactCandidate::preset()
    );
    clock.store(NOW + 1, Ordering::SeqCst);
    let owner = fx.clone();
    let task = tokio::spawn(async move { owner.refresh().await });
    entered(&fetcher).await;
    clock.store(NOW + 4, Ordering::SeqCst);
    fetcher.release.add_permits(1);
    assert!(matches!(
        task.await.unwrap().unwrap(),
        FxRefreshOutcome::Succeeded { .. }
    ));
    assert_eq!(fx.process_status().last_attempt_at(), Some(NOW + 1));
    assert_eq!(fx.process_status().last_success_at(), Some(NOW + 4));
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        Repository::list(&db, None, 200).await.unwrap().items.len(),
        2
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn database_failure_is_an_error_without_fetch_or_fabricated_missing_state() {
    let db = TestDatabase::new_sqlite_default("native-fx-unavailable.sqlite").await;
    let fetcher = Arc::new(QueueFetcher {
        responses: Mutex::new(VecDeque::new()),
        calls: AtomicUsize::new(0),
    });
    let fx = service(&db, fetcher.clone(), Arc::new(AtomicI64::new(NOW)));
    db.runtime().close_and_drain().await;
    assert!(matches!(
        fx.state().await.unwrap_err(),
        FxRateServiceError::Repository(_)
    ));
    assert!(matches!(
        fx.refresh().await.unwrap_err(),
        FxRateServiceError::Repository(_)
    ));
    assert_eq!(fetcher.calls.load(Ordering::SeqCst), 0);
    assert_eq!(fx.process_status(), Default::default());
}
