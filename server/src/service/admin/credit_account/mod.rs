#[cfg(test)]
use cyder_database::api_key::ApiKeyCreditAccountSummary;
use std::sync::Arc;

use chrono::Utc;
use serde::Serialize;
use thiserror::Error;
use uuid::Uuid;

use {
    crate::service::runtime::credit::{
        CreditRuntimeMutationError, CreditRuntimeService, CreditRuntimeStoreError,
    },
    cyder_database::{
        credit_account::{
            CreditAccountRepository, CreditAccountRepositoryError, CreditAccountSnapshot,
            CreditTransactionCursor, CreditTransactionPage, ManagerAdjustmentInput,
            PersistedCreditTransaction,
        },
        credit_replenishment::{
            CreditReplenishmentPlanSnapshot, CreditReplenishmentRepository,
            CreditReplenishmentRepositoryError,
        },
        error::PersistenceError,
    },
    cyder_domain::cost::{MoneyOutputError, picos_to_json_safe_micros},
    cyder_domain::credit::{
        AccountCurrency, CreditAdjustmentOperation, CreditAmountError, CreditLedgerError,
        CreditReplenishmentPlanPayload, ManagerAmountMicros,
    },
    cyder_domain::enums::{
        CreditAccountStatus, CreditReplenishmentInterval, CreditReplenishmentMode,
        CreditTransactionKind,
    },
};

use super::{
    await_cancellation_safe,
    event::{AdminMutationEvent, AdminMutationEventField},
    mutation::{AdminCatalogInvalidation, AdminMutationEffect, AdminMutationRunner},
};

