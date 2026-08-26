use std::sync::Arc;

use chrono::{TimeZone, Utc};
use serde::Serialize;
use thiserror::Error;
use uuid::Uuid;

use crate::{
    cost::rate_card::CurrencyCode,
    database::fx_rate::{
        AppendFxObservationResult, FxManualObservationInput, FxRateFactCursor, FxRateFactListPage,
        FxRateRepository, FxRateRepositoryError, PersistedFxRateObservation,
        PersistedFxRateSourceState,
    },
    fx::{FxRatePair, FxRatio},
    schema::enum_def::{FxObservationKind, FxRateDerivation, FxRateProvider},
    service::{
        cost_analysis::CostAnalysisTimezone,
        fx_rate::{
            FxAutomaticRefreshOutcome, FxAutomaticSourceCommandOutcome, FxRateService,
            FxRateServiceError,
        },
    },
};

use super::{
    audit::{AdminAuditEvent, AdminAuditField},
    await_cancellation_safe,
    mutation::{AdminMutationEffect, AdminMutationRunner},
};

const RATE_PICOS_DENOMINATOR: i64 = 1_000_000_000_000;
pub const FX_STALE_AFTER_MS: i64 = 7 * 24 * 60 * 60 * 1_000;

#[derive(Debug, Error)]
pub enum FxRateAdminError {
    #[error(transparent)]
    Repository(#[from] FxRateRepositoryError),
    #[error(transparent)]
    Service(#[from] FxRateServiceError),
    #[error("FX manager mutation task failed")]
    MutationTask,
    #[error("invalid FX manager command: {0}")]
    Validation(&'static str),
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
    pub provider: FxRateProvider,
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
    pub active_provider: FxRateProvider,
    pub pending_provider: Option<FxRateProvider>,
    pub manual_override: bool,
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
    pub provider_date: String,
    pub published_at: i64,
    pub fetched_at: i64,
    pub effective_at: i64,
    pub created_at: i64,
    pub manual_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxRateFactPageView {
    pub items: Vec<FxRateFactView>,
    pub next_cursor_created_at: Option<i64>,
    pub next_cursor_id: Option<i64>,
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
            now,
        ))
    }

    pub async fn list_facts(
        &self,
        cursor: Option<FxRateFactCursor>,
        limit: i64,
    ) -> Result<FxRateFactPageView, FxRateAdminError> {
        let FxRateFactListPage { items, next_cursor } =
            FxRateRepository::list_facts(&self.mutation_runner.database(), cursor, limit).await?;
        Ok(FxRateFactPageView {
            items: items
                .into_iter()
                .map(|item| project_fact(&item.observation, item.fact.id))
                .collect::<Result<Vec<_>, _>>()?,
            next_cursor_created_at: next_cursor.map(|cursor| cursor.created_at),
            next_cursor_id: next_cursor.map(|cursor| cursor.id),
        })
    }

    pub async fn get_fact(&self, fact_id: i64) -> Result<Option<FxRateFactView>, FxRateAdminError> {
        let database = self.mutation_runner.database();
        let Some(fact) = FxRateRepository::load_fact(&database, fact_id).await? else {
            return Ok(None);
        };
        let observation = FxRateRepository::load_observation(&database, fact.observation_id)
            .await?
            .ok_or_else(|| {
                FxRateRepositoryError::Integrity(
                    "FX fact references a missing observation".to_string(),
                )
            })?;
        project_fact(&observation, fact.id).map(Some)
    }

    pub async fn record_manual(
        &self,
        command: RecordManualFxRateCommand,
    ) -> Result<ManualFxRateResult, FxRateAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.record_manual_owned(command).await })
            .await
            .map_err(|_| FxRateAdminError::MutationTask)?
    }

    async fn record_manual_owned(
        &self,
        command: RecordManualFxRateCommand,
    ) -> Result<ManualFxRateResult, FxRateAdminError> {
        if command.rate_picos <= 0 {
            return Err(FxRateAdminError::Validation(
                "rate_picos must be a positive decimal string",
            ));
        }
        let pair = FxRatePair::try_new(command.base_currency, command.quote_currency)
            .map_err(FxRateRepositoryError::from)?;
        let ratio = FxRatio::try_new(command.rate_picos, RATE_PICOS_DENOMINATOR)
            .map_err(FxRateRepositoryError::Conversion)?;
        let now = current_time_ms();
        let server_local_date = Utc
            .timestamp_millis_opt(now)
            .single()
            .ok_or(FxRateAdminError::Validation("current time is invalid"))?
            .with_timezone(&self.timezone.timezone())
            .date_naive();
        let result = self
            .fx_rate
            .record_manual(FxManualObservationInput::try_new(
                command.operation_id,
                pair.clone(),
                ratio,
                command.reason,
                now,
                server_local_date,
            )?)
            .await?;
        let direct_fact_id = result
            .observation
            .facts
            .iter()
            .find(|fact| fact.candidate.pair() == &pair)
            .map(|fact| fact.id)
            .ok_or_else(|| {
                FxRateRepositoryError::Integrity(
                    "manual FX observation contains no direct fact".to_string(),
                )
            })?;
        self.run_audit(
            "manual",
            "manual",
            Some(format!("{}/{}", pair.base(), pair.quote())),
            Some(direct_fact_id),
            result.source_state.revision,
        )
        .await;
        self.project_manual_result(result, now).await
    }

    pub async fn configure_automatic_source(
        &self,
        command: ConfigureAutomaticFxSourceCommand,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        let service = self.clone();
        await_cancellation_safe(
            async move { service.configure_automatic_source_owned(command).await },
        )
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }

    async fn configure_automatic_source_owned(
        &self,
        command: ConfigureAutomaticFxSourceCommand,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        if command.expected_revision < 0 {
            return Err(FxRateAdminError::Validation(
                "expected_revision must be non-negative",
            ));
        }
        let now = current_time_ms();
        let server_local_date = local_date(now, self.timezone)?;
        let outcome = self
            .fx_rate
            .configure_automatic_source(
                command.expected_revision,
                command.enabled,
                command.provider,
                now,
                server_local_date,
            )
            .await?;
        let state = final_source_state(&outcome);
        self.run_audit(
            if command.enabled { "enable" } else { "disable" },
            provider_name(command.provider),
            None,
            refresh_observation_id(outcome.refresh.as_ref()),
            state.revision,
        )
        .await;
        self.project_refresh(outcome.refresh, state, now).await
    }

    pub async fn refresh(&self) -> Result<FxRefreshResult, FxRateAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.refresh_owned().await })
            .await
            .map_err(|_| FxRateAdminError::MutationTask)?
    }

    async fn refresh_owned(&self) -> Result<FxRefreshResult, FxRateAdminError> {
        let now = current_time_ms();
        let outcome = self
            .fx_rate
            .refresh(now, local_date(now, self.timezone)?)
            .await?;
        let state = refresh_source_state(&outcome).clone();
        self.run_audit(
            "refresh",
            provider_name(state.pending_provider.unwrap_or(state.active_provider)),
            None,
            refresh_observation_id(Some(&outcome)),
            state.revision,
        )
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
                now,
            ),
        })
    }

    async fn run_audit(
        &self,
        action: &'static str,
        source: &'static str,
        pair: Option<String>,
        fact_id: Option<i64>,
        revision: i64,
    ) {
        let mut fields = vec![
            AdminAuditField::new("action", action),
            AdminAuditField::new("source", source),
        ];
        fields.extend(AdminAuditField::optional("pair", pair));
        fields.extend(AdminAuditField::optional("fact_id", fact_id));
        fields.push(AdminAuditField::new("revision", revision));
        let _ = self
            .mutation_runner
            .execute(&[AdminMutationEffect::audit(AdminAuditEvent::with_fields(
                "manager.fx_rate_mutation",
                fields,
            ))])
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
        .ok_or_else(|| {
            FxRateRepositoryError::Integrity("FX fact view target is missing".to_string())
        })?;
    Ok(FxRateFactView {
        id: fact.id,
        observation_id: observation.id,
        observation_kind: observation.candidate.kind(),
        source: match observation.candidate.kind() {
            FxObservationKind::Automatic => provider_name(observation.database_provider),
            FxObservationKind::Manual => "manual",
        }
        .to_string(),
        base_currency: fact.candidate.pair().base().to_string(),
        quote_currency: fact.candidate.pair().quote().to_string(),
        rate_numerator: fact.candidate.ratio().numerator().to_string(),
        rate_denominator: fact.candidate.ratio().denominator().to_string(),
        derivation: fact.candidate.derivation(),
        parent_fact_ids: fact.parent_fact_ids.clone(),
        provider_date: fact.provider_date.to_string(),
        published_at: fact.published_at,
        fetched_at: observation.fetched_at,
        effective_at: fact.effective_at,
        created_at: fact.created_at,
        manual_reason: observation.manual_reason.clone(),
    })
}

