use chrono::{TimeZone, Utc};
use chrono_tz::Tz;
use diesel::prelude::*;
use serde::Serialize;
use thiserror::Error;

use super::{
    credit::{
        _postgres_model, _sqlite_model, CreditBalanceProjectionRow, CreditReplenishmentCycleRow,
        CreditReplenishmentPlanRow, CreditReplenishmentPlanVersionRow, CreditTransactionRow,
    },
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};
use crate::{
    domain::credit::{
        CreditAmountError, CreditReplenishmentPlanPayload, CreditReplenishmentPlanValidationError,
        CreditReplenishmentTerms, CreditScheduleError, cycle_containing, next_cycle,
    },
    schema::enum_def::{
        CreditAccountStatus, CreditReplenishmentInterval, CreditReplenishmentMode,
        CreditTransactionKind,
    },
    utils::ID_GENERATOR,
};

/// A due-plan keyset page is loaded with one bounded statement.
pub const CREDIT_REPLENISHMENT_DUE_SCAN_QUERY_COUNT: usize = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditReplenishmentPlanVersionSnapshot {
    pub id: i64,
    pub version: i64,
    pub mode: CreditReplenishmentMode,
    pub amount_picos: i64,
    pub cap_amount_picos: Option<i64>,
    pub interval: CreditReplenishmentInterval,
    pub timezone: String,
    pub effective_from: i64,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditReplenishmentPlanSnapshot {
    pub id: i64,
    pub credit_account_id: i64,
    pub revision: i64,
    pub enabled: bool,
    pub next_scheduled_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub current_version: CreditReplenishmentPlanVersionSnapshot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DueCreditReplenishmentPlan {
    pub id: i64,
    pub credit_account_id: i64,
    pub next_scheduled_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditReplenishmentCycleSnapshot {
    pub id: i64,
    pub plan_id: i64,
    pub plan_version_id: i64,
    pub plan_version: i64,
    pub timezone: String,
    pub local_cycle_key: String,
    pub scheduled_at: i64,
    pub balance_before_picos: i64,
    pub balance_after_picos: i64,
    pub granted_amount_picos: i64,
    pub credit_transaction_id: Option<i64>,
    pub projection_revision: i64,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExecuteCreditReplenishmentCycleOutcome {
    Applied {
        cycle: CreditReplenishmentCycleSnapshot,
        next_scheduled_at: i64,
    },
    AdvancedExisting {
        next_scheduled_at: i64,
    },
    NotDue {
        next_scheduled_at: i64,
    },
    Disabled,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionServerTimezoneOutcome {
    Appended(CreditReplenishmentPlanSnapshot),
    Unchanged,
    Due,
    Disabled,
    Closed,
}

#[derive(Debug, Error)]
pub enum CreditReplenishmentRepositoryError {
    #[error("credit replenishment plan is invalid: {0}")]
    Validation(&'static str),
    #[error("credit account {0} does not exist")]
    AccountNotFound(i64),
    #[error("credit account {0} is closed")]
    AccountClosed(i64),
    #[error("credit replenishment plan does not exist for account {0}")]
    PlanNotFound(i64),
    #[error("credit replenishment plan {0} does not exist")]
    PlanIdNotFound(i64),
    #[error("credit replenishment plan revision conflict; expected {expected}, actual {actual}")]
    RevisionConflict { expected: i64, actual: i64 },
    #[error("credit replenishment plan is already disabled")]
    AlreadyDisabled,
    #[error("persisted credit replenishment aggregate integrity violation: {0}")]
    Integrity(String),
    #[error("credit replenishment database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Amount(#[from] CreditAmountError),
    #[error(transparent)]
    Schedule(#[from] CreditScheduleError),
    #[cfg(test)]
    #[error("injected credit replenishment cycle failure")]
    InjectedFailure,
}

fn db_error(
    operation: &'static str,
    source: diesel::result::Error,
) -> CreditReplenishmentRepositoryError {
    CreditReplenishmentRepositoryError::Database { operation, source }
}

impl From<diesel::result::Error> for CreditReplenishmentRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

impl From<CreditReplenishmentPlanValidationError> for CreditReplenishmentRepositoryError {
    fn from(error: CreditReplenishmentPlanValidationError) -> Self {
        match error {
            CreditReplenishmentPlanValidationError::Validation(message) => {
                Self::Validation(message)
            }
            CreditReplenishmentPlanValidationError::Amount(error) => Self::Amount(error),
            CreditReplenishmentPlanValidationError::Schedule(error) => Self::Schedule(error),
        }
    }
}

macro_rules! credit_plan_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            crate::database::runtime::RuntimeConnection::Postgres($conn) => {
                use crate::database::_postgres_schema::*;
                use crate::database::credit::_postgres_model::*;
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
            crate::database::runtime::RuntimeConnection::Sqlite($conn) => {
                use crate::database::_sqlite_schema::*;
                use crate::database::credit::_sqlite_model::*;
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
        }
    }};
}

macro_rules! lock_account {
    ($conn:ident, $backend:expr, $account_id:expr) => {{
        if $backend == DatabaseBackendKind::Postgres {
            let locked = diesel_async::RunQueryDsl::get_result::<IdLockRow>(
                diesel::sql_query(format!(
                    "SELECT id FROM credit_account WHERE id = {} FOR UPDATE",
                    $account_id
                )),
                &mut *$conn,
            )
            .await
            .optional()
            .map_err(|source| db_error("lock CreditAccount for plan mutation", source))?;
            if locked.as_ref().map(|row| row.id) != Some($account_id) {
                return Err(CreditReplenishmentRepositoryError::AccountNotFound(
                    $account_id,
                ));
            }
        } else {
            diesel_async::RunQueryDsl::execute(
                diesel::update(
                    credit_account::table.filter(credit_account::dsl::id.eq($account_id)),
                )
                .set(credit_account::dsl::updated_at.eq(credit_account::dsl::updated_at)),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("lock CreditAccount for plan mutation", source))?;
        }
        let account = diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
            credit_account::table
                .filter(credit_account::dsl::id.eq($account_id))
                .select(CreditAccountRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load CreditAccount for plan mutation", source))?
        .map(|row| row.from_db())
        .ok_or(CreditReplenishmentRepositoryError::AccountNotFound(
            $account_id,
        ))?;
        if account.status != CreditAccountStatus::Open {
            return Err(CreditReplenishmentRepositoryError::AccountClosed(
                $account_id,
            ));
        }
        account
    }};
}

macro_rules! load_plan_rows {
    ($conn:ident, $account_id:expr) => {{
        let plan = diesel_async::RunQueryDsl::first::<CreditReplenishmentPlanRowDb>(
            credit_replenishment_plan::table
                .filter(credit_replenishment_plan::dsl::credit_account_id.eq($account_id))
                .select(CreditReplenishmentPlanRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load replenishment plan", source))?
        .map(|row| row.from_db());
        let version = if let Some(plan) = plan.as_ref() {
            Some(
                diesel_async::RunQueryDsl::first::<CreditReplenishmentPlanVersionRowDb>(
                    credit_replenishment_plan_version::table
                        .filter(credit_replenishment_plan_version::dsl::plan_id.eq(plan.id))
                        .order(credit_replenishment_plan_version::dsl::version.desc())
                        .select(CreditReplenishmentPlanVersionRowDb::as_select()),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("load replenishment plan version", source))?
                .map(|row| row.from_db())
                .ok_or_else(|| {
                    CreditReplenishmentRepositoryError::Integrity(
                        "replenishment plan is missing its version".to_string(),
                    )
                })?,
            )
        } else {
            None
        };
        (plan, version)
    }};
}

pub struct CreditReplenishmentRepository;

#[derive(QueryableByName)]
struct IdLockRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    id: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CreditReplenishmentFailpoint {
    None,
    #[cfg(test)]
    AfterCycleInsert,
}

macro_rules! load_plan_versions {
    ($conn:ident, $plan_id:expr) => {{
        let rows = diesel_async::RunQueryDsl::load::<CreditReplenishmentPlanVersionRowDb>(
            credit_replenishment_plan_version::table
                .filter(credit_replenishment_plan_version::dsl::plan_id.eq($plan_id))
                .order((
                    credit_replenishment_plan_version::dsl::effective_from.asc(),
                    credit_replenishment_plan_version::dsl::version.asc(),
                ))
                .select(CreditReplenishmentPlanVersionRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("load replenishment plan versions", source))?;
        let versions = rows
            .into_iter()
            .map(|row| decode_version(row.from_db()))
            .collect::<Result<Vec<_>, _>>()?;
        if versions.is_empty() {
            return Err(CreditReplenishmentRepositoryError::Integrity(
                "replenishment plan has no versions".to_string(),
            ));
        }
        versions
    }};
}

macro_rules! lock_account_row_for_cycle {
    ($conn:ident, $backend:expr, $account_id:expr) => {{
        if $backend == DatabaseBackendKind::Postgres {
            let locked = diesel_async::RunQueryDsl::get_result::<IdLockRow>(
                diesel::sql_query(format!(
                    "SELECT id FROM credit_account WHERE id = {} FOR UPDATE",
                    $account_id
                )),
                &mut *$conn,
            )
            .await
            .optional()
            .map_err(|source| db_error("lock CreditAccount for cycle", source))?;
            if locked.as_ref().map(|row| row.id) != Some($account_id) {
                return Err(CreditReplenishmentRepositoryError::AccountNotFound(
                    $account_id,
                ));
            }
        } else {
            diesel_async::RunQueryDsl::execute(
                diesel::update(
                    credit_account::table.filter(credit_account::dsl::id.eq($account_id)),
                )
                .set(credit_account::dsl::updated_at.eq(credit_account::dsl::updated_at)),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("lock CreditAccount for cycle", source))?;
        }
        diesel_async::RunQueryDsl::first::<CreditAccountRowDb>(
            credit_account::table
                .filter(credit_account::dsl::id.eq($account_id))
                .select(CreditAccountRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load CreditAccount for cycle", source))?
        .map(|row| row.from_db())
        .ok_or(CreditReplenishmentRepositoryError::AccountNotFound(
            $account_id,
        ))?
    }};
}

macro_rules! lock_plan_row_for_cycle {
    ($conn:ident, $backend:expr, $plan_id:expr) => {{
        if $backend == DatabaseBackendKind::Postgres {
            let locked = diesel_async::RunQueryDsl::get_result::<IdLockRow>(
                diesel::sql_query(format!(
                    "SELECT id FROM credit_replenishment_plan WHERE id = {} FOR UPDATE",
                    $plan_id
                )),
                &mut *$conn,
            )
            .await
            .optional()
            .map_err(|source| db_error("lock replenishment plan for cycle", source))?;
            if locked.as_ref().map(|row| row.id) != Some($plan_id) {
                return Err(CreditReplenishmentRepositoryError::PlanIdNotFound($plan_id));
            }
        } else {
            diesel_async::RunQueryDsl::execute(
                diesel::update(
                    credit_replenishment_plan::table
                        .filter(credit_replenishment_plan::dsl::id.eq($plan_id)),
                )
                .set(
                    credit_replenishment_plan::dsl::updated_at
                        .eq(credit_replenishment_plan::dsl::updated_at),
                ),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("lock replenishment plan for cycle", source))?;
        }
        diesel_async::RunQueryDsl::first::<CreditReplenishmentPlanRowDb>(
            credit_replenishment_plan::table
                .filter(credit_replenishment_plan::dsl::id.eq($plan_id))
                .select(CreditReplenishmentPlanRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load locked replenishment plan", source))?
        .map(|row| row.from_db())
        .ok_or(CreditReplenishmentRepositoryError::PlanIdNotFound($plan_id))?
    }};
}

mod cycle;
mod mapping;
mod plan;
mod query;
mod timezone;

use mapping::*;

#[cfg(test)]
mod tests;