#[derive(Debug, Error)]
pub enum CreditAccountAdminError {
    #[error("credit account mutation task failed before publishing its state")]
    MutationTask,
    #[error(transparent)]
    Account(#[from] CreditAccountRepositoryError),
    #[error(transparent)]
    Replenishment(#[from] CreditReplenishmentRepositoryError),
    #[error(transparent)]
    Money(#[from] MoneyOutputError),
    #[error("credit account currency cannot change while {0} request(s) are in flight")]
    CurrencyChangeInFlight(u32),
    #[error(transparent)]
    Runtime(#[from] CreditRuntimeStoreError),
    #[error("request history lookup failed")]
    RequestHistory(#[from] PersistenceError),
    #[error("credit consumption query is invalid: {0}")]
    ConsumptionValidation(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CreditAccountAdminFailure {
    Validation(String),
    CursorNotFound,
    Conflict(String),
    NotFound(String),
    Unavailable,
    Internal,
}

impl CreditAccountAdminError {
    pub(crate) fn failure(&self) -> CreditAccountAdminFailure {
        match self {
            Self::MutationTask | Self::Runtime(_) => CreditAccountAdminFailure::Unavailable,
            Self::RequestHistory(_) => CreditAccountAdminFailure::Internal,
            Self::Money(_) => CreditAccountAdminFailure::Internal,
            Self::ConsumptionValidation(message) => {
                CreditAccountAdminFailure::Validation(message.clone())
            }
            Self::CurrencyChangeInFlight(_) => {
                CreditAccountAdminFailure::Conflict(self.to_string())
            }
            Self::Account(error) =>
            {
                #[allow(unreachable_patterns)]
                match error {
                    CreditAccountRepositoryError::AccountNotFound(id) => {
                        CreditAccountAdminFailure::NotFound(format!(
                            "credit account {id} was not found"
                        ))
                    }
                    CreditAccountRepositoryError::CursorNotFound => {
                        CreditAccountAdminFailure::CursorNotFound
                    }
                    CreditAccountRepositoryError::OperationConflict(_)
                    | CreditAccountRepositoryError::AccountRevisionConflict { .. }
                    | CreditAccountRepositoryError::CurrencyChangeBlocked
                    | CreditAccountRepositoryError::AccountClosed(_)
                    | CreditAccountRepositoryError::Amount(CreditAmountError::ArithmeticOverflow)
                    | CreditAccountRepositoryError::Ledger(CreditLedgerError::Amount(
                        CreditAmountError::ArithmeticOverflow,
                    )) => CreditAccountAdminFailure::Conflict(error.to_string()),
                    CreditAccountRepositoryError::InvalidInput(_)
                    | CreditAccountRepositoryError::Amount(_)
                    | CreditAccountRepositoryError::Ledger(_) => {
                        CreditAccountAdminFailure::Validation(error.to_string())
                    }
                    CreditAccountRepositoryError::ApiKeyNotFound(_)
                    | CreditAccountRepositoryError::AccountAlreadyExists(_)
                    | CreditAccountRepositoryError::CycleConflict(_)
                    | CreditAccountRepositoryError::SettlementConflict(_)
                    | CreditAccountRepositoryError::CurrencyMismatch
                    | CreditAccountRepositoryError::Integrity(_)
                    | CreditAccountRepositoryError::Database { .. }
                    | CreditAccountRepositoryError::Persistence(_) => {
                        CreditAccountAdminFailure::Internal
                    }
                    _ => CreditAccountAdminFailure::Internal,
                }
            }
            Self::Replenishment(error) =>
            {
                #[allow(unreachable_patterns)]
                match error {
                    CreditReplenishmentRepositoryError::Validation(_)
                    | CreditReplenishmentRepositoryError::Amount(_)
                    | CreditReplenishmentRepositoryError::Schedule(_) => {
                        CreditAccountAdminFailure::Validation(error.to_string())
                    }
                    CreditReplenishmentRepositoryError::AccountNotFound(id)
                    | CreditReplenishmentRepositoryError::PlanNotFound(id) => {
                        CreditAccountAdminFailure::NotFound(format!(
                            "credit account or plan {id} was not found"
                        ))
                    }
                    CreditReplenishmentRepositoryError::AccountClosed(_)
                    | CreditReplenishmentRepositoryError::RevisionConflict { .. }
                    | CreditReplenishmentRepositoryError::AlreadyDisabled => {
                        CreditAccountAdminFailure::Conflict(error.to_string())
                    }
                    CreditReplenishmentRepositoryError::Integrity(_)
                    | CreditReplenishmentRepositoryError::PlanIdNotFound(_)
                    | CreditReplenishmentRepositoryError::Database { .. }
                    | CreditReplenishmentRepositoryError::Persistence(_) => {
                        CreditAccountAdminFailure::Internal
                    }
                    _ => CreditAccountAdminFailure::Internal,
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditReplenishmentPlanView {
    pub id: i64,
    pub revision: i64,
    pub enabled: bool,
    pub version_id: i64,
    pub version_no: i64,
    pub schema_version: u16,
    pub mode: CreditReplenishmentMode,
    pub interval: CreditReplenishmentInterval,
    pub timezone: String,
    pub grant_amount_micros: Option<i64>,
    pub cap_amount_micros: Option<i64>,
    pub target_amount_micros: Option<i64>,
    pub amount_sub_micro_nonzero: bool,
    pub cap_sub_micro_nonzero: bool,
    pub effective_from: i64,
    pub next_scheduled_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditAccountDetailView {
    pub id: i64,
    pub api_key_id: i64,
    pub currency_code: AccountCurrency,
    pub status: CreditAccountStatus,
    pub revision: i64,
    pub available_amount_micros: i64,
    pub available_sub_micro_nonzero: bool,
    pub consumed_amount_micros: i64,
    pub consumed_sub_micro_nonzero: bool,
    pub is_negative: bool,
    pub unknown_exposure_count: u64,
    pub in_flight_count: u64,
    pub replenishment_plan_revision: Option<i64>,
    pub next_replenishment_at: Option<i64>,
    pub replenishment_timezone: String,
    pub replenishment_plan: Option<CreditReplenishmentPlanView>,
    pub created_at: i64,
    pub updated_at: i64,
    pub closed_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditTransactionView {
    pub id: i64,
    pub kind: CreditTransactionKind,
    pub amount_micros: i64,
    pub amount_sub_micro_nonzero: bool,
    pub manager_operation_id: Option<String>,
    pub reason: Option<String>,
    pub request_record_id: Option<i64>,
    pub request_id: Option<String>,
    pub replenishment_cycle_id: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditTransactionPageView {
    pub items: Vec<CreditTransactionView>,
    pub next_cursor_created_at: Option<i64>,
    pub next_cursor_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditAdjustmentReceiptView {
    pub operation_id: String,
    pub operation: CreditAdjustmentOperation,
    pub requested_amount_micros: i64,
    pub applied_delta_micros: i64,
    pub applied_delta_sub_micro_nonzero: bool,
    pub resulting_available_amount_micros: i64,
    pub resulting_available_sub_micro_nonzero: bool,
    pub balance_revision: i64,
    pub reason: String,
    pub created_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CreditTransactionPageCursor {
    pub(crate) created_at: i64,
    pub(crate) id: i64,
}

#[cfg(test)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditAdjustmentResultView {
    pub created: bool,
    pub receipt: CreditAdjustmentReceiptView,
    pub transaction: Option<CreditTransactionView>,
    pub account: ApiKeyCreditAccountSummary,
}

#[derive(Clone)]
#[cfg(test)]
pub struct CreditAccountAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
    replenishment_timezone: chrono_tz::Tz,
    credit_runtime: Arc<CreditRuntimeService>,
}

#[cfg(test)]
impl CreditAccountAdminService {
    pub(crate) fn new(
        mutation_runner: Arc<AdminMutationRunner>,
        replenishment_timezone: chrono_tz::Tz,
        credit_runtime: Arc<CreditRuntimeService>,
    ) -> Self {
        Self {
            mutation_runner,
            replenishment_timezone,
            credit_runtime,
        }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn get_account(
        &self,
        account_id: i64,
    ) -> Result<CreditAccountDetailView, CreditAccountAdminError> {
        let database = self.mutation_runner.database();
        let account = CreditAccountRepository::load(&database, account_id)
            .await?
            .ok_or(CreditAccountRepositoryError::AccountNotFound(account_id))?;
        let plan = CreditReplenishmentRepository::load_by_account(&database, account_id).await?;
        let mut detail = project_detail(
            &account,
            plan.as_ref(),
            self.replenishment_timezone.to_string(),
        )?;
        detail.in_flight_count = u64::from(self.credit_runtime.in_flight_count(account_id).await?);
        Ok(detail)
    }

    pub(crate) async fn list_transactions(
        &self,
        account_id: i64,
        cursor: Option<CreditTransactionPageCursor>,
        limit: usize,
    ) -> Result<CreditTransactionPageView, CreditAccountAdminError> {
        let database = self.mutation_runner.database();
        if CreditAccountRepository::load(&database, account_id)
            .await?
            .is_none()
        {
            return Err(CreditAccountRepositoryError::AccountNotFound(account_id).into());
        }
        let cursor = cursor.map(|cursor| CreditTransactionCursor {
            created_at: cursor.created_at,
            id: cursor.id,
        });
        let CreditTransactionPage { items, next_cursor } =
            CreditAccountRepository::list_transactions(&database, account_id, cursor, limit)
                .await?;
        Ok(CreditTransactionPageView {
            items: items
                .iter()
                .map(|transaction| project_transaction(transaction, None))
                .collect::<Result<Vec<_>, _>>()?,
            next_cursor_created_at: next_cursor.map(|cursor| cursor.created_at),
            next_cursor_id: next_cursor.map(|cursor| cursor.id),
        })
    }

    pub async fn adjust(
        &self,
        account_id: i64,
        operation_id: Uuid,
        operation: CreditAdjustmentOperation,
        amount: ManagerAmountMicros,
        reason: String,
    ) -> Result<CreditAdjustmentResultView, CreditAccountAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .adjust_owned(account_id, operation_id, operation, amount, reason)
                .await
        })
        .await
        .map_err(|_| CreditAccountAdminError::MutationTask)?
    }

    async fn adjust_owned(
        &self,
        account_id: i64,
        operation_id: Uuid,
        operation: CreditAdjustmentOperation,
        amount: ManagerAmountMicros,
        reason: String,
    ) -> Result<CreditAdjustmentResultView, CreditAccountAdminError> {
        let database = self.mutation_runner.database();
        let result = CreditAccountRepository::adjust(
            &database,
            ManagerAdjustmentInput {
                account_id,
                operation_id,
                operation,
                amount,
                reason,
                created_at: Utc::now().timestamp_millis(),
            },
        )
        .await?;
        let plan = CreditReplenishmentRepository::load_by_account(&database, account_id).await?;
        let account = CreditAccountRepository::load(&database, account_id)
            .await?
            .ok_or(CreditAccountRepositoryError::AccountNotFound(account_id))?;
        self.publish_runtime(&account).await;
        let view = CreditAdjustmentResultView {
            created: result.created,
            receipt: project_adjustment_receipt(&result.receipt)?,
            transaction: result
                .transaction
                .as_ref()
                .map(|transaction| project_transaction(transaction, None))
                .transpose()?,
            account: project_summary(&account, plan.as_ref())?,
        };
        self.publish_mutation(
            account.api_key_id,
            AdminMutationEvent::with_fields(
                "manager.credit_account_adjusted",
                [
                    AdminMutationEventField::new("credit_account_id", account_id),
                    AdminMutationEventField::new("operation_id", result.receipt.operation_id),
                    AdminMutationEventField::new("operation", adjustment_name(operation)),
                    AdminMutationEventField::new("amount_micros", amount.get()),
                    AdminMutationEventField::new("created", result.created),
                ],
            ),
        )
        .await;
        Ok(view)
    }

    pub async fn change_currency(
        &self,
        account_id: i64,
        currency: AccountCurrency,
        expected_revision: i64,
    ) -> Result<CreditAccountDetailView, CreditAccountAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .change_currency_owned(account_id, currency, expected_revision)
                .await
        })
        .await
        .map_err(|_| CreditAccountAdminError::MutationTask)?
    }

    async fn change_currency_owned(
        &self,
        account_id: i64,
        currency: AccountCurrency,
        expected_revision: i64,
    ) -> Result<CreditAccountDetailView, CreditAccountAdminError> {
        let database = self.mutation_runner.database();
        let legacy = CreditAccountRepository::load(&database, account_id)
            .await?
            .ok_or(CreditAccountRepositoryError::AccountNotFound(account_id))?;
        let key =
            cyder_database::api_key::ApiKeyRepository::get_by_id(&database, legacy.api_key_id)
                .await?;
        let mutation = match self.credit_runtime.begin_wallet_mutation(key.user_id).await {
            Ok(mutation) => mutation,
            Err(CreditRuntimeMutationError::InFlight(count)) => {
                return Err(CreditAccountAdminError::CurrencyChangeInFlight(count));
            }
            Err(CreditRuntimeMutationError::Store(error)) => return Err(error.into()),
        };
        let result = CreditAccountRepository::change_currency(
            &database,
            account_id,
            currency,
            expected_revision,
            Utc::now().timestamp_millis(),
        )
        .await;
        let account = match result {
            Ok(account) => account,
            Err(error) => {
                mutation.release().await;
                return Err(error.into());
            }
        };
        let publish_result = self.publish_fixture_wallet(&account).await;
        mutation.release().await;
        publish_result?;
        self.publish_mutation(
            account.api_key_id,
            AdminMutationEvent::with_fields(
                "manager.credit_account_currency_changed",
                [
                    AdminMutationEventField::new("credit_account_id", account_id),
                    AdminMutationEventField::new("currency_code", currency),
                    AdminMutationEventField::new("revision", account.revision),
                ],
            ),
        )
        .await;
        project_detail(&account, None, self.replenishment_timezone.to_string())
    }

    pub async fn replace_plan(
        &self,
        account_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
    ) -> Result<CreditAccountDetailView, CreditAccountAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .replace_plan_owned(account_id, expected_revision, payload)
                .await
        })
        .await
        .map_err(|_| CreditAccountAdminError::MutationTask)?
    }

    async fn replace_plan_owned(
        &self,
        account_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
    ) -> Result<CreditAccountDetailView, CreditAccountAdminError> {
        let database = self.mutation_runner.database();
        let plan = CreditReplenishmentRepository::replace(
            &database,
            account_id,
            expected_revision,
            payload,
            self.replenishment_timezone,
            Utc::now().timestamp_millis(),
        )
        .await?;
        let account = CreditAccountRepository::load(&database, account_id)
            .await?
            .ok_or(CreditAccountRepositoryError::AccountNotFound(account_id))?;
        self.publish_mutation(
            account.api_key_id,
            AdminMutationEvent::with_fields(
                "manager.credit_replenishment_plan_replaced",
                [
                    AdminMutationEventField::new("credit_account_id", account_id),
                    AdminMutationEventField::new("plan_id", plan.id),
                    AdminMutationEventField::new("revision", plan.revision),
                    AdminMutationEventField::new("mode", plan_mode_name(plan.latest_version.mode)),
                    AdminMutationEventField::new(
                        "interval",
                        plan_interval_name(plan.latest_version.interval),
                    ),
                ],
            ),
        )
        .await;
        project_detail(
            &account,
            Some(&plan),
            self.replenishment_timezone.to_string(),
        )
    }

    pub async fn disable_plan(
        &self,
        account_id: i64,
        expected_revision: i64,
    ) -> Result<CreditAccountDetailView, CreditAccountAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .disable_plan_owned(account_id, expected_revision)
                .await
        })
        .await
        .map_err(|_| CreditAccountAdminError::MutationTask)?
    }

    async fn disable_plan_owned(
        &self,
        account_id: i64,
        expected_revision: i64,
    ) -> Result<CreditAccountDetailView, CreditAccountAdminError> {
        let database = self.mutation_runner.database();
        let plan = CreditReplenishmentRepository::disable(
            &database,
            account_id,
            expected_revision,
            Utc::now().timestamp_millis(),
        )
        .await?;
        let account = CreditAccountRepository::load(&database, account_id)
            .await?
            .ok_or(CreditAccountRepositoryError::AccountNotFound(account_id))?;
        self.publish_mutation(
            account.api_key_id,
            AdminMutationEvent::with_fields(
                "manager.credit_replenishment_plan_disabled",
                [
                    AdminMutationEventField::new("credit_account_id", account_id),
                    AdminMutationEventField::new("plan_id", plan.id),
                    AdminMutationEventField::new("revision", plan.revision),
                ],
            ),
        )
        .await;
        project_detail(
            &account,
            Some(&plan),
            self.replenishment_timezone.to_string(),
        )
    }

    async fn publish_mutation(&self, api_key_id: i64, event: AdminMutationEvent) {
        let _ = self
            .mutation_runner
            .execute(&[
                AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ApiKeyId {
                    id: api_key_id,
                }),
                AdminMutationEffect::event(event),
            ])
            .await;
    }

    async fn publish_fixture_wallet(
        &self,
        account: &CreditAccountSnapshot,
    ) -> Result<crate::service::runtime::credit::CreditRuntimeReplaceOutcome, CreditRuntimeStoreError>
    {
        let key = cyder_database::api_key::ApiKeyRepository::get_by_id(
            &self.mutation_runner.database(),
            account.api_key_id,
        )
        .await
        .map_err(|error| CreditRuntimeStoreError::Unavailable(error.to_string()))?;
        self.credit_runtime.publish_user(key.user_id).await
    }
    async fn publish_runtime(&self, account: &CreditAccountSnapshot) {
        if let Err(_error) = self.publish_fixture_wallet(account).await {
            crate::warn_event!(
                "credit_runtime.post_commit_publish_failed",
                source = "manager_credit_account",
                credit_account_id = account.id,
            );
        }
    }
}

fn project_adjustment_receipt(
    receipt: &cyder_database::credit_account::PersistedCreditAdjustmentReceipt,
) -> Result<CreditAdjustmentReceiptView, CreditAccountAdminError> {
    let requested_amount_micros =
        picos_to_json_safe_micros(i128::from(receipt.requested_amount_picos))?;
    let applied_delta_micros = picos_to_json_safe_micros(i128::from(receipt.applied_delta_picos))?;
    let resulting_available_amount_micros =
        picos_to_json_safe_micros(i128::from(receipt.resulting_available_amount_picos))?;
    Ok(CreditAdjustmentReceiptView {
        operation_id: receipt.operation_id.clone(),
        operation: receipt.operation,
        requested_amount_micros,
        applied_delta_micros,
        applied_delta_sub_micro_nonzero: receipt.applied_delta_picos != 0
            && applied_delta_micros == 0,
        resulting_available_amount_micros,
        resulting_available_sub_micro_nonzero: receipt.resulting_available_amount_picos != 0
            && resulting_available_amount_micros == 0,
        balance_revision: receipt.balance_revision,
        reason: receipt.reason.clone(),
        created_at: receipt.created_at,
    })
}

fn adjustment_name(operation: CreditAdjustmentOperation) -> &'static str {
    match operation {
        CreditAdjustmentOperation::Add => "ADD",
        CreditAdjustmentOperation::Deduct => "DEDUCT",
        CreditAdjustmentOperation::SetTo => "SET_TO",
    }
}

fn plan_mode_name(mode: CreditReplenishmentMode) -> &'static str {
    match mode {
        CreditReplenishmentMode::FixedGrant => "FIXED_GRANT",
        CreditReplenishmentMode::TopUpTo => "TOP_UP_TO",
    }
}

fn plan_interval_name(interval: CreditReplenishmentInterval) -> &'static str {
    match interval {
        CreditReplenishmentInterval::Daily => "DAILY",
        CreditReplenishmentInterval::Weekly => "WEEKLY",
        CreditReplenishmentInterval::Monthly => "MONTHLY",
    }
}

