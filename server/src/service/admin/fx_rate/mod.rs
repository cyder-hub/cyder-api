use super::audit::{MutationCommandActor, PreparedMutationAudit};
use crate::service::operation_audit::VerifiedOperationActor;
use cyder_domain::operation_audit::{
    AuditSummary, OperationKind, OperationLinks, OperationPhase, OperationResult, OperationTarget,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicI64, Ordering},
};

use chrono::{TimeZone, Utc};
use serde::Serialize;
use thiserror::Error;
use uuid::Uuid;

use {
    crate::service::{
        cost_analysis::CostAnalysisTimezone,
        fx_rate::{
            FxAutomaticRefreshOutcome, FxAutomaticSourceCommandOutcome, FxRateService,
            FxRateServiceError,
        },
    },
    cyder_database::fx_rate::{
        AppendFxObservationResult, FxManualObservationInput,
        FxRateFactCursor as PersistedFxRateFactCursor, FxRateFactListPage, FxRatePairHistory,
        FxRateRepository, FxRateRepositoryError, PersistedFxRateObservation,
        PersistedFxRateSourceState,
    },
    cyder_domain::cost::rate_card::CurrencyCode,
    cyder_domain::enums::{FxObservationKind, FxRateDerivation, FxRateProvider},
    cyder_domain::fx::{FxRatePair, FxRatio},
};

use super::{
    await_cancellation_safe,
    event::{AdminMutationEvent, AdminMutationEventField},
    mutation::{AdminMutationEffect, AdminMutationRunner},
};

const RATE_PICOS_DENOMINATOR: i64 = 1_000_000_000_000;
pub const FX_STALE_AFTER_MS: i64 = 7 * 24 * 60 * 60 * 1_000;
pub const MAX_FX_FACT_LIST_LIMIT: i64 = 200;
pub const FX_CURRENT_TARGET_CURRENCIES: [&str; 4] = ["CNY", "EUR", "JPY", "GBP"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FxRateMutationEventKind {
    ManualRecorded,
    AutomaticSourceEnabled,
    AutomaticSourceDisabled,
    RefreshCompleted,
}

impl FxRateMutationEventKind {
    const fn event_name(self) -> &'static str {
        match self {
            Self::ManualRecorded => "manager.fx_rate_manual_recorded",
            Self::AutomaticSourceEnabled => "manager.fx_rate_automatic_source_enabled",
            Self::AutomaticSourceDisabled => "manager.fx_rate_automatic_source_disabled",
            Self::RefreshCompleted => "manager.fx_rate_refresh_completed",
        }
    }
}

#[derive(Debug, Error)]
pub enum FxRateAdminError {
    #[error("operation audit preparation failed")]
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
    #[error("FX source configuration was saved; read the current state before retrying")]
    CommittedSourceUnavailable { revision: i64 },
    #[error(transparent)]
    Persistence(cyder_database::error::PersistenceError),
    #[error("invalid FX manager command: {0}")]
    Validation(String),
    #[error("FX fact cursor was not found")]
    CursorNotFound,
    #[error("FX operation id was replayed with different content")]
    ContentConflict,
    #[error("FX source revision conflict; expected {expected}, actual {actual}")]
    SourceRevisionConflict { expected: i64, actual: i64 },
    #[error("FX source state changed during the operation")]
    SourceStateConflict,
    #[error("FX automatic refresh is already in progress")]
    RefreshInProgress,
    #[error("FX rate operation is temporarily unavailable")]
    Unavailable,
    #[error("FX rate operation failed")]
    Internal,
    #[error("FX manager mutation task failed")]
    MutationTask,
}

impl From<FxRateRepositoryError> for FxRateAdminError {
    fn from(error: FxRateRepositoryError) -> Self {
        match error {
            FxRateRepositoryError::Candidate(_)
            | FxRateRepositoryError::InvalidObservation(_)
            | FxRateRepositoryError::Conversion(_) => Self::Validation(error.to_string()),
            FxRateRepositoryError::CursorNotFound => Self::CursorNotFound,
            FxRateRepositoryError::ContentConflict => Self::ContentConflict,
            FxRateRepositoryError::SourceRevisionConflict { expected, actual } => {
                Self::SourceRevisionConflict { expected, actual }
            }
            FxRateRepositoryError::AutomaticSourceDisabled => Self::SourceStateConflict,
            FxRateRepositoryError::GlobalRateMissing { .. }
            | FxRateRepositoryError::PairMissing { .. }
            | FxRateRepositoryError::Integrity(_)
            | FxRateRepositoryError::Database { .. } => Self::Internal,
            FxRateRepositoryError::Persistence(error) => Self::Persistence(error),
        }
    }
}

