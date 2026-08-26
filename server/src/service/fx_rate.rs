use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use chrono::NaiveDate;
use reqwest::Client;
use thiserror::Error;

use crate::{
    database::{
        fx_rate::{
            AppendFxObservationResult, FxManualObservationInput, FxRateRepository,
            FxRateRepositoryError, PersistedFxRateSourceState,
        },
        runtime::DatabaseRuntime,
    },
    fx::{FxProviderError, FxRateProviderRegistry, providers::ecb::EcbRateProvider},
    schema::enum_def::FxRateProvider,
};

#[cfg(test)]
use crate::fx::FxRateProviderAdapter;

pub mod worker;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FxAutomaticRefreshOutcome {
    Disabled {
        source_state: PersistedFxRateSourceState,
    },
    Succeeded {
        result: AppendFxObservationResult,
    },
    Failed {
        error_code: &'static str,
        source_state: PersistedFxRateSourceState,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxAutomaticSourceCommandOutcome {
    pub configured_state: PersistedFxRateSourceState,
    pub refresh: Option<FxAutomaticRefreshOutcome>,
}

#[derive(Debug, Error)]
pub enum FxRateServiceError {
    #[error(transparent)]
    Repository(#[from] FxRateRepositoryError),
    #[error(transparent)]
    Provider(#[from] FxProviderError),
    #[error("FX automatic refresh is already in progress")]
    RefreshInProgress,
}

#[derive(Clone)]
pub struct FxRateService {
    database: Arc<DatabaseRuntime>,
    client: Arc<Client>,
    providers: FxRateProviderRegistry,
    refresh_in_progress: Arc<AtomicBool>,
}

struct FxRefreshGuard(Arc<AtomicBool>);

impl Drop for FxRefreshGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl FxRateService {
    pub fn new(database: Arc<DatabaseRuntime>, client: Arc<Client>) -> Self {
        let providers = FxRateProviderRegistry::try_new(vec![Arc::new(EcbRateProvider::new())])
            .expect("the built-in ECB FX provider registry must be valid");
        Self {
            database,
            client,
            providers,
            refresh_in_progress: Arc::new(AtomicBool::new(false)),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_providers(
        database: Arc<DatabaseRuntime>,
        client: Arc<Client>,
        providers: Vec<Arc<dyn FxRateProviderAdapter>>,
    ) -> Self {
        Self {
            database,
            client,
            providers: FxRateProviderRegistry::try_new(providers).unwrap(),
            refresh_in_progress: Arc::new(AtomicBool::new(false)),
        }
    }

    pub async fn source_state(&self) -> Result<PersistedFxRateSourceState, FxRateServiceError> {
        Ok(FxRateRepository::load_source_state(&self.database).await?)
    }

    pub async fn record_manual(
        &self,
        input: FxManualObservationInput,
    ) -> Result<AppendFxObservationResult, FxRateServiceError> {
        let result = FxRateRepository::append_manual(&self.database, input).await?;
        crate::info_event!(
            "fx.manual_observation_persisted",
            provider = "manual",
            outcome = if result.created {
                "created"
            } else {
                "replayed"
            },
        );
        Ok(result)
    }

    pub async fn refresh(
        &self,
        attempted_at: i64,
        server_local_date: NaiveDate,
    ) -> Result<FxAutomaticRefreshOutcome, FxRateServiceError> {
        let state = self.source_state().await?;
        if !state.automatic_enabled {
            return Ok(FxAutomaticRefreshOutcome::Disabled {
                source_state: state,
            });
        }
        let _refresh_guard = self.acquire_refresh_guard()?;
        self.refresh_enabled(state, attempted_at, server_local_date)
            .await
    }

    async fn refresh_enabled(
        &self,
        state: PersistedFxRateSourceState,
        attempted_at: i64,
        server_local_date: NaiveDate,
    ) -> Result<FxAutomaticRefreshOutcome, FxRateServiceError> {
        let provider = state.pending_provider.unwrap_or(state.active_provider);
        let adapter = match self.providers.get(provider) {
            Ok(adapter) => adapter,
            Err(error) => {
                return self.record_failure(provider, attempted_at, error).await;
            }
        };
        match adapter
            .fetch(Arc::clone(&self.client), attempted_at, server_local_date)
            .await
        {
            Ok(input) => match FxRateRepository::append_automatic(&self.database, input).await {
                Ok(result) => {
                    crate::info_event!(
                        "fx.automatic_refresh_succeeded",
                        provider = provider_name(provider),
                        outcome = if result.created {
                            "created"
                        } else {
                            "replayed"
                        },
                    );
                    Ok(FxAutomaticRefreshOutcome::Succeeded { result })
                }
                Err(FxRateRepositoryError::AutomaticSourceDisabled) => {
                    Ok(FxAutomaticRefreshOutcome::Disabled {
                        source_state: self.source_state().await?,
                    })
                }
                Err(error) => Err(error.into()),
            },
            Err(error) => self.record_failure(provider, attempted_at, error).await,
        }
    }

    fn acquire_refresh_guard(&self) -> Result<FxRefreshGuard, FxRateServiceError> {
        self.refresh_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| FxRateServiceError::RefreshInProgress)?;
        Ok(FxRefreshGuard(Arc::clone(&self.refresh_in_progress)))
    }

    async fn record_failure(
        &self,
        provider: FxRateProvider,
        attempted_at: i64,
        error: FxProviderError,
    ) -> Result<FxAutomaticRefreshOutcome, FxRateServiceError> {
        let error_code = error.safe_code();
        let source_state = match FxRateRepository::record_automatic_failure(
            &self.database,
            provider,
            attempted_at,
            error_code,
        )
        .await
        {
            Ok(state) => state,
            Err(FxRateRepositoryError::AutomaticSourceDisabled) => {
                return Ok(FxAutomaticRefreshOutcome::Disabled {
                    source_state: self.source_state().await?,
                });
            }
            Err(error) => return Err(error.into()),
        };
        crate::warn_event!(
            "fx.automatic_refresh_failed",
            provider = provider_name(provider),
            outcome = error_code,
        );
        Ok(FxAutomaticRefreshOutcome::Failed {
            error_code,
            source_state,
        })
    }

    pub async fn configure_automatic_source(
        &self,
        expected_revision: i64,
        enabled: bool,
        provider: FxRateProvider,
        attempted_at: i64,
        server_local_date: NaiveDate,
    ) -> Result<FxAutomaticSourceCommandOutcome, FxRateServiceError> {
        let _refresh_guard = if enabled {
            Some(self.acquire_refresh_guard()?)
        } else {
            None
        };
        let configured_state = FxRateRepository::configure_automatic_source(
            &self.database,
            expected_revision,
            enabled,
            provider,
            attempted_at,
        )
        .await?;
        let refresh = if enabled {
            Some(
                self.refresh_enabled(configured_state.clone(), attempted_at, server_local_date)
                    .await?,
            )
        } else {
            None
        };
        Ok(FxAutomaticSourceCommandOutcome {
            configured_state,
            refresh,
        })
    }
}

const fn provider_name(provider: FxRateProvider) -> &'static str {
    match provider {
        FxRateProvider::Ecb => "ecb",
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, sync::Mutex};

    use async_trait::async_trait;
    use tokio::sync::Notify;
    use uuid::Uuid;

    use super::*;
    use crate::{
        cost::rate_card::CurrencyCode,
        database::{
            TestDatabase,
            fx_rate::{FxAutomaticObservationInput, FxRateSnapshot},
        },
        fx::{FxFactCandidate, FxObservationCandidate, FxRatePair, FxRatio},
        schema::enum_def::FxRateDerivation,
    };

    struct StubProvider {
        responses: Mutex<VecDeque<Result<FxAutomaticObservationInput, FxProviderError>>>,
    }

    struct BlockingProvider {
        started: Arc<Notify>,
        release: Arc<Notify>,
        input: FxAutomaticObservationInput,
    }

    #[async_trait]
    impl FxRateProviderAdapter for StubProvider {
        fn provider(&self) -> FxRateProvider {
            FxRateProvider::Ecb
        }

        async fn fetch(
            &self,
            _client: Arc<Client>,
            _fetched_at: i64,
            _server_local_date: NaiveDate,
        ) -> Result<FxAutomaticObservationInput, FxProviderError> {
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Err(FxProviderError::Transport))
        }
    }

    #[async_trait]
    impl FxRateProviderAdapter for BlockingProvider {
        fn provider(&self) -> FxRateProvider {
            FxRateProvider::Ecb
        }

        async fn fetch(
            &self,
            _client: Arc<Client>,
            _fetched_at: i64,
            _server_local_date: NaiveDate,
        ) -> Result<FxAutomaticObservationInput, FxProviderError> {
            self.started.notify_one();
            self.release.notified().await;
            Ok(self.input.clone())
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

    fn automatic(at: i64, day: u32, marker: char) -> FxAutomaticObservationInput {
        let candidate = FxObservationCandidate::automatic(
            FxRateProvider::Ecb,
            date(day),
            date(day),
            at,
            vec![
                FxFactCandidate::try_new(
                    pair("USD", "CNY"),
                    FxRatio::try_new(7, 1).unwrap(),
                    FxRateDerivation::Direct,
                    vec![],
                )
                .unwrap(),
            ],
        )
        .unwrap();
        FxAutomaticObservationInput::try_new(
            candidate,
            at,
            at,
            marker.to_string().repeat(64),
            Some("f".repeat(64)),
        )
        .unwrap()
    }

    fn service(
        database: &TestDatabase,
        responses: Vec<Result<FxAutomaticObservationInput, FxProviderError>>,
    ) -> FxRateService {
        FxRateService::with_providers(
            database.runtime(),
            Arc::new(Client::new()),
            vec![Arc::new(StubProvider {
                responses: Mutex::new(responses.into()),
            })],
        )
    }

    async fn resolve(database: &TestDatabase, at: i64) -> FxRateSnapshot {
        FxRateRepository::resolve(database, currency("USD"), currency("CNY"), at)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn source_state_preserves_last_fact_across_failure_and_manual_override() {
        let database = TestDatabase::new_sqlite_default("r76-fx-source-state.sqlite").await;
        let service = service(
            &database,
            vec![
                Ok(automatic(100, 24, 'a')),
                Err(FxProviderError::Transport),
                Err(FxProviderError::Timeout),
                Ok(automatic(500, 25, 'b')),
            ],
        );
        let initial = service.source_state().await.unwrap();
        assert!(initial.automatic_enabled);
        assert!(!initial.manual_override);
        assert_eq!(initial.revision, 0);

        let first = service.refresh(100, date(24)).await.unwrap();
        let FxAutomaticRefreshOutcome::Succeeded { result } = first else {
            panic!("first automatic refresh should succeed");
        };
        assert!(result.created);
        assert_eq!(result.source_state.last_success_at, Some(100));
        assert_eq!(
            resolve(&database, 100).await.ratio,
            FxRatio::try_new(7, 1).unwrap()
        );

        let failed = service.refresh(200, date(24)).await.unwrap();
        let FxAutomaticRefreshOutcome::Failed {
            error_code,
            source_state,
        } = failed
        else {
            panic!("second automatic refresh should fail safely");
        };
        assert_eq!(error_code, "FETCH_TRANSPORT");
        assert_eq!(source_state.last_success_at, Some(100));
        assert_eq!(source_state.last_attempt_at, Some(200));
        assert_eq!(
            resolve(&database, 200).await.ratio,
            FxRatio::try_new(7, 1).unwrap()
        );

        let manual_input = FxManualObservationInput::try_new(
            Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040509").unwrap(),
            pair("USD", "CNY"),
            FxRatio::try_new(8, 1).unwrap(),
            "operator correction",
            300,
            date(24),
        )
        .unwrap();
        let manual = service.record_manual(manual_input.clone()).await.unwrap();
        assert!(!manual.source_state.automatic_enabled);
        assert!(manual.source_state.manual_override);
        assert_eq!(
            resolve(&database, 300).await.ratio,
            FxRatio::try_new(8, 1).unwrap()
        );
        let manual_replay = service.record_manual(manual_input).await.unwrap();
        assert!(!manual_replay.created);
        assert_eq!(manual_replay.observation.id, manual.observation.id);
        assert_eq!(
            manual_replay.source_state.revision,
            manual.source_state.revision
        );
        assert!(matches!(
            service.refresh(310, date(24)).await.unwrap(),
            FxAutomaticRefreshOutcome::Disabled { .. }
        ));

        let reenabled = service
            .configure_automatic_source(
                manual.source_state.revision,
                true,
                FxRateProvider::Ecb,
                400,
                date(25),
            )
            .await
            .unwrap();
        assert!(reenabled.configured_state.manual_override);
        let Some(FxAutomaticRefreshOutcome::Failed { source_state, .. }) = reenabled.refresh else {
            panic!("failed re-enable fetch should be observable");
        };
        assert!(source_state.automatic_enabled);
        assert!(source_state.manual_override);
        assert_eq!(
            resolve(&database, 400).await.ratio,
            FxRatio::try_new(8, 1).unwrap()
        );

        let recovered = service.refresh(500, date(25)).await.unwrap();
        let FxAutomaticRefreshOutcome::Succeeded { result } = recovered else {
            panic!("later automatic refresh should recover");
        };
        assert!(result.source_state.automatic_enabled);
        assert!(!result.source_state.manual_override);
        assert_eq!(result.source_state.last_success_at, Some(500));

        let disabled = service
            .configure_automatic_source(
                result.source_state.revision,
                false,
                FxRateProvider::Ecb,
                600,
                date(25),
            )
            .await
            .unwrap();
        assert!(!disabled.configured_state.automatic_enabled);
        assert!(disabled.refresh.is_none());
        assert!(matches!(
            service
                .configure_automatic_source(
                    result.source_state.revision,
                    true,
                    FxRateProvider::Ecb,
                    700,
                    date(25),
                )
                .await,
            Err(FxRateServiceError::Repository(
                FxRateRepositoryError::SourceRevisionConflict { .. }
            ))
        ));
    }

    #[tokio::test]
    async fn same_value_replay_refreshes_success_without_duplicate_fact() {
        let database = TestDatabase::new_sqlite_default("r76-fx-source-replay.sqlite").await;
        let service = service(
            &database,
            vec![Ok(automatic(100, 24, 'a')), Ok(automatic(200, 24, 'a'))],
        );
        let first = service.refresh(100, date(24)).await.unwrap();
        let second = service.refresh(200, date(24)).await.unwrap();
        let FxAutomaticRefreshOutcome::Succeeded { result: first } = first else {
            unreachable!()
        };
        let FxAutomaticRefreshOutcome::Succeeded { result: second } = second else {
            unreachable!()
        };
        assert!(first.created);
        assert!(!second.created);
        assert_eq!(first.observation.id, second.observation.id);
        assert_eq!(second.source_state.last_success_at, Some(200));
    }

    #[tokio::test]
    async fn refresh_single_flight_rejects_a_second_provider_fetch() {
        let database = TestDatabase::new_sqlite_default("r76-fx-single-flight.sqlite").await;
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let service = FxRateService::with_providers(
            database.runtime(),
            Arc::new(Client::new()),
            vec![Arc::new(BlockingProvider {
                started: Arc::clone(&started),
                release: Arc::clone(&release),
                input: automatic(100, 24, 'f'),
            })],
        );
        let first_service = service.clone();
        let first = tokio::spawn(async move { first_service.refresh(100, date(24)).await });
        started.notified().await;
        assert!(matches!(
            service.refresh(101, date(24)).await,
            Err(FxRateServiceError::RefreshInProgress)
        ));
        release.notify_one();
        assert!(matches!(
            first.await.unwrap().unwrap(),
            FxAutomaticRefreshOutcome::Succeeded { .. }
        ));
    }
}