#[cfg(test)]
fn project_summary(
    account: &CreditAccountSnapshot,
    plan: Option<&CreditReplenishmentPlanSnapshot>,
) -> Result<ApiKeyCreditAccountSummary, CreditAccountAdminError> {
    let available_amount_micros =
        picos_to_json_safe_micros(i128::from(account.projection.available_amount_picos))?;
    let consumed_amount_micros =
        picos_to_json_safe_micros(i128::from(account.projection.consumed_amount_picos))?;
    Ok(ApiKeyCreditAccountSummary {
        id: account.id,
        currency_code: account.currency,
        status: account.status,
        revision: account.revision,
        balance_revision: account.projection.revision,
        available_amount_micros,
        available_sub_micro_nonzero: account.projection.available_amount_picos != 0
            && available_amount_micros == 0,
        consumed_amount_micros,
        consumed_sub_micro_nonzero: account.projection.consumed_amount_picos != 0
            && consumed_amount_micros == 0,
        is_negative: account.projection.available_amount_picos < 0,
        unknown_exposure_count: account.projection.unknown_exposure_count,
        in_flight_count: 0,
        replenishment_plan_revision: plan.map(|plan| plan.revision),
        next_replenishment_at: plan.and_then(|plan| plan.next_scheduled_at),
    })
}

