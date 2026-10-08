use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use chrono::NaiveDate;
use reqwest::Client;
use thiserror::Error;

use self::{
    provider::{FxProviderError, FxProviderObservation, FxRateProviderRegistry},
    providers::ecb::EcbRateProvider,
};
use {
    cyder_database::{
        fx_rate::{
            AppendFxObservationResult, FxAutomaticObservationInput, FxManualObservationInput,
            FxRateRepository, FxRateRepositoryError, PersistedFxRateSourceState,
        },
        runtime::DatabaseRuntime,
    },
    cyder_domain::enums::FxRateProvider,
};

#[cfg(test)]
use self::provider::FxRateProviderAdapter;

mod provider;
mod providers;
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
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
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

    #[cfg(test)]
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

    pub(crate) async fn record_manual_audited(
        &self,
        input: FxManualObservationInput,
        audit: cyder_database::operation_audit::DatabaseMutationAudit,
    ) -> Result<AppendFxObservationResult, FxRateServiceError> {
        Ok(FxRateRepository::append_manual_audited(&self.database, input, audit).await?)
    }

    pub(crate) async fn configure_automatic_source_audited<F, Fut>(
        &self,
        expected_revision: i64,
        enabled: bool,
        attempted_at: i64,
        server_local_date: NaiveDate,
        audit: cyder_database::operation_audit::DatabaseMutationAudit,
        actor: &crate::service::operation_audit::VerifiedOperationActor,
        operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
        on_configured: F,
    ) -> Result<FxAutomaticSourceCommandOutcome, FxRateServiceError>
    where
        F: FnOnce(PersistedFxRateSourceState) -> Fut,
        Fut: std::future::Future<Output = ()>,
    {
        let _refresh_guard = if enabled {
            Some(self.acquire_refresh_guard()?)
        } else {
            None
        };
        let configured_state = FxRateRepository::configure_automatic_source_audited(
            &self.database,
            expected_revision,
            enabled,
            attempted_at,
            audit,
        )
        .await?;
        on_configured(configured_state.clone()).await;
        let refresh = if enabled {
            use crate::service::operation_audit::execution::{ExecutionAudit, ExecutionOutcome};
            use cyder_domain::operation_audit::{
                OperationKind, OperationLinks, OperationResult, OperationTarget,
            };
            let guard = ExecutionAudit::start(
                operation_audit,
                actor,
                OperationKind::FxRefresh,
                OperationTarget::Fx {},
                OperationLinks::default(),
            )
            .await?;
            let result = self
                .refresh_enabled(configured_state.clone(), attempted_at, server_local_date)
                .await;
            let outcome = match &result {
                Ok(FxAutomaticRefreshOutcome::Failed { .. }) => {
                    ExecutionOutcome::Failed(OperationResult::TransportFailed)
                }
                Ok(_) => ExecutionOutcome::Succeeded,
                Err(error) => crate::service::admin::fx_rate::fx_execution_failure(error),
            };
            guard.finish(outcome, None).await;
            Some(result?)
        } else {
            None
        };
        Ok(FxAutomaticSourceCommandOutcome {
            configured_state,
            refresh,
        })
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
        _state: PersistedFxRateSourceState,
        attempted_at: i64,
        server_local_date: NaiveDate,
    ) -> Result<FxAutomaticRefreshOutcome, FxRateServiceError> {
        let provider = FxRateProvider::Ecb;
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
            Ok(observation) => match self.append_automatic(observation).await {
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

    async fn append_automatic(
        &self,
        observation: FxProviderObservation,
    ) -> Result<AppendFxObservationResult, FxRateRepositoryError> {
        let (candidate, published_at, effective_at, raw_sha256) = observation.into_parts();
        let input = FxAutomaticObservationInput::try_new(
            candidate,
            published_at,
            effective_at,
            raw_sha256,
        )?;
        FxRateRepository::append_automatic(&self.database, input).await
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

    #[cfg(test)]
    pub async fn configure_automatic_source(
        &self,
        expected_revision: i64,
        enabled: bool,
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
mod tests;

#[cfg(test)]
mod audit_tests;
