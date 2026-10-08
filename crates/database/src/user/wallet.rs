//! Candidate Manager adjustment on a User-owned Credit Account. The account,
//! receipt, ledger entry, and balance projection commit as one operation.

use cyder_domain::credit::{
    CreditAdjustmentOperation, CreditAdjustmentPlan, CreditAdjustmentReceiptFact,
    CreditBalanceProjection, ManagerAmountMicros, canonical_credit_reason,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Text},
};
use uuid::Uuid;

use crate::runtime::{
    DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
};

use super::UserRepositoryError;
use crate::operation_audit::{
    DatabaseMutationAudit, DatabaseWalletAdjustmentAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::credit::AccountCurrency;
use std::str::FromStr;

#[derive(Clone)]
enum WalletAudit {
    Required(DatabaseWalletAdjustmentAudit),
    #[cfg(any(test, feature = "test-support"))]
    HistoricalFixture,
}

#[derive(Clone, Debug)]
pub struct AuditedUserWalletAdjustmentResult {
    pub adjustment: UserWalletAdjustmentResult,
    /// Replay has no new commit or synchronization stage.
    pub committed_audit: Option<DatabaseMutationAudit>,
}

pub struct UserWalletRepository;

#[derive(Clone, Debug)]
pub struct UserWalletAdjustmentInput {
    pub user_id: i64,
    pub operation_id: Uuid,
    pub operation: CreditAdjustmentOperation,
    pub amount: ManagerAmountMicros,
    pub reason: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserWalletAdjustmentResult {
    pub receipt: CreditAdjustmentReceiptFact,
    pub created: bool,
}

#[derive(QueryableByName)]
struct WalletRow {
    #[diesel(sql_type = BigInt)]
    account_id: i64,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Text)]
    currency_code: String,
    #[diesel(sql_type = BigInt)]
    account_created_at: i64,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = BigInt)]
    available_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    consumed_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    unknown_exposure_count: i64,
    #[diesel(sql_type = BigInt)]
    projection_updated_at: i64,
}

#[derive(QueryableByName)]
struct ReceiptRow {
    #[diesel(sql_type = BigInt)]
    credit_account_id: i64,
    #[diesel(sql_type = Text)]
    operation: String,
    #[diesel(sql_type = BigInt)]
    requested_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    applied_delta_picos: i64,
    #[diesel(sql_type = BigInt)]
    resulting_available_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    balance_revision: i64,
    #[diesel(sql_type = Text)]
    reason: String,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
}

#[derive(QueryableByName)]
struct TransactionRow {
    #[diesel(sql_type = Text)]
    kind: String,
    #[diesel(sql_type = BigInt)]
    amount_picos: i64,
}

fn operation_name(operation: CreditAdjustmentOperation) -> &'static str {
    match operation {
        CreditAdjustmentOperation::Add => "ADD",
        CreditAdjustmentOperation::Deduct => "DEDUCT",
        CreditAdjustmentOperation::SetTo => "SET_TO",
    }
}

fn transaction_kind_name(operation: CreditAdjustmentOperation) -> &'static str {
    match operation {
        CreditAdjustmentOperation::Add => "MANUAL_ADD",
        CreditAdjustmentOperation::Deduct => "MANUAL_DEDUCT",
        CreditAdjustmentOperation::SetTo => "MANUAL_SET",
    }
}

