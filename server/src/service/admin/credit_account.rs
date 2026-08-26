use std::sync::Arc;

use chrono::Utc;
use serde::Serialize;
use thiserror::Error;
use uuid::Uuid;

use crate::{
    cost::{MoneyOutputError, picos_to_json_safe_micros},
    credit::{AccountCurrency, CreditAdjustmentOperation, ManagerAmountMicros},
    database::{
        api_key::ApiKeyCreditAccountSummary,
        credit_account::{
            CreditAccountRepository, CreditAccountRepositoryError, CreditAccountSnapshot,
            CreditTransactionCursor, CreditTransactionPage, ManagerAdjustmentInput,
            PersistedCreditTransaction,
        },
        credit_replenishment::{
            CreditReplenishmentPlanPayload, CreditReplenishmentPlanSnapshot,
            CreditReplenishmentRepository, CreditReplenishmentRepositoryError,
        },
        request_record::RequestRecordRepository,
    },
    schema::enum_def::{
        CreditAccountStatus, CreditReplenishmentInterval, CreditReplenishmentMode,
        CreditTransactionKind,
    },
    service::runtime::credit::{
        CreditRuntimeMutationError, CreditRuntimeService, CreditRuntimeStoreError,
    },
};

use super::{
    audit::{AdminAuditEvent, AdminAuditField},
    await_cancellation_safe,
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditReplenishmentPlanView {
    pub id: i64,
    pub revision: i64,
    pub enabled: bool,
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
    pub operation_id: Option<String>,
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
pub struct CreditAdjustmentResultView {
    pub created: bool,
    pub operation_id: String,
    pub transaction: Option<CreditTransactionView>,
    pub account: ApiKeyCreditAccountSummary,
}

#[derive(Clone)]
pub struct CreditAccountAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
    replenishment_timezone: chrono_tz::Tz,
    credit_runtime: Arc<CreditRuntimeService>,
}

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

    pub async fn list_transactions(
        &self,
        account_id: i64,
        cursor: Option<CreditTransactionCursor>,
        limit: usize,
    ) -> Result<CreditTransactionPageView, CreditAccountAdminError> {
        let database = self.mutation_runner.database();
        if CreditAccountRepository::load(&database, account_id)
            .await?
            .is_none()
        {
            return Err(CreditAccountRepositoryError::AccountNotFound(account_id).into());
        }
        let CreditTransactionPage { items, next_cursor } =
            CreditAccountRepository::list_transactions(&database, account_id, cursor, limit)
                .await?;
        let request_record_ids = items
            .iter()
            .filter_map(|transaction| transaction.request_record_id)
            .collect::<Vec<_>>();
        let request_ids =
            RequestRecordRepository::load_request_ids_by_record_ids(&database, &request_record_ids)
                .await?;
        Ok(CreditTransactionPageView {
            items: items
                .iter()
                .map(|transaction| {
                    project_transaction(
                        transaction,
                        transaction
                            .request_record_id
                            .and_then(|record_id| request_ids.get(&record_id).cloned()),
                    )
                })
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
            operation_id: result.receipt.operation_id.clone(),
            transaction: result
                .transaction
                .as_ref()
                .map(|transaction| project_transaction(transaction, None))
                .transpose()?,
            account: project_summary(&account, plan.as_ref())?,
        };
        self.publish_mutation(
            account.api_key_id,
            AdminAuditEvent::with_fields(
                "manager.credit_account_adjusted",
                [
                    AdminAuditField::new("credit_account_id", account_id),
                    AdminAuditField::new("operation_id", result.receipt.operation_id),
                    AdminAuditField::new("operation", adjustment_name(operation)),
                    AdminAuditField::new("amount_micros", amount.get()),
                    AdminAuditField::new("created", result.created),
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
        let mutation = match self.credit_runtime.begin_account_mutation(account_id).await {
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
        let publish_result = self.credit_runtime.publish_snapshot(&account).await;
        mutation.release().await;
        publish_result?;
        self.publish_mutation(
            account.api_key_id,
            AdminAuditEvent::with_fields(
                "manager.credit_account_currency_changed",
                [
                    AdminAuditField::new("credit_account_id", account_id),
                    AdminAuditField::new("currency_code", currency),
                    AdminAuditField::new("revision", account.revision),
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
            AdminAuditEvent::with_fields(
                "manager.credit_replenishment_plan_replaced",
                [
                    AdminAuditField::new("credit_account_id", account_id),
                    AdminAuditField::new("plan_id", plan.id),
                    AdminAuditField::new("revision", plan.revision),
                    AdminAuditField::new("mode", plan_mode_name(plan.current_version.mode)),
                    AdminAuditField::new(
                        "interval",
                        plan_interval_name(plan.current_version.interval),
                    ),
                    AdminAuditField::new("timezone", &plan.current_version.timezone),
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
            AdminAuditEvent::with_fields(
                "manager.credit_replenishment_plan_disabled",
                [
                    AdminAuditField::new("credit_account_id", account_id),
                    AdminAuditField::new("plan_id", plan.id),
                    AdminAuditField::new("revision", plan.revision),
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

    async fn publish_mutation(&self, api_key_id: i64, audit: AdminAuditEvent) {
        let _ = self
            .mutation_runner
            .execute(&[
                AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ApiKeyId {
                    id: api_key_id,
                }),
                AdminMutationEffect::audit(audit),
            ])
            .await;
    }

    async fn publish_runtime(&self, account: &CreditAccountSnapshot) {
        if let Err(error) = self.credit_runtime.publish_snapshot(account).await {
            crate::warn_event!(
                "credit_runtime.post_commit_publish_failed",
                source = "manager_credit_account",
                credit_account_id = account.id,
                error = error.to_string(),
            );
        }
    }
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

fn project_plan(
    plan: &CreditReplenishmentPlanSnapshot,
) -> Result<CreditReplenishmentPlanView, CreditAccountAdminError> {
    let amount_micros = picos_to_json_safe_micros(i128::from(plan.current_version.amount_picos))?;
    let cap_micros = plan
        .current_version
        .cap_amount_picos
        .map(|value| picos_to_json_safe_micros(i128::from(value)))
        .transpose()?;
    let (grant_amount_micros, cap_amount_micros, target_amount_micros) =
        match plan.current_version.mode {
            CreditReplenishmentMode::FixedGrant => (Some(amount_micros), cap_micros, None),
            CreditReplenishmentMode::TopUpTo => (None, None, Some(amount_micros)),
        };
    Ok(CreditReplenishmentPlanView {
        id: plan.id,
        revision: plan.revision,
        enabled: plan.enabled,
        mode: plan.current_version.mode,
        interval: plan.current_version.interval,
        timezone: plan.current_version.timezone.clone(),
        grant_amount_micros,
        cap_amount_micros,
        target_amount_micros,
        amount_sub_micro_nonzero: plan.current_version.amount_picos != 0 && amount_micros == 0,
        cap_sub_micro_nonzero: plan
            .current_version
            .cap_amount_picos
            .zip(cap_micros)
            .is_some_and(|(picos, micros)| picos != 0 && micros == 0),
        effective_from: plan.current_version.effective_from,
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
        operation_id: transaction.operation_id.clone(),
        reason: transaction.reason.clone(),
        request_record_id: transaction.request_record_id,
        request_id,
        replenishment_cycle_id: transaction.replenishment_cycle_id,
        created_at: transaction.created_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        database::{
            TestDatabase,
            api_key::{CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable},
        },
        schema::enum_def::Action,
        service::app_state::create_test_app_state,
    };

    fn key_payload(
        name: &str,
        plan: Option<CreditReplenishmentPlanPayload>,
    ) -> CreateApiKeyPayload {
        CreateApiKeyPayload {
            name: name.to_string(),
            description: None,
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: None,
            credit_account: CreateApiKeyCreditAccountPayload {
                currency_code: AccountCurrency::Cny,
                opening_balance_micros: 0,
                replenishment_plan: RequiredNullable(plan),
            },
        }
    }

    #[tokio::test]
    async fn manager_adjustment_idempotency_negative_balance_currency_gate_and_audit_work() {
        let database = TestDatabase::new_sqlite_default("r76-credit-admin-adjust.sqlite").await;
        let app_state = create_test_app_state(database.clone()).await;
        let created = app_state
            .admin
            .api_key
            .create_api_key(key_payload("credit-admin-adjust", None))
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;

        let changed = app_state
            .admin
            .credit_account
            .change_currency(account_id, AccountCurrency::Usd, 0)
            .await
            .unwrap();
        assert_eq!(changed.currency_code, AccountCurrency::Usd);
        assert_eq!(changed.revision, 1);

        let operation_id = Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040611").unwrap();
        let added = app_state
            .admin
            .credit_account
            .adjust(
                account_id,
                operation_id,
                CreditAdjustmentOperation::Add,
                ManagerAmountMicros::try_new(10).unwrap(),
                "operator correction".to_string(),
            )
            .await
            .unwrap();
        assert!(added.created);
        assert_eq!(added.account.available_amount_micros, 10);
        assert_eq!(
            app_state
                .credit_runtime
                .snapshot(account_id)
                .await
                .unwrap()
                .unwrap()
                .facts
                .available_amount_picos,
            10_000_000
        );
        let replay = app_state
            .admin
            .credit_account
            .adjust(
                account_id,
                operation_id,
                CreditAdjustmentOperation::Add,
                ManagerAmountMicros::try_new(10).unwrap(),
                "operator correction".to_string(),
            )
            .await
            .unwrap();
        assert!(!replay.created);
        assert!(matches!(
            app_state
                .admin
                .credit_account
                .adjust(
                    account_id,
                    operation_id,
                    CreditAdjustmentOperation::Add,
                    ManagerAmountMicros::try_new(11).unwrap(),
                    "operator correction".to_string(),
                )
                .await,
            Err(CreditAccountAdminError::Account(
                CreditAccountRepositoryError::OperationConflict(_)
            ))
        ));

        let deducted = app_state
            .admin
            .credit_account
            .adjust(
                account_id,
                Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040612").unwrap(),
                CreditAdjustmentOperation::Deduct,
                ManagerAmountMicros::try_new(20).unwrap(),
                "approved deduction".to_string(),
            )
            .await
            .unwrap();
        assert_eq!(deducted.account.available_amount_micros, -10);
        assert!(deducted.account.is_negative);
        assert_eq!(
            app_state
                .credit_runtime
                .snapshot(account_id)
                .await
                .unwrap()
                .unwrap()
                .facts
                .available_amount_picos,
            -10_000_000
        );
        let set_zero = app_state
            .admin
            .credit_account
            .adjust(
                account_id,
                Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040613").unwrap(),
                CreditAdjustmentOperation::SetTo,
                ManagerAmountMicros::try_new(0).unwrap(),
                "reset target to zero".to_string(),
            )
            .await
            .unwrap();
        assert_eq!(set_zero.account.available_amount_micros, 0);
        assert!(!set_zero.account.is_negative);
        assert!(matches!(
            app_state
                .admin
                .credit_account
                .change_currency(account_id, AccountCurrency::Cny, 1)
                .await,
            Err(CreditAccountAdminError::Account(
                CreditAccountRepositoryError::CurrencyChangeBlocked
            ))
        ));

        let events = app_state
            .admin
            .credit_account
            .mutation_runner()
            .drain_audit_events();
        assert!(events.iter().any(|event| {
            event.event_name() == "manager.credit_account_adjusted"
                && event.fields().iter().any(|field| {
                    field.key() == "credit_account_id" && field.value() == account_id.to_string()
                })
        }));
    }

    #[tokio::test]
    async fn runtime_in_flight_count_blocks_currency_change_and_is_visible_in_detail() {
        let database = TestDatabase::new_sqlite_default("r76-credit-admin-in-flight.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let created = app_state
            .admin
            .api_key
            .create_api_key(key_payload("credit-admin-in-flight", None))
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;
        let mut runtime_account = CreditAccountRepository::load(&app_state.database, account_id)
            .await
            .unwrap()
            .unwrap();
        runtime_account.projection.revision = 1;
        runtime_account.projection.available_amount_picos = 1;
        runtime_account.projection.last_transaction_id = Some(account_id + 1);
        app_state
            .credit_runtime
            .publish_snapshot(&runtime_account)
            .await
            .unwrap();
        let lease = app_state.credit_runtime.admit(account_id).await.unwrap();

        let detail = app_state
            .admin
            .credit_account
            .get_account(account_id)
            .await
            .unwrap();
        assert_eq!(detail.in_flight_count, 1);
        assert!(!detail.replenishment_timezone.is_empty());
        assert!(matches!(
            app_state
                .admin
                .credit_account
                .change_currency(account_id, AccountCurrency::Usd, 0)
                .await,
            Err(CreditAccountAdminError::CurrencyChangeInFlight(1))
        ));

        lease.release().await;
        assert_eq!(
            app_state
                .credit_runtime
                .snapshot(account_id)
                .await
                .unwrap()
                .unwrap()
                .in_flight_count,
            0
        );
    }

    #[tokio::test]
    async fn api_key_create_and_delete_publish_open_then_closed_runtime_facts() {
        let database = TestDatabase::new_sqlite_default("r76-credit-api-key-runtime.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let created = app_state
            .admin
            .api_key
            .create_api_key(key_payload("credit-api-key-runtime", None))
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;
        assert_eq!(
            app_state
                .credit_runtime
                .snapshot(account_id)
                .await
                .unwrap()
                .unwrap()
                .facts
                .status,
            CreditAccountStatus::Open
        );

        app_state
            .admin
            .api_key
            .delete_api_key(created.detail.id)
            .await
            .unwrap();
        assert_eq!(
            app_state
                .credit_runtime
                .snapshot(account_id)
                .await
                .unwrap()
                .unwrap()
                .facts
                .status,
            CreditAccountStatus::Closed
        );
    }

    #[tokio::test]
    async fn active_plan_blocks_currency_until_exact_revision_delete_disables_it() {
        let database = TestDatabase::new_sqlite_default("r76-credit-admin-plan.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let plan = CreditReplenishmentPlanPayload {
            mode: CreditReplenishmentMode::TopUpTo,
            interval: CreditReplenishmentInterval::Monthly,
            grant_amount_micros: None,
            cap_amount_micros: None,
            target_amount_micros: Some(100),
        };
        let created = app_state
            .admin
            .api_key
            .create_api_key(key_payload("credit-admin-plan", Some(plan)))
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;
        assert!(matches!(
            app_state
                .admin
                .credit_account
                .change_currency(account_id, AccountCurrency::Usd, 0)
                .await,
            Err(CreditAccountAdminError::Account(
                CreditAccountRepositoryError::CurrencyChangeBlocked
            ))
        ));
        assert!(matches!(
            app_state
                .admin
                .credit_account
                .disable_plan(account_id, 2)
                .await,
            Err(CreditAccountAdminError::Replenishment(
                CreditReplenishmentRepositoryError::RevisionConflict {
                    expected: 2,
                    actual: 1
                }
            ))
        ));
        let disabled = app_state
            .admin
            .credit_account
            .disable_plan(account_id, 1)
            .await
            .unwrap();
        assert!(!disabled.replenishment_plan.unwrap().enabled);
        let changed = app_state
            .admin
            .credit_account
            .change_currency(account_id, AccountCurrency::Usd, 0)
            .await
            .unwrap();
        assert_eq!(changed.currency_code, AccountCurrency::Usd);
    }
}