fn project_status(
    state: PersistedFxRateSourceState,
    latest_fact_id: Option<i64>,
    latest_observation_id: Option<i64>,
    now: i64,
) -> FxRateStatus {
    let now = now.max(0);
    let stale_age_ms = state
        .last_success_at
        .map(|last| if now > last { now - last } else { 0 });
    let health = if state.manual_override {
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
        source_state: source_state_view(state),
    }
}

fn source_state_view(state: PersistedFxRateSourceState) -> FxSourceStateView {
    FxSourceStateView {
        automatic_enabled: state.automatic_enabled,
        active_provider: state.active_provider,
        pending_provider: state.pending_provider,
        manual_override: state.manual_override,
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
        .ok_or(FxRateAdminError::Validation("current time is invalid"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        database::TestDatabase,
        service::{admin::mutation::AdminMutationRunner, catalog::CatalogService},
    };

    fn source_state(
        automatic_enabled: bool,
        manual_override: bool,
        last_success_at: Option<i64>,
        last_error_code: Option<&str>,
    ) -> PersistedFxRateSourceState {
        PersistedFxRateSourceState {
            automatic_enabled,
            active_provider: FxRateProvider::Ecb,
            pending_provider: None,
            manual_override,
            revision: 3,
            last_attempt_at: last_success_at,
            last_success_at,
            last_error_code: last_error_code.map(str::to_string),
            updated_at: 1,
        }
    }

    #[test]
    fn health_projector_covers_all_closed_states_and_exact_stale_boundary() {
        assert_eq!(
            project_status(source_state(true, false, None, None), None, None, 1).health,
            FxSourceHealth::Missing
        );
        assert_eq!(
            project_status(
                source_state(true, false, None, Some("FETCH_TIMEOUT")),
                None,
                None,
                1
            )
            .health,
            FxSourceHealth::FetchFailed
        );
        assert_eq!(
            project_status(source_state(false, false, None, None), None, None, 1).health,
            FxSourceHealth::Disabled
        );
        assert_eq!(
            project_status(
                source_state(false, true, Some(1), None),
                Some(2),
                Some(3),
                1
            )
            .health,
            FxSourceHealth::ManualOverride
        );
        assert_eq!(
            project_status(
                source_state(true, false, Some(1), None),
                Some(2),
                Some(3),
                1 + FX_STALE_AFTER_MS,
            )
            .health,
            FxSourceHealth::Healthy
        );
        assert_eq!(
            project_status(
                source_state(true, false, Some(1), None),
                Some(2),
                Some(3),
                2 + FX_STALE_AFTER_MS,
            )
            .health,
            FxSourceHealth::Stale
        );
        assert_eq!(
            project_status(
                source_state(true, false, Some(1), Some("FETCH_TIMEOUT")),
                Some(2),
                Some(3),
                2,
            )
            .health,
            FxSourceHealth::FetchFailed
        );
    }

    #[tokio::test]
    async fn manual_mutation_is_cancellation_safe_and_audits_no_reason_or_rate() {
        let database = TestDatabase::new_sqlite_default("r76-fx-admin-service.sqlite").await;
        let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
        let runner = Arc::new(AdminMutationRunner::new(catalog));
        let service = FxRateAdminService::new(
            Arc::clone(&runner),
            Arc::new(FxRateService::new(
                database.runtime(),
                Arc::new(reqwest::Client::new()),
            )),
            CostAnalysisTimezone::parse("UTC").unwrap(),
        );
        assert_eq!(
            service.status_at(1).await.unwrap().health,
            FxSourceHealth::Missing
        );
        let result = service
            .record_manual(RecordManualFxRateCommand {
                operation_id: Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040510").unwrap(),
                base_currency: CurrencyCode::parse("USD").unwrap(),
                quote_currency: CurrencyCode::parse("CNY").unwrap(),
                rate_picos: 7_250_000_000_000,
                reason: "private operator evidence".to_string(),
            })
            .await
            .unwrap();
        assert!(result.created);
        assert_eq!(result.status.health, FxSourceHealth::ManualOverride);
        let events = runner.drain_audit_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_name(), "manager.fx_rate_mutation");
        let field_names = events[0]
            .fields()
            .iter()
            .map(|field| field.key())
            .collect::<Vec<_>>();
        assert_eq!(
            field_names,
            vec!["action", "source", "pair", "fact_id", "revision"]
        );
        assert!(
            events[0]
                .fields()
                .iter()
                .all(|field| !field.value().contains("private operator evidence"))
        );
    }
}