impl UserWalletRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn adjust(
        database: &DatabaseRuntime,
        input: UserWalletAdjustmentInput,
    ) -> Result<UserWalletAdjustmentResult, UserRepositoryError> {
        Ok(
            Self::adjust_internal(database, input, WalletAudit::HistoricalFixture)
                .await?
                .adjustment,
        )
    }

    pub async fn adjust_audited(
        database: &DatabaseRuntime,
        input: UserWalletAdjustmentInput,
        audit: DatabaseWalletAdjustmentAudit,
    ) -> Result<AuditedUserWalletAdjustmentResult, UserRepositoryError> {
        Self::adjust_internal(database, input, WalletAudit::Required(audit)).await
    }

    async fn adjust_internal(
        database: &DatabaseRuntime,
        input: UserWalletAdjustmentInput,
        audit: WalletAudit,
    ) -> Result<AuditedUserWalletAdjustmentResult, UserRepositoryError> {
        if input.user_id <= 0 || input.created_at < 0 {
            return Err(UserRepositoryError::InvalidKey(
                "invalid User wallet adjustment identity".into(),
            ));
        }
        let reason = canonical_credit_reason(&input.reason)?;
        let requested_amount_picos = input.amount.to_picos()?;
        let operation_id = input.operation_id.hyphenated().to_string();
        let backend = database.backend();
        let transaction_id = database.id_generator().generate_id();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, write_transaction(UserRepositoryError), async move |conn| {
                    let query = if backend == DatabaseBackendKind::Postgres {
                        "SELECT a.id AS account_id,a.status,a.currency_code,a.created_at AS account_created_at,b.revision,b.available_amount_picos,b.consumed_amount_picos,b.unknown_exposure_count,b.updated_at AS projection_updated_at FROM users u JOIN credit_account a ON a.user_id=u.id JOIN credit_balance_projection b ON b.credit_account_id=a.id WHERE u.id=$1 FOR UPDATE OF a,b"
                    } else {
                        "SELECT a.id AS account_id,a.status,a.currency_code,a.created_at AS account_created_at,b.revision,b.available_amount_picos,b.consumed_amount_picos,b.unknown_exposure_count,b.updated_at AS projection_updated_at FROM users u JOIN credit_account a ON a.user_id=u.id JOIN credit_balance_projection b ON b.credit_account_id=a.id WHERE u.id=$1"
                    };
                    let wallet = diesel_async::RunQueryDsl::get_result::<WalletRow>(
                        diesel::sql_query(query).bind::<BigInt,_>(input.user_id), &mut *conn,
                    ).await.optional()?.ok_or(UserRepositoryError::NotFound(input.user_id))?;
                    if wallet.revision < 0 || wallet.consumed_amount_picos < 0 || wallet.unknown_exposure_count < 0 {
                        return Err(UserRepositoryError::Inconsistent);
                    }
                    let existing = diesel_async::RunQueryDsl::get_result::<ReceiptRow>(
                        diesel::sql_query("SELECT credit_account_id,operation,requested_amount_picos,applied_delta_picos,resulting_available_amount_picos,balance_revision,reason,created_at FROM credit_adjustment_receipt WHERE operation_id=$1")
                            .bind::<Text,_>(&operation_id), &mut *conn,
                    ).await.optional()?;
                    if let Some(existing) = existing {
                        if existing.credit_account_id != wallet.account_id || existing.operation != operation_name(input.operation)
                            || existing.requested_amount_picos != requested_amount_picos || existing.reason != reason
                        { return Err(UserRepositoryError::AdjustmentConflict); }
                        let transaction = diesel_async::RunQueryDsl::get_result::<TransactionRow>(
                            diesel::sql_query("SELECT kind,amount_picos FROM credit_transaction WHERE manager_operation_id=$1")
                                .bind::<Text,_>(&operation_id), &mut *conn,
                        ).await.optional()?;
                        let expected = (existing.applied_delta_picos != 0).then(|| (
                            transaction_kind_name(input.operation), existing.applied_delta_picos,
                        ));
                        if transaction.as_ref().map(|row| (row.kind.as_str(),row.amount_picos)) != expected {
                            return Err(UserRepositoryError::Inconsistent);
                        }
                        let adjustment = UserWalletAdjustmentResult {
                            receipt: CreditAdjustmentReceiptFact {
                                operation_id: input.operation_id, credit_account_id: wallet.account_id,
                                operation: input.operation, requested_amount_picos,
                                applied_delta_picos: existing.applied_delta_picos,
                                resulting_available_amount_picos: existing.resulting_available_amount_picos,
                                balance_revision: existing.balance_revision, reason: existing.reason,
                                created_at: existing.created_at,
                            }, created: false,
                        };
                        match &audit {
                            WalletAudit::Required(audit) => {
                                audit.bind_receipt(input.user_id, AccountCurrency::from_str(&wallet.currency_code).map_err(|_| UserRepositoryError::Inconsistent)?, &adjustment.receipt)
                                    .map_err(|_| crate::error::PersistenceError::ParamInvalid(None))?;
                            }
                            #[cfg(any(test, feature = "test-support"))]
                            WalletAudit::HistoricalFixture => {}
                        }
                        return Ok(AuditedUserWalletAdjustmentResult { committed_audit: None, adjustment });
                    }
                    if wallet.status != "OPEN" || input.created_at < wallet.account_created_at
                        || input.created_at < wallet.projection_updated_at
                    { return Err(UserRepositoryError::AdjustmentConflict); }
                    let plan = CreditAdjustmentPlan::build(
                        wallet.account_id, input.operation_id, input.operation, input.amount, &reason,
                        CreditBalanceProjection {
                            available_amount_picos: wallet.available_amount_picos,
                            consumed_amount_picos: wallet.consumed_amount_picos,
                            unknown_exposure_count: u64::try_from(wallet.unknown_exposure_count).map_err(|_| UserRepositoryError::Inconsistent)?,
                        }, wallet.revision, input.created_at,
                    )?;
                    let bound = match &audit {
                        WalletAudit::Required(audit) => Some(audit.bind_receipt(input.user_id,
                            AccountCurrency::from_str(&wallet.currency_code).map_err(|_| UserRepositoryError::Inconsistent)?, &plan.receipt)
                            .map_err(|_| crate::error::PersistenceError::ParamInvalid(Some("wallet evidence does not match the receipt".into())))?),
                        #[cfg(any(test, feature = "test-support"))]
                        WalletAudit::HistoricalFixture => None,
                    };
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("INSERT INTO credit_adjustment_receipt(operation_id,credit_account_id,operation,requested_amount_picos,applied_delta_picos,resulting_available_amount_picos,balance_revision,reason,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
                            .bind::<Text,_>(&operation_id).bind::<BigInt,_>(wallet.account_id)
                            .bind::<Text,_>(operation_name(input.operation))
                            .bind::<BigInt,_>(plan.receipt.requested_amount_picos)
                            .bind::<BigInt,_>(plan.receipt.applied_delta_picos)
                            .bind::<BigInt,_>(plan.receipt.resulting_available_amount_picos)
                            .bind::<BigInt,_>(plan.receipt.balance_revision)
                            .bind::<Text,_>(&reason).bind::<BigInt,_>(input.created_at), &mut *conn,
                    ).await?;
                    if let Some(entry) = &plan.transaction {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,manager_operation_id,created_at) VALUES($1,$2,$3,$4,$5,$6)")
                                .bind::<BigInt,_>(transaction_id).bind::<BigInt,_>(wallet.account_id)
                                .bind::<Text,_>(transaction_kind_name(input.operation)).bind::<BigInt,_>(entry.amount_picos)
                                .bind::<Text,_>(&operation_id).bind::<BigInt,_>(input.created_at), &mut *conn,
                        ).await?;
                        let changed = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("UPDATE credit_balance_projection SET available_amount_picos=$1,revision=$2,updated_at=$3 WHERE credit_account_id=$4 AND revision=$5")
                                .bind::<BigInt,_>(plan.receipt.resulting_available_amount_picos)
                                .bind::<BigInt,_>(plan.receipt.balance_revision).bind::<BigInt,_>(input.created_at)
                                .bind::<BigInt,_>(wallet.account_id).bind::<BigInt,_>(wallet.revision), &mut *conn,
                        ).await?;
                        if changed != 1 { return Err(UserRepositoryError::AdjustmentConflict); }
                    }
                    if let Some(bound) = &bound {
                        append_mutation_audit!(conn, MutationAudit::Required(bound.clone()));
                    }
                    Ok(AuditedUserWalletAdjustmentResult { adjustment: UserWalletAdjustmentResult { receipt: plan.receipt, created: true }, committed_audit: bound })
            })
        })).await
    }
}
