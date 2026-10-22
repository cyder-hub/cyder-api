use super::{
    audit::{MutationCommandActor, PreparedMutationAudit},
    await_cancellation_safe,
    event::{AdminMutationEvent, AdminMutationEventField},
    mutation::{AdminMutationEffect, AdminMutationRunner},
};
use crate::service::{
    fx_rate::{FxRateService, FxRateServiceError, FxRateState, FxRefreshOutcome},
    operation_audit::{
        VerifiedOperationActor,
        execution::{ExecutionAudit, ExecutionOutcome},
    },
};
use cyder_database::fx_rate::v2::{
    FxFactCursorV2, FxRateRepositoryErrorV2, FxRateRepositoryV2 as Repository,
};
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    fx::{
        FxRatio,
        v2::{
            FxControlStateV2, FxErrorV2, FxFactCandidateV2, FxRateFactV2, FxSourceV2, FxStatePairV2,
        },
    },
    operation_audit::{
        AuditSummary, OperationKind, OperationLinks, OperationResult, OperationTarget,
    },
    system_setting::SystemSettingError,
};
use serde::Serialize;
use std::sync::Arc;
use thiserror::Error;

const RATE_PICOS_DENOMINATOR: i64 = 1_000_000_000_000;
pub const FX_STALE_AFTER_MS: i64 = 7 * 24 * 60 * 60 * 1_000;
pub const MAX_FX_FACT_LIST_LIMIT: i64 = 200;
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
    #[error("FX configuration was saved; read current state before retrying")]
    CommittedSourceUnavailable { pair: FxStatePairV2 },
    #[error(transparent)]
    Persistence(cyder_database::error::PersistenceError),
    #[error("invalid FX manager command: {0}")]
    Validation(String),
    #[error("FX fact cursor was not found")]
    CursorNotFound,
    #[error("FX setting revision or current fact changed")]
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
impl From<FxRateRepositoryErrorV2> for FxRateAdminError {
    fn from(error: FxRateRepositoryErrorV2) -> Self {
        match error {
            FxRateRepositoryErrorV2::Domain(
                FxErrorV2::StateConflict | FxErrorV2::Setting(SystemSettingError::RevisionConflict),
            ) => Self::SourceStateConflict,
            FxRateRepositoryErrorV2::Domain(_) => Self::Internal,
            FxRateRepositoryErrorV2::InvalidQuery => {
                Self::Validation("FX query limit or timestamp is invalid".into())
            }
            FxRateRepositoryErrorV2::CursorNotFound => Self::CursorNotFound,
            FxRateRepositoryErrorV2::Persistence(error) => Self::Persistence(error),
            FxRateRepositoryErrorV2::Setting(_) | FxRateRepositoryErrorV2::Database(_) => {
                Self::Internal
            }
        }
    }
}
impl From<FxRateServiceError> for FxRateAdminError {
    fn from(error: FxRateServiceError) -> Self {
        match error {
            FxRateServiceError::Repository(error) => error.into(),
            FxRateServiceError::Domain(error) => FxRateRepositoryErrorV2::Domain(error).into(),
            FxRateServiceError::RefreshInProgress => Self::RefreshInProgress,
        }
    }
}
fn domain(error: FxErrorV2) -> FxRateAdminError {
    match error {
        FxErrorV2::StateConflict | FxErrorV2::Setting(SystemSettingError::RevisionConflict) => {
            FxRateAdminError::SourceStateConflict
        }
        FxErrorV2::Setting(_) => FxRateAdminError::Internal,
        other => FxRateAdminError::Validation(other.to_string()),
    }
}
#[derive(Clone, Debug)]
pub struct RecordManualFxRateCommand {
    pub expected_revision: i64,
    pub expected_fact_id: Option<i64>,
    pub rate_picos: i64,
    pub reason: Option<String>,
}
#[derive(Clone, Copy, Debug)]
pub struct ConfigureAutomaticFxSourceCommand {
    pub expected_revision: i64,
    pub expected_fact_id: Option<i64>,
    pub enabled: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxRateFactCursor {
    pub effective_at: i64,
    pub id: i64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxSourceHealth {
    Missing,
    NotRefreshed,
    Healthy,
    Stale,
    FetchFailed,
    ManualOverride,
    Disabled,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxRateStatus {
    pub health: FxSourceHealth,
    pub automatic_enabled: bool,
    pub revision: i64,
    pub current_fact_id: Option<i64>,
    pub updated_at: i64,
    pub last_attempt_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_error_code: Option<String>,
    pub stale_after_ms: i64,
    pub stale_age_ms: Option<i64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxRateFactView {
    pub id: i64,
    pub base_currency: String,
    pub quote_currency: String,
    pub rate_numerator: String,
    pub rate_denominator: String,
    pub source: String,
    pub provider_date: Option<String>,
    pub manual_reason: Option<String>,
    pub effective_at: i64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxRateFactPageView {
    pub items: Vec<FxRateFactView>,
    pub next_cursor_effective_at: Option<i64>,
    pub next_cursor_id: Option<i64>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxExactRatioView {
    pub rate_numerator: String,
    pub rate_denominator: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxCurrentRatesView {
    pub as_of: i64,
    pub current: Option<FxRateFactView>,
    pub inverse: Option<FxExactRatioView>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ManualFxRateResult {
    pub created: bool,
    pub changed: bool,
    pub fact: FxRateFactView,
    pub status: FxRateStatus,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FxRefreshResultKind {
    Unchanged,
    Disabled,
    Discarded,
    Succeeded,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FxRefreshResult {
    pub outcome: FxRefreshResultKind,
    pub created: Option<bool>,
    pub fact_id: Option<i64>,
    pub error_code: Option<String>,
    pub status: FxRateStatus,
}

#[derive(Clone)]
pub struct FxRateAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
    fx_rate: Arc<FxRateService>,
}
impl FxRateAdminService {
    pub(crate) fn new(
        mutation_runner: Arc<AdminMutationRunner>,
        fx_rate: Arc<FxRateService>,
    ) -> Self {
        Self {
            mutation_runner,
            fx_rate,
        }
    }
    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }
    pub async fn status(&self) -> Result<FxRateStatus, FxRateAdminError> {
        self.status_at(self.fx_rate.now_ms()).await
    }
    pub async fn status_at(&self, now: i64) -> Result<FxRateStatus, FxRateAdminError> {
        Ok(project_status(&self.fx_rate.state().await?, now))
    }
    pub async fn list_facts(
        &self,
        cursor: Option<FxRateFactCursor>,
        limit: i64,
    ) -> Result<FxRateFactPageView, FxRateAdminError> {
        let page = Repository::list(
            &self.mutation_runner.database(),
            cursor.map(|c| FxFactCursorV2 {
                effective_at: c.effective_at,
                id: c.id,
            }),
            limit,
        )
        .await?;
        Ok(FxRateFactPageView {
            items: page.items.iter().map(project_fact).collect(),
            next_cursor_effective_at: page.next_cursor.map(|c| c.effective_at),
            next_cursor_id: page.next_cursor.map(|c| c.id),
        })
    }
    pub async fn get_fact(&self, id: i64) -> Result<Option<FxRateFactView>, FxRateAdminError> {
        Ok(Repository::fact(&self.mutation_runner.database(), id)
            .await?
            .as_ref()
            .map(project_fact))
    }
    pub async fn current(&self) -> Result<FxCurrentRatesView, FxRateAdminError> {
        let as_of = self.fx_rate.now_ms();
        let fact = Repository::effective_at(&self.mutation_runner.database(), as_of).await?;
        Ok(FxCurrentRatesView {
            as_of,
            current: fact.as_ref().map(project_fact),
            inverse: fact.as_ref().map(|f| {
                let r = f.candidate().ratio().inverse();
                FxExactRatioView {
                    rate_numerator: r.numerator().to_string(),
                    rate_denominator: r.denominator().to_string(),
                }
            }),
        })
    }
    pub(crate) async fn record_manual_audited(
        &self,
        actor: &VerifiedOperationActor,
        command: RecordManualFxRateCommand,
    ) -> Result<ManualFxRateResult, FxRateAdminError> {
        actor.mark_command_started();
        let service = self.clone();
        let actor = actor.clone();
        await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &actor,
                OperationKind::FxManualRecord,
                None,
                service.record_manual_owned(MutationCommandActor::Verified(actor.clone()), command),
                fx_failure,
            )
            .await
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
        let expected = FxStatePairV2::try_new(command.expected_revision, command.expected_fact_id)
            .map_err(domain)?;
        let ratio = FxRatio::try_new(command.rate_picos, RATE_PICOS_DENOMINATOR)
            .map_err(|e| FxRateAdminError::Validation(e.to_string()))?;
        let candidate =
            FxFactCandidateV2::manual(ratio, command.reason.as_deref()).map_err(domain)?;
        let audit = actor.prepare(
            &self.mutation_runner,
            OperationKind::FxManualRecord,
            OperationTarget::Fx {},
            AuditSummary::Fx {
                base_currency: Some(CurrencyCode::parse("USD").expect("fixed currency")),
                quote_currency: Some(CurrencyCode::parse("CNY").expect("fixed currency")),
                rate_numerator: Some(ratio.numerator()),
                rate_denominator: Some(ratio.denominator()),
                automatic_enabled: None,
            },
            None,
            OperationLinks::default(),
        )?;
        let result = match &audit {
            PreparedMutationAudit::Required(evidence) => {
                self.fx_rate
                    .manual_audited(expected, candidate, evidence.clone())
                    .await?
            }
            #[cfg(test)]
            PreparedMutationAudit::HistoricalFixture => {
                self.fx_rate.manual(expected, candidate).await?
            }
        };
        if result.changed {
            audit.record_sync(&self.mutation_runner, true).await;
            let fact = result.state.current().ok_or(FxRateAdminError::Internal)?;
            self.emit_mutation_event(
                FxRateMutationEventKind::ManualRecorded,
                vec![
                    AdminMutationEventField::new("base_currency", "USD"),
                    AdminMutationEventField::new("quote_currency", "CNY"),
                    AdminMutationEventField::new("fact_id", fact.id()),
                    AdminMutationEventField::new("revision", result.state.pair().revision()),
                ],
            )
            .await;
        }
        Ok(ManualFxRateResult {
            created: result.created,
            changed: result.changed,
            fact: project_fact(result.state.current().ok_or(FxRateAdminError::Internal)?),
            status: self.project_control(result.state),
        })
    }
    pub(crate) async fn configure_automatic_source_audited(
        &self,
        actor: &VerifiedOperationActor,
        command: ConfigureAutomaticFxSourceCommand,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        actor.mark_command_started();
        let service = self.clone();
        let actor = actor.clone();
        await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &actor,
                OperationKind::FxSourceConfigure,
                None,
                service.configure_owned(MutationCommandActor::Verified(actor.clone()), command),
                fx_failure,
            )
            .await
        })
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }
    #[cfg(test)]
    pub async fn configure_automatic_source(
        &self,
        command: ConfigureAutomaticFxSourceCommand,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .configure_owned(MutationCommandActor::HistoricalFixture, command)
                .await
        })
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }
    async fn configure_owned(
        &self,
        actor: MutationCommandActor,
        command: ConfigureAutomaticFxSourceCommand,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        // A complete no-op has no prepared audit, but it still requires the
        // same verified route permission as a mutating configuration command.
        match &actor {
            MutationCommandActor::Verified(principal) => {
                if principal.permission() != OperationKind::FxSourceConfigure.permission() {
                    return Err(FxRateAdminError::AuditUnavailable(
                        cyder_domain::operation_audit::OperationAuditError::Forbidden.into(),
                    ));
                }
            }
            #[cfg(test)]
            MutationCommandActor::HistoricalFixture => {}
        }
        let expected = FxStatePairV2::try_new(command.expected_revision, command.expected_fact_id)
            .map_err(domain)?;
        // control() locks setting then reads fact in one transaction. A complete
        // target linearizes at that read. A change is checked again under the
        // write lock; its audit uses the checked revision, without saturation.
        let state = self.fx_rate.state().await?;
        let preview = state
            .control
            .plan_toggle(expected, command.enabled, self.fx_rate.now_ms())
            .map_err(domain)?;
        if preview.setting() == state.control.setting() {
            return Ok(self.project_unchanged(state));
        }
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
            Some(preview.setting().revision()),
            OperationLinks::default(),
        )?;
        let configured = match &audit {
            PreparedMutationAudit::Required(evidence) => {
                self.fx_rate
                    .toggle_audited(expected, command.enabled, evidence.clone())
                    .await?
            }
            #[cfg(test)]
            PreparedMutationAudit::HistoricalFixture => {
                self.fx_rate.toggle(expected, command.enabled).await?
            }
        };
        if configured.changed {
            audit.record_sync(&self.mutation_runner, true).await;
            let mut fields = vec![
                AdminMutationEventField::new("fx_rate_provider", "ecb"),
                AdminMutationEventField::new("revision", configured.state.pair().revision()),
            ];
            fields.extend(AdminMutationEventField::optional(
                "fact_id",
                configured.state.pair().current_fact_id(),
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
        }
        if !configured.refresh_immediately {
            let mut result = self.project_unchanged(FxRateState {
                control: configured.state,
                refresh: self.fx_rate.process_status(),
            });
            if configured.changed && !command.enabled {
                result.outcome = FxRefreshResultKind::Disabled;
            }
            return Ok(result);
        }
        let pair = configured.state.pair();
        let followup = match actor {
            MutationCommandActor::Verified(actor) => self.refresh_verified(&actor).await,
            #[cfg(test)]
            MutationCommandActor::HistoricalFixture => {
                self.fx_rate.refresh().await.map_err(Into::into)
            }
        }
        .map_err(|_| FxRateAdminError::CommittedSourceUnavailable { pair })?;
        Ok(self.project_refresh(followup))
    }
    pub(crate) async fn refresh_audited(
        &self,
        actor: &VerifiedOperationActor,
    ) -> Result<FxRefreshResult, FxRateAdminError> {
        actor.mark_command_started();
        let service = self.clone();
        let actor = actor.clone();
        await_cancellation_safe(async move {
            let outcome = service.refresh_verified(&actor).await?;
            let projected = service.project_refresh(outcome);
            service.emit_refresh_event(&projected).await;
            Ok(projected)
        })
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }
    #[cfg(test)]
    pub async fn refresh(&self) -> Result<FxRefreshResult, FxRateAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            let outcome = service.fx_rate.refresh().await?;
            let projected = service.project_refresh(outcome);
            service.emit_refresh_event(&projected).await;
            Ok(projected)
        })
        .await
        .map_err(|_| FxRateAdminError::MutationTask)?
    }
    async fn refresh_verified(
        &self,
        actor: &VerifiedOperationActor,
    ) -> Result<FxRefreshOutcome, FxRateAdminError> {
        let guard = ExecutionAudit::start(
            Arc::clone(self.mutation_runner.operation_audit()),
            actor,
            OperationKind::FxRefresh,
            OperationTarget::Fx {},
            OperationLinks::default(),
        )
        .await?;
        let outcome = self.fx_rate.refresh().await;
        let execution = match &outcome {
            Ok(FxRefreshOutcome::Failed { .. }) => {
                ExecutionOutcome::Failed(OperationResult::TransportFailed)
            }
            Ok(_) => ExecutionOutcome::Succeeded,
            Err(error) => fx_execution_failure(error),
        };
        guard.finish(execution, None).await;
        Ok(outcome?)
    }
    fn project_control(&self, control: FxControlStateV2) -> FxRateStatus {
        project_status(
            &FxRateState {
                control,
                refresh: self.fx_rate.process_status(),
            },
            self.fx_rate.now_ms(),
        )
    }
    fn project_unchanged(&self, state: FxRateState) -> FxRefreshResult {
        FxRefreshResult {
            outcome: FxRefreshResultKind::Unchanged,
            created: None,
            fact_id: state.control.pair().current_fact_id(),
            error_code: None,
            status: project_status(&state, self.fx_rate.now_ms()),
        }
    }
    fn project_refresh(&self, outcome: FxRefreshOutcome) -> FxRefreshResult {
        let (kind, created, error_code, state) = match outcome {
            FxRefreshOutcome::Disabled { state } => {
                (FxRefreshResultKind::Disabled, None, None, state)
            }
            FxRefreshOutcome::Discarded { state } => {
                (FxRefreshResultKind::Discarded, None, None, state)
            }
            FxRefreshOutcome::Succeeded { result, state } => (
                FxRefreshResultKind::Succeeded,
                Some(result.created),
                None,
                state,
            ),
            FxRefreshOutcome::Failed { error_code, state } => (
                FxRefreshResultKind::Failed,
                None,
                Some(error_code.as_str().to_owned()),
                state,
            ),
        };
        FxRefreshResult {
            outcome: kind,
            created,
            fact_id: state.control.pair().current_fact_id(),
            error_code,
            status: project_status(&state, self.fx_rate.now_ms()),
        }
    }
    async fn emit_refresh_event(&self, result: &FxRefreshResult) {
        let mut fields = vec![
            AdminMutationEventField::new("fx_rate_provider", "ecb"),
            AdminMutationEventField::new("revision", result.status.revision),
        ];
        fields.extend(AdminMutationEventField::optional("fact_id", result.fact_id));
        self.emit_mutation_event(FxRateMutationEventKind::RefreshCompleted, fields)
            .await
    }
    async fn emit_mutation_event(
        &self,
        event: FxRateMutationEventKind,
        fields: Vec<AdminMutationEventField>,
    ) {
        let _ = self
            .mutation_runner
            .execute(
                &[AdminMutationEffect::event(AdminMutationEvent::with_fields(
                    event.event_name(),
                    fields,
                ))],
            )
            .await;
    }
}
fn project_fact(fact: &FxRateFactV2) -> FxRateFactView {
    FxRateFactView {
        id: fact.id(),
        base_currency: "USD".into(),
        quote_currency: "CNY".into(),
        rate_numerator: fact.candidate().ratio().numerator().to_string(),
        rate_denominator: fact.candidate().ratio().denominator().to_string(),
        source: fact.candidate().source().as_str().into(),
        provider_date: fact.candidate().provider_date().map(|d| d.to_string()),
        manual_reason: fact.candidate().manual_reason().map(str::to_owned),
        effective_at: fact.effective_at(),
    }
}
fn project_status(state: &FxRateState, now: i64) -> FxRateStatus {
    let current = state.control.current();
    let refresh = &state.refresh;
    let stale_age_ms = refresh
        .last_success_at()
        .map(|at| if now > at { now - at } else { 0 });
    let health = if current.is_none() {
        if refresh.last_error_code().is_some() {
            FxSourceHealth::FetchFailed
        } else {
            FxSourceHealth::Missing
        }
    } else if !state.control.automatic_enabled() {
        if current.is_some_and(|f| f.candidate().source() == FxSourceV2::Manual) {
            FxSourceHealth::ManualOverride
        } else {
            FxSourceHealth::Disabled
        }
    } else if refresh.last_error_code().is_some() {
        FxSourceHealth::FetchFailed
    } else if stale_age_ms.is_some_and(|age| age > FX_STALE_AFTER_MS) {
        FxSourceHealth::Stale
    } else if refresh.last_success_at().is_some() {
        FxSourceHealth::Healthy
    } else {
        FxSourceHealth::NotRefreshed
    };
    FxRateStatus {
        health,
        automatic_enabled: state.control.automatic_enabled(),
        revision: state.control.pair().revision(),
        current_fact_id: state.control.pair().current_fact_id(),
        updated_at: state.control.setting().updated_at(),
        last_attempt_at: refresh.last_attempt_at(),
        last_success_at: refresh.last_success_at(),
        last_error_code: refresh.last_error_code().map(|c| c.as_str().to_owned()),
        stale_after_ms: FX_STALE_AFTER_MS,
        stale_age_ms,
    }
}
fn fx_failure(error: &FxRateAdminError) -> Option<OperationResult> {
    match error {
        FxRateAdminError::Validation(_) => Some(OperationResult::InvalidInput),
        FxRateAdminError::SourceStateConflict | FxRateAdminError::RefreshInProgress => {
            Some(OperationResult::Conflict)
        }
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
pub(in crate::service) fn fx_execution_failure(error: &FxRateServiceError) -> ExecutionOutcome {
    match error {
        FxRateServiceError::RefreshInProgress => {
            ExecutionOutcome::Failed(OperationResult::Conflict)
        }
        FxRateServiceError::Repository(FxRateRepositoryErrorV2::Persistence(error)) => {
            super::audit::persistence_failure(error)
                .map_or(ExecutionOutcome::Unknown, ExecutionOutcome::Failed)
        }
        FxRateServiceError::Domain(_)
        | FxRateServiceError::Repository(
            FxRateRepositoryErrorV2::Domain(_) | FxRateRepositoryErrorV2::InvalidQuery,
        ) => ExecutionOutcome::Failed(OperationResult::StorageUnavailable),
        FxRateServiceError::Repository(_) => ExecutionOutcome::Unknown,
    }
}
#[cfg(test)]
mod tests;