#[cfg(test)]
fn project_detail(
    account: &CreditAccountSnapshot,
    plan: Option<&CreditReplenishmentPlanSnapshot>,
    replenishment_timezone: String,
) -> Result<CreditAccountDetailView, CreditAccountAdminError> {
    let summary = project_summary(account, plan)?;
    Ok(CreditAccountDetailView {
        id: account.id,
        api_key_id: account.api_key_id,
        currency_code: summary.currency_code,
        status: summary.status,
        revision: summary.revision,
        available_amount_micros: summary.available_amount_micros,
        available_sub_micro_nonzero: summary.available_sub_micro_nonzero,
        consumed_amount_micros: summary.consumed_amount_micros,
        consumed_sub_micro_nonzero: summary.consumed_sub_micro_nonzero,
        is_negative: summary.is_negative,
        unknown_exposure_count: summary.unknown_exposure_count,
        in_flight_count: summary.in_flight_count,
        replenishment_plan_revision: summary.replenishment_plan_revision,
        next_replenishment_at: summary.next_replenishment_at,
        replenishment_timezone,
        replenishment_plan: plan.map(project_plan).transpose()?,
        created_at: account.created_at,
        updated_at: account.updated_at,
        closed_at: account.closed_at,
    })
}

pub(crate) fn project_plan(
    plan: &CreditReplenishmentPlanSnapshot,
) -> Result<CreditReplenishmentPlanView, MoneyOutputError> {
    let amount_micros = picos_to_json_safe_micros(i128::from(plan.latest_version.amount_picos))?;
    let cap_micros = plan
        .latest_version
        .cap_amount_picos
        .map(|value| picos_to_json_safe_micros(i128::from(value)))
        .transpose()?;
    let (grant_amount_micros, cap_amount_micros, target_amount_micros) =
        match plan.latest_version.mode {
            CreditReplenishmentMode::FixedGrant => (Some(amount_micros), cap_micros, None),
            CreditReplenishmentMode::TopUpTo => (None, None, Some(amount_micros)),
        };
    Ok(CreditReplenishmentPlanView {
        id: plan.id,
        revision: plan.revision,
        enabled: plan.enabled,
        version_id: plan.latest_version.id,
        version_no: plan.latest_version.version_no,
        schema_version: plan.latest_version.schema_version,
        mode: plan.latest_version.mode,
        interval: plan.latest_version.interval,
        timezone: plan.latest_version.timezone.clone(),
        grant_amount_micros,
        cap_amount_micros,
        target_amount_micros,
        amount_sub_micro_nonzero: plan.latest_version.amount_picos != 0 && amount_micros == 0,
        cap_sub_micro_nonzero: plan
            .latest_version
            .cap_amount_picos
            .zip(cap_micros)
            .is_some_and(|(picos, micros)| picos != 0 && micros == 0),
        effective_from: plan.latest_version.effective_from,
        next_scheduled_at: plan.next_scheduled_at,
        created_at: plan.created_at,
        updated_at: plan.updated_at,
    })
}

fn project_transaction(
    transaction: &PersistedCreditTransaction,
    request_id: Option<String>,
) -> Result<CreditTransactionView, CreditAccountAdminError> {
    let amount_micros = picos_to_json_safe_micros(i128::from(transaction.amount_picos))?;
    Ok(CreditTransactionView {
        id: transaction.id,
        kind: transaction.kind,
        amount_micros,
        amount_sub_micro_nonzero: transaction.amount_picos != 0 && amount_micros == 0,
        manager_operation_id: transaction.manager_operation_id.clone(),
        reason: transaction.reason.clone(),
        request_record_id: transaction.request_record_id,
        request_id,
        replenishment_cycle_id: transaction.replenishment_cycle_id,
        created_at: transaction.created_at,
    })
}

#[cfg(test)]
mod consumption;

#[cfg(test)]
pub use consumption::{
    CreditConsumptionAccountView, CreditConsumptionCoverage, CreditConsumptionInterval,
    CreditConsumptionQueryRequest, CreditConsumptionQueryResponse,
    CreditConsumptionSettlementState, CreditConsumptionTrendPoint, UserConsumptionAccountView,
    UserConsumptionQueryRequest, UserConsumptionQueryResponse,
};
