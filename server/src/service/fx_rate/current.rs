//! Current29 immutable FX workflow and process-owned refresh status.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use async_trait::async_trait;
use chrono::Utc;
use cyder_database::{
    fx_rate::{FxMutationResult, FxRateRepository as Repository, FxRateRepositoryError},
    runtime::DatabaseRuntime,
};
use cyder_domain::fx::{
    FxAutomaticAttempt, FxControlState, FxError, FxFactCandidate, FxRateFact, FxRefreshErrorCode,
    FxRefreshStatus, FxStatePair,
};
use reqwest::Client;
use thiserror::Error;

use super::{
    coordination::{FxCoordination, FxSnapshotError},
    provider::FxProviderError,
    providers::ecb::{EcbRateProvider, parse_ecb_candidate},
};

#[async_trait]
pub(crate) trait FxRateFetcher: Send + Sync {
    async fn fetch(
        &self,
        client: Arc<Client>,
        attempted_at: i64,
    ) -> Result<FxFactCandidate, FxProviderError>;
}

#[async_trait]
impl FxRateFetcher for EcbRateProvider {
    async fn fetch(
        &self,
        client: Arc<Client>,
        attempted_at: i64,
    ) -> Result<FxFactCandidate, FxProviderError> {
        parse_ecb_candidate(&self.fetch_body(&client).await?, attempted_at)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxRateState {
    pub control: FxControlState,
    pub refresh: FxRefreshStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FxRefreshOutcome {
    Disabled {
        state: FxRateState,
    },
    Discarded {
        state: FxRateState,
    },
    Succeeded {
        result: FxMutationResult,
        state: FxRateState,
    },
    Failed {
        error_code: FxRefreshErrorCode,
        state: FxRateState,
    },
}

#[derive(Debug, Error)]
pub enum FxRateServiceError {
    #[error(transparent)]
    Repository(#[from] FxRateRepositoryError),
    #[error(transparent)]
    Domain(#[from] FxError),
    #[error("FX automatic refresh is already in progress")]
    RefreshInProgress,
    #[error("FX state or owned operation is unavailable")]
    Unavailable,
}

#[derive(Clone)]
pub struct FxRateService {
    database: Arc<DatabaseRuntime>,
    client: Arc<Client>,
    fetcher: Arc<dyn FxRateFetcher>,
    in_progress: Arc<AtomicBool>,
    status: Arc<Mutex<FxRefreshStatus>>,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    coordination: Arc<FxCoordination>,
    #[cfg(test)]
    lose_committed_reply: Arc<AtomicBool>,
    #[cfg(test)]
    recovery_gate: Arc<Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>>,
}

enum FxMutation {
    Manual(FxStatePair, FxFactCandidate),
    Toggle(FxStatePair, bool),
    Automatic(FxAutomaticAttempt, FxFactCandidate, i64),
}

struct RefreshGuard {
    in_progress: Arc<AtomicBool>,
    status: Arc<Mutex<FxRefreshStatus>>,
    attempted_at: i64,
}
impl Drop for RefreshGuard {
    fn drop(&mut self) {
        // A cancelled fetch cannot leave the service stuck in flight. This is
        // a process-only transition; a completed attempt is already finished.
        let _ = self
            .status
            .lock()
            .expect("FX status mutex")
            .discarded(self.attempted_at);
        self.in_progress.store(false, Ordering::Release);
    }
}

impl FxRateService {
    pub fn new(database: Arc<DatabaseRuntime>, client: Arc<Client>) -> Self {
        Self {
            database,
            client,
            fetcher: Arc::new(EcbRateProvider::new()),
            in_progress: Arc::new(AtomicBool::new(false)),
            status: Arc::new(Mutex::new(Default::default())),
            clock: Arc::new(|| Utc::now().timestamp_millis()),
            coordination: Arc::new(FxCoordination::default()),
            #[cfg(test)]
            lose_committed_reply: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            recovery_gate: Arc::new(Mutex::new(None)),
        }
    }
    #[cfg(test)]
    pub(crate) fn with_fetcher(
        database: Arc<DatabaseRuntime>,
        client: Arc<Client>,
        fetcher: Arc<dyn FxRateFetcher>,
        clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Self {
        Self {
            fetcher,
            clock,
            ..Self::new(database, client)
        }
    }
    #[cfg(test)]
    pub(crate) fn pause_next_recovery_for_test(
        &self,
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
    ) {
        *self.recovery_gate.lock().unwrap() = Some((entered, release));
    }
    #[cfg(test)]
    pub(crate) fn lose_next_committed_reply_for_test(&self) {
        self.lose_committed_reply.store(true, Ordering::SeqCst);
    }
    #[cfg(test)]
    pub(crate) fn with_clock(mut self, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }
    pub(crate) fn now_ms(&self) -> i64 {
        (self.clock)()
    }
    pub(crate) fn process_status(&self) -> FxRefreshStatus {
        self.status.lock().expect("FX status mutex").clone()
    }
    pub(crate) async fn state(&self) -> Result<FxRateState, FxRateServiceError> {
        let service = self.clone();
        self.coordination
            .owned(async move { service.recover_owned().await })
            .await
            .map_err(|_| FxRateServiceError::Unavailable)?
    }
    async fn recover_owned(&self) -> Result<FxRateState, FxRateServiceError> {
        let mut published = self.coordination.published.write().await;
        *published = None;
        let control = Repository::control(&self.database).await?;
        self.coordination
            .publish(&mut published, Some(control.clone()))
            .map_err(|_| FxRateServiceError::Unavailable)?;
        Ok(self.snapshot(control))
    }
    pub(crate) async fn freeze(&self) -> Result<(i64, FxRateFact), FxSnapshotError> {
        self.coordination.freeze(|| self.now_ms()).await
    }
    pub(crate) async fn current_snapshot(
        &self,
    ) -> Result<(i64, Option<FxRateFact>), FxSnapshotError> {
        let published = self.coordination.published.read().await;
        let now = self.now_ms();
        let control = published.as_ref().ok_or(FxSnapshotError::Unavailable)?;
        if control
            .current()
            .is_some_and(|fact| fact.effective_at() > now)
        {
            return Err(FxSnapshotError::ClockRollback);
        }
        Ok((now, control.current().cloned()))
    }
    pub(crate) fn stop_writes(&self) {
        self.coordination.stop_writes();
    }
    pub(crate) async fn close_and_drain_until(&self, deadline: tokio::time::Instant) -> bool {
        self.coordination.close_and_drain_until(deadline).await
    }
    fn snapshot(&self, control: FxControlState) -> FxRateState {
        FxRateState {
            control,
            refresh: self.process_status(),
        }
    }

    pub(crate) async fn manual(
        &self,
        expected: FxStatePair,
        target: FxFactCandidate,
    ) -> Result<FxMutationResult, FxRateServiceError> {
        let service = self.clone();
        self.coordination
            .owned(async move {
                service
                    .mutate_owned(FxMutation::Manual(expected, target))
                    .await
                    .map(|(result, _)| result)
            })
            .await
            .map_err(|_| FxRateServiceError::Unavailable)?
    }
    pub(crate) async fn toggle(
        &self,
        expected: FxStatePair,
        enabled: bool,
    ) -> Result<FxMutationResult, FxRateServiceError> {
        let service = self.clone();
        self.coordination
            .owned(async move {
                service
                    .mutate_owned(FxMutation::Toggle(expected, enabled))
                    .await
                    .map(|(result, _)| result)
            })
            .await
            .map_err(|_| FxRateServiceError::Unavailable)?
    }
    async fn mutate_owned(
        &self,
        mutation: FxMutation,
    ) -> Result<(FxMutationResult, i64), FxRateServiceError> {
        let mut published = self.coordination.published.write().await;
        let adopted_at = self.now_ms();
        if let FxMutation::Automatic(_, _, attempted_at) = &mutation {
            if adopted_at < *attempted_at {
                return Err(FxError::InvalidRefreshTransition.into());
            }
        }
        // A panic or an uncertain DB reply must never expose a stale trusted state.
        *published = None;
        let result = match mutation {
            FxMutation::Manual(expected, target) => {
                Repository::manual(&self.database, expected, target, adopted_at).await
            }
            FxMutation::Toggle(expected, enabled) => {
                Repository::toggle(&self.database, expected, enabled, adopted_at).await
            }
            FxMutation::Automatic(attempt, candidate, _) => {
                Repository::publish_automatic(&self.database, attempt, candidate, adopted_at).await
            }
        };
        #[cfg(test)]
        let result = if result.is_ok() && self.lose_committed_reply.swap(false, Ordering::SeqCst) {
            Err(FxRateRepositoryError::Persistence(
                cyder_database::error::PersistenceError::ResultChannelClosed,
            ))
        } else {
            result
        };
        match &result {
            Ok(result) => self
                .coordination
                .publish(&mut published, Some(result.state.clone()))
                .map_err(|_| FxRateServiceError::Unavailable)?,
            Err(_) => {
                #[cfg(test)]
                {
                    let gate = self.recovery_gate.lock().unwrap().take();
                    if let Some((entered, release)) = gate {
                        entered.notify_one();
                        release.notified().await;
                    }
                }
                let recovered = Repository::control(&self.database).await.ok();
                self.coordination
                    .publish(&mut published, recovered)
                    .map_err(|_| FxRateServiceError::Unavailable)?;
            }
        }
        result
            .map(|result| (result, adopted_at))
            .map_err(Into::into)
    }
    pub(crate) async fn refresh(&self) -> Result<FxRefreshOutcome, FxRateServiceError> {
        self.refresh_at((self.clock)()).await
    }
    pub(crate) async fn refresh_at(
        &self,
        attempted_at: i64,
    ) -> Result<FxRefreshOutcome, FxRateServiceError> {
        let control = self.state().await?.control;
        if !control.automatic_enabled() {
            return Ok(FxRefreshOutcome::Disabled {
                state: self.snapshot(control),
            });
        }
        let attempt = control.begin_automatic()?;
        self.in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| FxRateServiceError::RefreshInProgress)?;
        let guard = RefreshGuard {
            in_progress: self.in_progress.clone(),
            status: self.status.clone(),
            attempted_at,
        };
        self.status
            .lock()
            .expect("FX status mutex")
            .begin(attempted_at)?;
        let fetched = self.fetcher.fetch(self.client.clone(), attempted_at).await;
        let service = self.clone();
        self.coordination
            .owned(async move {
                let _guard = guard;
                service.finish_refresh(attempt, fetched, attempted_at).await
            })
            .await
            .map_err(|_| FxRateServiceError::Unavailable)?
    }
    async fn finish_refresh(
        &self,
        attempt: FxAutomaticAttempt,
        fetched: Result<FxFactCandidate, FxProviderError>,
        attempted_at: i64,
    ) -> Result<FxRefreshOutcome, FxRateServiceError> {
        let adopted_at = self.now_ms();
        if adopted_at < attempted_at {
            return Err(FxError::InvalidRefreshTransition.into());
        }
        match fetched {
            Ok(candidate) => {
                let (result, adopted_at) = match self
                    .mutate_owned(FxMutation::Automatic(attempt, candidate, attempted_at))
                    .await
                {
                    Ok(result) => result,
                    Err(error) => {
                        self.status
                            .lock()
                            .expect("FX status mutex")
                            .failed(adopted_at, FxRefreshErrorCode::Persistence)?;
                        return Err(error.into());
                    }
                };
                if result.discarded {
                    self.status
                        .lock()
                        .expect("FX status mutex")
                        .discarded(adopted_at)?;
                    return Ok(FxRefreshOutcome::Discarded {
                        state: self.snapshot(result.state),
                    });
                }
                self.status
                    .lock()
                    .expect("FX status mutex")
                    .succeeded(adopted_at)?;
                crate::info_event!(
                    "fx.automatic_refresh_succeeded",
                    provider = "ecb",
                    outcome = if result.created { "created" } else { "reused" }
                );
                Ok(FxRefreshOutcome::Succeeded {
                    state: self.snapshot(result.state.clone()),
                    result,
                })
            }
            Err(error) => {
                let current = match self
                    .coordination
                    .published
                    .read()
                    .await
                    .clone()
                    .ok_or(FxRateServiceError::Unavailable)
                {
                    Ok(current) => current,
                    Err(error) => {
                        self.status
                            .lock()
                            .expect("FX status mutex")
                            .failed(adopted_at, FxRefreshErrorCode::Persistence)?;
                        return Err(error.into());
                    }
                };
                if !current.automatic_enabled() || current.pair() != attempt.pair() {
                    self.status
                        .lock()
                        .expect("FX status mutex")
                        .discarded(adopted_at)?;
                    return Ok(FxRefreshOutcome::Discarded {
                        state: self.snapshot(current),
                    });
                }
                let error_code = refresh_error_code(error);
                self.status
                    .lock()
                    .expect("FX status mutex")
                    .failed(adopted_at, error_code)?;
                crate::warn_event!(
                    "fx.automatic_refresh_failed",
                    provider = "ecb",
                    outcome = error_code.as_str()
                );
                Ok(FxRefreshOutcome::Failed {
                    error_code,
                    state: self.snapshot(current),
                })
            }
        }
    }
}

fn refresh_error_code(error: FxProviderError) -> FxRefreshErrorCode {
    use FxProviderError as P;
    use FxRefreshErrorCode as C;
    match error {
        P::Timeout => C::FetchTimeout,
        P::Transport => C::FetchTransport,
        P::Redirect => C::FetchRedirect,
        P::HttpStatus => C::FetchHttpStatus,
        P::ContentType => C::FetchContentType,
        P::ContentEncoding => C::FetchContentEncoding,
        P::BodyTooLarge => C::FetchBodyTooLarge,
        P::Body => C::FetchBody,
        P::InvalidCsv => C::ParseCsv,
        P::ResponseLimit => C::ParseLimit,
        P::InvalidRate => C::ParseRate,
        P::MissingAccountTarget => C::ParseTargetMissing,
        P::InvalidObservation => C::NormalizeFact,
    }
}