impl From<FxRateServiceError> for FxRateAdminError {
    fn from(error: FxRateServiceError) -> Self {
        match error {
            FxRateServiceError::Repository(error) => error.into(),
            FxRateServiceError::Provider(_) => Self::Unavailable,
            FxRateServiceError::RefreshInProgress => Self::RefreshInProgress,
            FxRateServiceError::AuditUnavailable(error) => Self::AuditUnavailable(error),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RecordManualFxRateCommand {
    pub operation_id: Uuid,
    pub base_currency: CurrencyCode,
    pub quote_currency: CurrencyCode,
    pub rate_picos: i64,
    pub reason: String,
}

#[derive(Clone, Copy, Debug)]
pub struct ConfigureAutomaticFxSourceCommand {
    pub expected_revision: i64,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxRateFactCursor {
    pub observed_at: i64,
    pub id: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxSourceHealth {
    Missing,
    Healthy,
    Stale,
    FetchFailed,
    ManualOverride,
    Disabled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxSourceStateView {
    pub automatic_enabled: bool,
    pub revision: i64,
    pub last_attempt_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_error_code: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxRateStatus {
    pub health: FxSourceHealth,
    pub stale_after_ms: i64,
    pub stale_age_ms: Option<i64>,
    pub latest_fact_id: Option<i64>,
    pub latest_observation_id: Option<i64>,
    pub latest_source: Option<String>,
    pub source_state: FxSourceStateView,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxRateFactView {
    pub id: i64,
    pub observation_id: i64,
    pub observation_kind: FxObservationKind,
    pub source: String,
    pub base_currency: String,
    pub quote_currency: String,
    pub rate_numerator: String,
    pub rate_denominator: String,
    pub derivation: FxRateDerivation,
    pub parent_fact_ids: Vec<i64>,
    pub provider_date: Option<String>,
    pub published_at: Option<i64>,
    pub observed_at: i64,
    pub effective_at: i64,
    pub manual_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxRateFactPageView {
    pub items: Vec<FxRateFactView>,
    pub next_cursor_observed_at: Option<i64>,
    pub next_cursor_id: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxCurrentPairStatus {
    Available,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxCurrentRatePoint {
    pub fact_id: i64,
    pub observation_id: i64,
    pub source: String,
    pub observation_kind: FxObservationKind,
    pub source_base_currency: String,
    pub source_quote_currency: String,
    pub rate_numerator: String,
    pub rate_denominator: String,
    pub inverted: bool,
    pub derivation: FxRateDerivation,
    pub parent_fact_ids: Vec<i64>,
    pub provider_date: Option<String>,
    pub published_at: Option<i64>,
    pub observed_at: i64,
    pub effective_at: i64,
    pub manual_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxCurrentPairView {
    pub base_currency: String,
    pub quote_currency: String,
    pub status: FxCurrentPairStatus,
    pub current: Option<FxCurrentRatePoint>,
    pub history: Vec<FxCurrentRatePoint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxCurrentRatesView {
    pub as_of: i64,
    pub pairs: Vec<FxCurrentPairView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ManualFxRateResult {
    pub created: bool,
    pub observation_id: i64,
    pub facts: Vec<FxRateFactView>,
    pub status: FxRateStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxRefreshResultKind {
    Disabled,
    Succeeded,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxRefreshResult {
    pub outcome: FxRefreshResultKind,
    pub created: Option<bool>,
    pub observation_id: Option<i64>,
    pub error_code: Option<String>,
    pub status: FxRateStatus,
}

#[derive(Clone)]
pub struct FxRateAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
    fx_rate: Arc<FxRateService>,
    timezone: CostAnalysisTimezone,
}

impl FxRateAdminService {
    pub(crate) fn new(
        mutation_runner: Arc<AdminMutationRunner>,
        fx_rate: Arc<FxRateService>,
        timezone: CostAnalysisTimezone,
    ) -> Self {
        Self {
            mutation_runner,
            fx_rate,
            timezone,
        }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn status(&self) -> Result<FxRateStatus, FxRateAdminError> {
        self.status_at(current_time_ms()).await
    }

    pub async fn status_at(&self, now: i64) -> Result<FxRateStatus, FxRateAdminError> {
        let state = self.fx_rate.source_state().await?;
        let latest = FxRateRepository::list_facts(&self.mutation_runner.database(), None, 1)
            .await?
            .items
            .into_iter()
            .next();
        Ok(project_status(
            state,
            latest.as_ref().map(|item| item.fact.id),
            latest.as_ref().map(|item| item.observation.id),
            latest
                .as_ref()
                .map(|item| item.observation.candidate.kind()),
            now,
        ))
    }

    pub async fn list_facts(
        &self,
        cursor: Option<FxRateFactCursor>,
        limit: i64,
    ) -> Result<FxRateFactPageView, FxRateAdminError> {
        let cursor = cursor.map(|cursor| PersistedFxRateFactCursor {
            observed_at: cursor.observed_at,
            id: cursor.id,
        });
        let FxRateFactListPage { items, next_cursor } =
            FxRateRepository::list_facts(&self.mutation_runner.database(), cursor, limit).await?;
        Ok(FxRateFactPageView {
            items: items
                .into_iter()
                .map(|item| project_fact(&item.observation, item.fact.id))
                .collect::<Result<Vec<_>, _>>()?,
            next_cursor_observed_at: next_cursor.map(|cursor| cursor.observed_at),
            next_cursor_id: next_cursor.map(|cursor| cursor.id),
        })
    }

    pub async fn get_fact(&self, fact_id: i64) -> Result<Option<FxRateFactView>, FxRateAdminError> {
        let database = self.mutation_runner.database();
        let Some(item) = FxRateRepository::load_fact(&database, fact_id).await? else {
            return Ok(None);
        };
        project_fact(&item.observation, item.fact.id).map(Some)
    }

    pub async fn current(&self) -> Result<FxCurrentRatesView, FxRateAdminError> {
        let as_of = current_time_ms();
        let database = self.mutation_runner.database();
        let mut pairs = Vec::with_capacity(FX_CURRENT_TARGET_CURRENCIES.len());
        for target in FX_CURRENT_TARGET_CURRENCIES {
            let target = CurrencyCode::parse(target).map_err(|_| FxRateAdminError::Internal)?;
            let history =
                FxRateRepository::load_pair_history(&database, target.clone(), as_of).await?;
            let (selected, inverted) = select_current_orientation(&history);
            let history = selected
                .iter()
                .map(|item| project_current_point(item, inverted))
                .collect::<Vec<_>>();
            let current = history.first().cloned();
            pairs.push(FxCurrentPairView {
                base_currency: "USD".to_string(),
                quote_currency: target.to_string(),
                status: if current.is_some() {
                    FxCurrentPairStatus::Available
                } else {
                    FxCurrentPairStatus::Missing
                },
                current,
                history,
            });
        }
        Ok(FxCurrentRatesView { as_of, pairs })
    }

    pub(crate) async fn record_manual_audited(
        &self,
        actor: &VerifiedOperationActor,
        command: RecordManualFxRateCommand,
    ) -> Result<ManualFxRateResult, FxRateAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::FxManualRecord,
                None,
                service.record_manual_owned(command_actor, command),
                fx_failure,
            )
            .await
        })
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }

    pub(crate) async fn configure_automatic_source_audited(
        &self,
        actor: &VerifiedOperationActor,
        command: ConfigureAutomaticFxSourceCommand,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let configured = Arc::new(AtomicBool::new(false));
        let service = self.clone();
        await_cancellation_safe(async move {
            let outcome = service
                .configure_automatic_source_owned(command_actor, command, Arc::clone(&configured))
                .await;
            if let Err(error) = &outcome {
                if !configured.load(Ordering::Acquire) {
                    if let Some(result) = fx_failure(error) {
                        service
                            .mutation_runner
                            .operation_audit()
                            .record_command_failure(
                                &evidence_actor,
                                OperationKind::FxSourceConfigure,
                                None,
                                OperationPhase::Failed,
                                result,
                            )
                            .await;
                    }
                }
            }
            outcome
        })
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }

    #[cfg(test)]
    pub async fn record_manual(
        &self,
        command: RecordManualFxRateCommand,
    ) -> Result<ManualFxRateResult, FxRateAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .record_manual_owned(MutationCommandActor::HistoricalFixture, command)
                .await
        })
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }

    async fn record_manual_owned(
        &self,
        actor: MutationCommandActor,
        command: RecordManualFxRateCommand,
    ) -> Result<ManualFxRateResult, FxRateAdminError> {
        if command.rate_picos <= 0 {
            return Err(FxRateAdminError::Validation(
                "rate_picos must be a positive decimal string".to_string(),
            ));
        }
        let pair = FxRatePair::try_new(command.base_currency, command.quote_currency)
            .map_err(|error| FxRateAdminError::Validation(error.to_string()))?;
        let ratio = FxRatio::try_new(command.rate_picos, RATE_PICOS_DENOMINATOR)
            .map_err(|error| FxRateAdminError::Validation(error.to_string()))?;
        let now = current_time_ms();
        let server_local_date = Utc
            .timestamp_millis_opt(now)
            .single()
            .ok_or_else(|| FxRateAdminError::Validation("current time is invalid".to_string()))?
            .with_timezone(&self.timezone.timezone())
            .date_naive();
        let audit = actor.prepare(
            &self.mutation_runner,
            OperationKind::FxManualRecord,
            OperationTarget::Fx {},
            AuditSummary::Fx {
                base_currency: Some(pair.base().clone()),
                quote_currency: Some(pair.quote().clone()),
                rate_numerator: Some(ratio.numerator()),
                rate_denominator: Some(ratio.denominator()),
                automatic_enabled: None,
            },
            None,
            OperationLinks::default(),
        )?;
        let input = FxManualObservationInput::try_new(
            command.operation_id,
            pair.clone(),
            ratio,
            command.reason,
            now,
            server_local_date,
        )?;
        let result = match &audit {
            PreparedMutationAudit::Required(evidence) => {
                self.fx_rate
                    .record_manual_audited(input, evidence.clone())
                    .await?
            }
            #[cfg(test)]
            PreparedMutationAudit::HistoricalFixture => self.fx_rate.record_manual(input).await?,
        };
        if result.created {
            audit.record_sync(&self.mutation_runner, true).await;
        }
        let direct_fact_id = result
            .observation
            .facts
            .iter()
            .find(|fact| fact.candidate.pair() == &pair)
            .map(|fact| fact.id)
            .ok_or(FxRateAdminError::Internal)?;
        self.emit_mutation_event(
            FxRateMutationEventKind::ManualRecorded,
            vec![
                AdminMutationEventField::new("base_currency", pair.base().as_str()),
                AdminMutationEventField::new("quote_currency", pair.quote().as_str()),
                AdminMutationEventField::new("fact_id", direct_fact_id),
                AdminMutationEventField::new("revision", result.source_state.revision),
            ],
        )
        .await;
        self.project_manual_result(result, now).await
    }

    #[cfg(test)]
    pub async fn configure_automatic_source(
        &self,
        command: ConfigureAutomaticFxSourceCommand,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .configure_automatic_source_owned(
                    MutationCommandActor::HistoricalFixture,
                    command,
                    Arc::new(AtomicBool::new(false)),
                )
                .await
        })
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }

    async fn configure_automatic_source_owned(
        &self,
        actor: MutationCommandActor,
        command: ConfigureAutomaticFxSourceCommand,
        configured: Arc<AtomicBool>,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        if command.expected_revision < 0 {
            return Err(FxRateAdminError::Validation(
                "expected_revision must be non-negative".to_string(),
            ));
        }
        let now = current_time_ms();
        let server_local_date = local_date(now, self.timezone)?;
        // The repository checks a real increment in its transaction. A no-op
        // remains valid at the largest revision and does not append this audit.
        let new_revision = command.expected_revision.saturating_add(1);
        let audit = actor.prepare(
            &self.mutation_runner,
            OperationKind::FxSourceConfigure,
            OperationTarget::Fx {},
            AuditSummary::Fx {
                base_currency: None,
                quote_currency: None,
                rate_numerator: None,
                rate_denominator: None,
                automatic_enabled: Some(command.enabled),
            },
            Some(new_revision),
            OperationLinks::default(),
        )?;
        let configured_marker = Arc::clone(&configured);
        let committed_revision = Arc::new(AtomicI64::new(command.expected_revision));
        let revision_marker = Arc::clone(&committed_revision);
        let runner = Arc::clone(&self.mutation_runner);
        let outcome = match &audit {
            PreparedMutationAudit::Required(evidence) => {
                let sync_audit = audit.clone();
                self.fx_rate
                    .configure_automatic_source_audited(
                        command.expected_revision,
                        command.enabled,
                        now,
                        server_local_date,
                        evidence.clone(),
                        match &actor {
                            MutationCommandActor::Verified(actor) => actor,
                            #[cfg(test)]
                            MutationCommandActor::HistoricalFixture => {
                                unreachable!("fixture has no required audit")
                            }
                        },
                        Arc::clone(self.mutation_runner.operation_audit()),
                        move |state| async move {
                            revision_marker.store(state.revision, Ordering::Release);
                            configured_marker.store(true, Ordering::Release);
                            if state.revision != command.expected_revision {
                                sync_audit.record_sync(&runner, true).await;
                            }
                        },
                    )
                    .await
            }
            #[cfg(test)]
            PreparedMutationAudit::HistoricalFixture => {
                self.fx_rate
                    .configure_automatic_source(
                        command.expected_revision,
                        command.enabled,
                        now,
                        server_local_date,
                    )
                    .await
            }
        }
        .map_err(|error| {
            if configured.load(Ordering::Acquire) {
                FxRateAdminError::CommittedSourceUnavailable {
                    revision: committed_revision.load(Ordering::Acquire),
                }
            } else {
                error.into()
            }
        })?;
        let state = final_source_state(&outcome);
        let mut fields = vec![
            AdminMutationEventField::new("fx_rate_provider", provider_name(FxRateProvider::Ecb)),
            AdminMutationEventField::new("revision", state.revision),
        ];
        fields.extend(AdminMutationEventField::optional(
            "fact_id",
            refresh_observation_id(outcome.refresh.as_ref()),
        ));
        self.emit_mutation_event(
            if command.enabled {
                FxRateMutationEventKind::AutomaticSourceEnabled
            } else {
                FxRateMutationEventKind::AutomaticSourceDisabled
            },
            fields,
        )
        .await;
        self.project_refresh(outcome.refresh, state, now)
            .await
            .map_err(|error| {
                if configured.load(Ordering::Acquire) {
                    FxRateAdminError::CommittedSourceUnavailable {
                        revision: committed_revision.load(Ordering::Acquire),
                    }
                } else {
                    error
                }
            })
    }

    #[cfg(test)]
    pub async fn refresh(&self) -> Result<FxRefreshResult, FxRateAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.refresh_owned().await })
            .await
            .map_err(|_| FxRateAdminError::MutationTask)?
    }

    pub(crate) async fn refresh_audited(
        &self,
        actor: &VerifiedOperationActor,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        use crate::service::operation_audit::execution::{ExecutionAudit, ExecutionOutcome};
        actor.mark_command_started();
        let actor = actor.clone();
        let service = self.clone();
        await_cancellation_safe(async move {
            let now = current_time_ms();
            let date = local_date(now, service.timezone)?;
            let guard = ExecutionAudit::start(
                Arc::clone(service.mutation_runner.operation_audit()),
                &actor,
                OperationKind::FxRefresh,
                OperationTarget::Fx {},
                OperationLinks::default(),
            )
            .await?;
            let outcome = service.fx_rate.refresh(now, date).await;
            let audit_outcome = match &outcome {
                Ok(FxAutomaticRefreshOutcome::Failed { .. }) => {
                    ExecutionOutcome::Failed(OperationResult::TransportFailed)
                }
                Ok(_) => ExecutionOutcome::Succeeded,
                Err(error) => fx_execution_failure(error),
            };
            guard.finish(audit_outcome, None).await;
            let outcome = outcome?;
            let state = refresh_source_state(&outcome).clone();
            let mut fields = vec![
                AdminMutationEventField::new(
                    "fx_rate_provider",
                    provider_name(FxRateProvider::Ecb),
                ),
                AdminMutationEventField::new("revision", state.revision),
            ];
            fields.extend(AdminMutationEventField::optional(
                "fact_id",
                refresh_observation_id(Some(&outcome)),
            ));
            service
                .emit_mutation_event(FxRateMutationEventKind::RefreshCompleted, fields)
                .await;
            service.project_refresh(Some(outcome), state, now).await
        })
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }

    #[cfg(test)]
    async fn refresh_owned(&self) -> Result<FxRefreshResult, FxRateAdminError> {
        let now = current_time_ms();
        let outcome = self
            .fx_rate
            .refresh(now, local_date(now, self.timezone)?)
            .await?;
        let state = refresh_source_state(&outcome).clone();
        let mut fields = vec![
            AdminMutationEventField::new("fx_rate_provider", provider_name(FxRateProvider::Ecb)),
            AdminMutationEventField::new("revision", state.revision),
        ];
        fields.extend(AdminMutationEventField::optional(
            "fact_id",
            refresh_observation_id(Some(&outcome)),
        ));
        self.emit_mutation_event(FxRateMutationEventKind::RefreshCompleted, fields)
            .await;
        self.project_refresh(Some(outcome), state, now).await
    }

    async fn project_manual_result(
        &self,
        result: AppendFxObservationResult,
        now: i64,
    ) -> Result<ManualFxRateResult, FxRateAdminError> {
        let facts = result
            .observation
            .facts
            .iter()
            .map(|fact| project_fact(&result.observation, fact.id))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ManualFxRateResult {
            created: result.created,
            observation_id: result.observation.id,
            facts,
            status: project_status(
                result.source_state,
                result.observation.facts.last().map(|fact| fact.id),
                Some(result.observation.id),
                Some(result.observation.candidate.kind()),
                now,
            ),
        })
    }

    async fn project_refresh(
        &self,
        outcome: Option<FxAutomaticRefreshOutcome>,
        state: PersistedFxRateSourceState,
        now: i64,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        let (kind, created, observation_id, error_code) = match outcome {
            None => (FxRefreshResultKind::Disabled, None, None, None),
            Some(FxAutomaticRefreshOutcome::Disabled { .. }) => {
                (FxRefreshResultKind::Disabled, None, None, None)
            }
            Some(FxAutomaticRefreshOutcome::Succeeded { result }) => (
                FxRefreshResultKind::Succeeded,
                Some(result.created),
                Some(result.observation.id),
                None,
            ),
            Some(FxAutomaticRefreshOutcome::Failed { error_code, .. }) => (
                FxRefreshResultKind::Failed,
                None,
                None,
                Some(error_code.to_string()),
            ),
        };
        let latest = FxRateRepository::list_facts(&self.mutation_runner.database(), None, 1)
            .await?
            .items
            .into_iter()
            .next();
        Ok(FxRefreshResult {
            outcome: kind,
            created,
            observation_id,
            error_code,
            status: project_status(
                state,
                latest.as_ref().map(|item| item.fact.id),
                latest.as_ref().map(|item| item.observation.id),
                latest
                    .as_ref()
                    .map(|item| item.observation.candidate.kind()),
                now,
            ),
        })
    }

    async fn emit_mutation_event(
        &self,
        event_kind: FxRateMutationEventKind,
        fields: Vec<AdminMutationEventField>,
    ) {
        let _ = self
            .mutation_runner
            .execute(
                &[AdminMutationEffect::event(AdminMutationEvent::with_fields(
                    event_kind.event_name(),
                    fields,
                ))],
            )
            .await;
    }
}

fn project_fact(
    observation: &PersistedFxRateObservation,
    fact_id: i64,
) -> Result<FxRateFactView, FxRateAdminError> {
    let fact = observation
        .facts
        .iter()
        .find(|fact| fact.id == fact_id)
        .ok_or_else(|| FxRateAdminError::Internal)?;
    Ok(FxRateFactView {
        id: fact.id,
        observation_id: observation.id,
        observation_kind: observation.candidate.kind(),
        source: match observation.candidate.kind() {
            FxObservationKind::Automatic => provider_name(FxRateProvider::Ecb),
            FxObservationKind::Manual => "manual",
        }
        .to_string(),
        base_currency: fact.candidate.pair().base().to_string(),
        quote_currency: fact.candidate.pair().quote().to_string(),
        rate_numerator: fact.candidate.ratio().numerator().to_string(),
        rate_denominator: fact.candidate.ratio().denominator().to_string(),
        derivation: fact.candidate.derivation(),
        parent_fact_ids: fact.parent_fact_ids.clone(),
        provider_date: observation
            .candidate
            .provider_date()
            .map(|date| date.to_string()),
        published_at: observation.published_at,
        observed_at: observation.candidate.observed_at_ms(),
        effective_at: fact.effective_at,
        manual_reason: observation.manual_reason.clone(),
    })
}

fn select_current_orientation(
    history: &FxRatePairHistory,
) -> (&Vec<cyder_database::fx_rate::FxRateFactListItem>, bool) {
    match (history.direct.first(), history.inverse.first()) {
        (Some(direct), Some(inverse)) => {
            let direct_key = (
                direct.fact.effective_at,
                direct.observation.candidate.observed_at_ms(),
                direct.fact.id,
            );
            let inverse_key = (
                inverse.fact.effective_at,
                inverse.observation.candidate.observed_at_ms(),
                inverse.fact.id,
            );
            if direct_key >= inverse_key {
                (&history.direct, false)
            } else {
                (&history.inverse, true)
            }
        }
        (Some(_), None) => (&history.direct, false),
        (None, Some(_)) => (&history.inverse, true),
        (None, None) => (&history.direct, false),
    }
}

fn project_current_point(
    item: &cyder_database::fx_rate::FxRateFactListItem,
    inverted: bool,
) -> FxCurrentRatePoint {
    let fact = &item.fact;
    let ratio = if inverted {
        fact.candidate.ratio().inverse()
    } else {
        fact.candidate.ratio()
    };
    FxCurrentRatePoint {
        fact_id: fact.id,
        observation_id: item.observation.id,
        source: match item.observation.candidate.kind() {
            FxObservationKind::Automatic => provider_name(FxRateProvider::Ecb),
            FxObservationKind::Manual => "manual",
        }
        .to_string(),
        observation_kind: item.observation.candidate.kind(),
        source_base_currency: fact.candidate.pair().base().to_string(),
        source_quote_currency: fact.candidate.pair().quote().to_string(),
        rate_numerator: ratio.numerator().to_string(),
        rate_denominator: ratio.denominator().to_string(),
        inverted,
        derivation: fact.candidate.derivation(),
        parent_fact_ids: fact.parent_fact_ids.clone(),
        provider_date: item
            .observation
            .candidate
            .provider_date()
            .map(|date| date.to_string()),
        published_at: item.observation.published_at,
        observed_at: item.observation.candidate.observed_at_ms(),
        effective_at: fact.effective_at,
        manual_reason: item.observation.manual_reason.clone(),
    }
}

fn project_status(
    state: PersistedFxRateSourceState,
    latest_fact_id: Option<i64>,
    latest_observation_id: Option<i64>,
    latest_kind: Option<FxObservationKind>,
    now: i64,
) -> FxRateStatus {
    let now = now.max(0);
    let stale_age_ms = state
        .last_success_at
        .map(|last| if now > last { now - last } else { 0 });
    let health = if latest_kind == Some(FxObservationKind::Manual) {
        FxSourceHealth::ManualOverride
    } else if !state.automatic_enabled {
        FxSourceHealth::Disabled
    } else if latest_fact_id.is_none() {
        if state.last_error_code.is_some() {
            FxSourceHealth::FetchFailed
        } else {
            FxSourceHealth::Missing
        }
    } else if state.last_error_code.is_some() {
        FxSourceHealth::FetchFailed
    } else if stale_age_ms.is_some_and(|age| age > FX_STALE_AFTER_MS) {
        FxSourceHealth::Stale
    } else if state.last_success_at.is_some() {
        FxSourceHealth::Healthy
    } else {
        FxSourceHealth::Missing
    };
    FxRateStatus {
        health,
        stale_after_ms: FX_STALE_AFTER_MS,
        stale_age_ms,
        latest_fact_id,
        latest_observation_id,
        latest_source: latest_kind.map(|kind| match kind {
            FxObservationKind::Automatic => "ecb".to_string(),
            FxObservationKind::Manual => "manual".to_string(),
        }),
        source_state: source_state_view(state),
    }
}

fn source_state_view(state: PersistedFxRateSourceState) -> FxSourceStateView {
    FxSourceStateView {
        automatic_enabled: state.automatic_enabled,
        revision: state.revision,
        last_attempt_at: state.last_attempt_at,
        last_success_at: state.last_success_at,
        last_error_code: state.last_error_code,
        updated_at: state.updated_at,
    }
}

fn local_date(
    now: i64,
    timezone: CostAnalysisTimezone,
) -> Result<chrono::NaiveDate, FxRateAdminError> {
    Utc.timestamp_millis_opt(now)
        .single()
        .map(|value| value.with_timezone(&timezone.timezone()).date_naive())
        .ok_or_else(|| FxRateAdminError::Validation("current time is invalid".to_string()))
}

fn final_source_state(outcome: &FxAutomaticSourceCommandOutcome) -> PersistedFxRateSourceState {
    outcome
        .refresh
        .as_ref()
        .map(refresh_source_state)
        .cloned()
        .unwrap_or_else(|| outcome.configured_state.clone())
}

fn refresh_source_state(outcome: &FxAutomaticRefreshOutcome) -> &PersistedFxRateSourceState {
    match outcome {
        FxAutomaticRefreshOutcome::Disabled { source_state }
        | FxAutomaticRefreshOutcome::Failed { source_state, .. } => source_state,
        FxAutomaticRefreshOutcome::Succeeded { result } => &result.source_state,
    }
}

fn refresh_observation_id(outcome: Option<&FxAutomaticRefreshOutcome>) -> Option<i64> {
    match outcome {
        Some(FxAutomaticRefreshOutcome::Succeeded { result }) => Some(result.observation.id),
        _ => None,
    }
}

const fn provider_name(provider: FxRateProvider) -> &'static str {
    match provider {
        FxRateProvider::Ecb => "ecb",
    }
}

fn current_time_ms() -> i64 {
    Utc::now().timestamp_millis().max(0)
}

fn fx_failure(error: &FxRateAdminError) -> Option<OperationResult> {
    match error {
        FxRateAdminError::Validation(_) => Some(OperationResult::InvalidInput),
        FxRateAdminError::ContentConflict
        | FxRateAdminError::SourceRevisionConflict { .. }
        | FxRateAdminError::SourceStateConflict
        | FxRateAdminError::RefreshInProgress => Some(OperationResult::Conflict),
        FxRateAdminError::CursorNotFound => Some(OperationResult::NotFound),
        FxRateAdminError::Persistence(error) => super::audit::persistence_failure(error),
        FxRateAdminError::AuditUnavailable(_)
        | FxRateAdminError::Unavailable
        | FxRateAdminError::Internal => Some(OperationResult::StorageUnavailable),
        FxRateAdminError::CommittedSourceUnavailable { .. } | FxRateAdminError::MutationTask => {
            None
        }
    }
}

pub(in crate::service) fn fx_execution_failure(
    error: &FxRateServiceError,
) -> crate::service::operation_audit::execution::ExecutionOutcome {
    use crate::service::operation_audit::execution::ExecutionOutcome;
    match error {
        FxRateServiceError::RefreshInProgress => {
            ExecutionOutcome::Failed(OperationResult::Conflict)
        }
        FxRateServiceError::Provider(_) => {
            ExecutionOutcome::Failed(OperationResult::TransportFailed)
        }
        FxRateServiceError::Repository(FxRateRepositoryError::Persistence(error)) => {
            super::audit::persistence_failure(error)
                .map_or(ExecutionOutcome::Unknown, ExecutionOutcome::Failed)
        }
        FxRateServiceError::Repository(
            FxRateRepositoryError::Candidate(_)
            | FxRateRepositoryError::InvalidObservation(_)
            | FxRateRepositoryError::Conversion(_),
        ) => ExecutionOutcome::Failed(OperationResult::InvalidInput),
        FxRateServiceError::Repository(
            FxRateRepositoryError::ContentConflict
            | FxRateRepositoryError::SourceRevisionConflict { .. }
            | FxRateRepositoryError::AutomaticSourceDisabled,
        ) => ExecutionOutcome::Failed(OperationResult::Conflict),
        FxRateServiceError::Repository(_) => ExecutionOutcome::Unknown,
        FxRateServiceError::AuditUnavailable(_) => ExecutionOutcome::Unknown,
    }
}

#[cfg(test)]
mod tests;
