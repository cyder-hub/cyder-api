//! Current29 immutable FX workflow and process-owned refresh status.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use async_trait::async_trait;
use chrono::Utc;
use cyder_database::{
    fx_rate::v2::{FxMutationResultV2, FxRateRepositoryErrorV2, FxRateRepositoryV2 as Repository},
    operation_audit::DatabaseMutationAudit,
    runtime::DatabaseRuntime,
};
use cyder_domain::fx::v2::{
    FxControlStateV2, FxErrorV2, FxFactCandidateV2, FxRefreshErrorCodeV2, FxRefreshStatusV2,
    FxStatePairV2,
};
use reqwest::Client;
use thiserror::Error;

use super::{
    provider::FxProviderError,
    providers::ecb::{EcbRateProvider, parse_ecb_candidate},
};

#[async_trait]
pub(crate) trait FxRateFetcher: Send + Sync {
    async fn fetch(
        &self,
        client: Arc<Client>,
        attempted_at: i64,
    ) -> Result<FxFactCandidateV2, FxProviderError>;
}

#[async_trait]
impl FxRateFetcher for EcbRateProvider {
    async fn fetch(
        &self,
        client: Arc<Client>,
        attempted_at: i64,
    ) -> Result<FxFactCandidateV2, FxProviderError> {
        parse_ecb_candidate(&self.fetch_body(&client).await?, attempted_at)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxRateState {
    pub control: FxControlStateV2,
    pub refresh: FxRefreshStatusV2,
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
        result: FxMutationResultV2,
        state: FxRateState,
    },
    Failed {
        error_code: FxRefreshErrorCodeV2,
        state: FxRateState,
    },
}

#[derive(Debug, Error)]
pub enum FxRateServiceError {
    #[error(transparent)]
    Repository(#[from] FxRateRepositoryErrorV2),
    #[error(transparent)]
    Domain(#[from] FxErrorV2),
    #[error("FX automatic refresh is already in progress")]
    RefreshInProgress,
}

#[derive(Clone)]
pub struct FxRateService {
    database: Arc<DatabaseRuntime>,
    client: Arc<Client>,
    fetcher: Arc<dyn FxRateFetcher>,
    in_progress: Arc<AtomicBool>,
    status: Arc<Mutex<FxRefreshStatusV2>>,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

struct RefreshGuard {
    in_progress: Arc<AtomicBool>,
    status: Arc<Mutex<FxRefreshStatusV2>>,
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
    pub(crate) fn now_ms(&self) -> i64 {
        (self.clock)()
    }
    pub(crate) fn process_status(&self) -> FxRefreshStatusV2 {
        self.status.lock().expect("FX status mutex").clone()
    }
    pub(crate) async fn state(&self) -> Result<FxRateState, FxRateServiceError> {
        Ok(self.snapshot(Repository::control(&self.database).await?))
    }
    fn snapshot(&self, control: FxControlStateV2) -> FxRateState {
        FxRateState {
            control,
            refresh: self.process_status(),
        }
    }
    pub(crate) async fn manual_audited(
        &self,
        expected: FxStatePairV2,
        target: FxFactCandidateV2,
        audit: DatabaseMutationAudit,
    ) -> Result<FxMutationResultV2, FxRateServiceError> {
        Ok(
            Repository::manual_audited(&self.database, expected, target, (self.clock)(), audit)
                .await?,
        )
    }
    /// The caller records the committed configuration before starting its
    /// audited immediate refresh when `refresh_immediately` is true.
    pub(crate) async fn toggle_audited(
        &self,
        expected: FxStatePairV2,
        enabled: bool,
        audit: DatabaseMutationAudit,
    ) -> Result<FxMutationResultV2, FxRateServiceError> {
        Ok(
            Repository::toggle_audited(&self.database, expected, enabled, (self.clock)(), audit)
                .await?,
        )
    }
    #[cfg(test)]
    pub(crate) async fn manual(
        &self,
        expected: FxStatePairV2,
        target: FxFactCandidateV2,
    ) -> Result<FxMutationResultV2, FxRateServiceError> {
        Ok(Repository::manual(&self.database, expected, target, (self.clock)()).await?)
    }
    #[cfg(test)]
    pub(crate) async fn toggle(
        &self,
        expected: FxStatePairV2,
        enabled: bool,
    ) -> Result<FxMutationResultV2, FxRateServiceError> {
        Ok(Repository::toggle(&self.database, expected, enabled, (self.clock)()).await?)
    }
    pub(crate) async fn refresh(&self) -> Result<FxRefreshOutcome, FxRateServiceError> {
        self.refresh_at((self.clock)()).await
    }
    pub(crate) async fn refresh_at(
        &self,
        attempted_at: i64,
    ) -> Result<FxRefreshOutcome, FxRateServiceError> {
        let control = Repository::control(&self.database).await?;
        if !control.automatic_enabled() {
            return Ok(FxRefreshOutcome::Disabled {
                state: self.snapshot(control),
            });
        }
        let attempt = control.begin_automatic()?;
        self.in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| FxRateServiceError::RefreshInProgress)?;
        let _guard = RefreshGuard {
            in_progress: self.in_progress.clone(),
            status: self.status.clone(),
            attempted_at,
        };
        self.status
            .lock()
            .expect("FX status mutex")
            .begin(attempted_at)?;
        let fetched = self.fetcher.fetch(self.client.clone(), attempted_at).await;
        // Adoption is stamped after validation/fetch, never from provider date
        // or the time the request began. A backwards process clock publishes
        // nothing and releases the in-flight guard.
        let adopted_at = (self.clock)();
        if adopted_at < attempted_at {
            return Err(FxErrorV2::InvalidRefreshTransition.into());
        }
        match fetched {
            Ok(candidate) => {
                let result = match Repository::publish_automatic(
                    &self.database,
                    attempt,
                    candidate,
                    adopted_at,
                )
                .await
                {
                    Ok(result) => result,
                    Err(error) => {
                        self.status
                            .lock()
                            .expect("FX status mutex")
                            .failed(adopted_at, FxRefreshErrorCodeV2::Persistence)?;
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
                let current = match Repository::control(&self.database).await {
                    Ok(current) => current,
                    Err(error) => {
                        self.status
                            .lock()
                            .expect("FX status mutex")
                            .failed(adopted_at, FxRefreshErrorCodeV2::Persistence)?;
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

fn refresh_error_code(error: FxProviderError) -> FxRefreshErrorCodeV2 {
    use FxProviderError as P;
    use FxRefreshErrorCodeV2 as C;
    match error {
        P::Registry => C::ProviderRegistryInvalid,
        P::ProviderUnavailable => C::ProviderUnavailable,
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
