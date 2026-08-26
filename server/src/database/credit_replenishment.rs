use chrono::{TimeZone, Utc};
use chrono_tz::Tz;
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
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
    credit::{
        CreditAmountError, CreditReplenishmentTerms, CreditScheduleError, ManagerAmountMicros,
        cycle_containing, next_cycle,
    },
    schema::enum_def::{
        CreditAccountStatus, CreditReplenishmentInterval, CreditReplenishmentMode,
        CreditTransactionKind,
    },
    utils::ID_GENERATOR,
};

/// A due-plan keyset page is loaded with one bounded statement.
pub const CREDIT_REPLENISHMENT_DUE_SCAN_QUERY_COUNT: usize = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreditReplenishmentPlanPayload {
    pub mode: CreditReplenishmentMode,
    pub interval: CreditReplenishmentInterval,
    pub grant_amount_micros: Option<i64>,
    pub cap_amount_micros: Option<i64>,
    pub target_amount_micros: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedCreditReplenishmentPlan {
    pub mode: CreditReplenishmentMode,
    pub interval: CreditReplenishmentInterval,
    pub timezone: String,
    pub amount_picos: i64,
    pub cap_amount_picos: Option<i64>,
    pub effective_from: i64,
    pub next_scheduled_at: i64,
}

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

impl CreditReplenishmentPlanPayload {
    pub fn validate_at(
        &self,
        now_ms: i64,
        timezone: Tz,
    ) -> Result<ValidatedCreditReplenishmentPlan, CreditReplenishmentRepositoryError> {
        if now_ms < 0 {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "timestamp must be non-negative",
            ));
        }
        let (terms, amount_picos, cap_amount_picos) = match self.mode {
            CreditReplenishmentMode::FixedGrant => {
                if self.target_amount_micros.is_some() {
                    return Err(CreditReplenishmentRepositoryError::Validation(
                        "FIXED_GRANT does not accept target_amount_micros",
                    ));
                }
                let grant = ManagerAmountMicros::try_new(self.grant_amount_micros.ok_or(
                    CreditReplenishmentRepositoryError::Validation(
                        "FIXED_GRANT requires grant_amount_micros",
                    ),
                )?)?
                .to_picos()?;
                let cap = ManagerAmountMicros::try_new(self.cap_amount_micros.ok_or(
                    CreditReplenishmentRepositoryError::Validation(
                        "FIXED_GRANT requires cap_amount_micros",
                    ),
                )?)?
                .to_picos()?;
                (
                    CreditReplenishmentTerms::fixed_grant(grant, cap)?,
                    grant,
                    Some(cap),
                )
            }
            CreditReplenishmentMode::TopUpTo => {
                if self.grant_amount_micros.is_some() || self.cap_amount_micros.is_some() {
                    return Err(CreditReplenishmentRepositoryError::Validation(
                        "TOP_UP_TO does not accept grant_amount_micros or cap_amount_micros",
                    ));
                }
                let target = ManagerAmountMicros::try_new(self.target_amount_micros.ok_or(
                    CreditReplenishmentRepositoryError::Validation(
                        "TOP_UP_TO requires target_amount_micros",
                    ),
                )?)?
                .to_picos()?;
                (CreditReplenishmentTerms::top_up_to(target)?, target, None)
            }
        };
        let _ = terms;
        let instant = Utc.timestamp_millis_opt(now_ms).single().ok_or(
            CreditReplenishmentRepositoryError::Validation(
                "timestamp is outside the supported calendar range",
            ),
        )?;
        let next = next_cycle(&cycle_containing(self.interval, timezone, instant)?)?;
        Ok(ValidatedCreditReplenishmentPlan {
            mode: self.mode,
            interval: self.interval,
            timezone: timezone.name().to_string(),
            amount_picos,
            cap_amount_picos,
            effective_from: now_ms,
            next_scheduled_at: next.scheduled_at_ms,
        })
    }
}

fn decode_version(
    row: CreditReplenishmentPlanVersionRow,
) -> Result<CreditReplenishmentPlanVersionSnapshot, CreditReplenishmentRepositoryError> {
    let terms = match row.mode {
        CreditReplenishmentMode::FixedGrant => CreditReplenishmentTerms::fixed_grant(
            row.amount_picos,
            row.cap_amount_picos.ok_or_else(|| {
                CreditReplenishmentRepositoryError::Integrity(
                    "FIXED_GRANT version is missing cap".to_string(),
                )
            })?,
        ),
        CreditReplenishmentMode::TopUpTo => {
            if row.cap_amount_picos.is_some() {
                return Err(CreditReplenishmentRepositoryError::Integrity(
                    "TOP_UP_TO version has a cap".to_string(),
                ));
            }
            CreditReplenishmentTerms::top_up_to(row.amount_picos)
        }
    }?;
    if terms.mode() != row.mode
        || row.id <= 0
        || row.plan_id <= 0
        || row.version <= 0
        || row.effective_from < 0
        || row.created_at < 0
        || row.timezone.trim() != row.timezone
        || row.timezone.parse::<Tz>().ok().map(|value| value.name()) != Some(row.timezone.as_str())
    {
        return Err(CreditReplenishmentRepositoryError::Integrity(
            "invalid replenishment plan version".to_string(),
        ));
    }
    Ok(CreditReplenishmentPlanVersionSnapshot {
        id: row.id,
        version: row.version,
        mode: row.mode,
        amount_picos: row.amount_picos,
        cap_amount_picos: row.cap_amount_picos,
        interval: row.interval_kind,
        timezone: row.timezone,
        effective_from: row.effective_from,
        created_at: row.created_at,
    })
}

fn decode_plan(
    row: CreditReplenishmentPlanRow,
    version: CreditReplenishmentPlanVersionRow,
) -> Result<CreditReplenishmentPlanSnapshot, CreditReplenishmentRepositoryError> {
    if row.id <= 0
        || row.credit_account_id <= 0
        || row.revision <= 0
        || row.created_at < 0
        || row.updated_at < row.created_at
        || row.next_scheduled_at.is_some_and(|value| value < 0)
        || row.enabled != row.next_scheduled_at.is_some()
        || version.plan_id != row.id
    {
        return Err(CreditReplenishmentRepositoryError::Integrity(
            "invalid replenishment plan header".to_string(),
        ));
    }
    Ok(CreditReplenishmentPlanSnapshot {
        id: row.id,
        credit_account_id: row.credit_account_id,
        revision: row.revision,
        enabled: row.enabled,
        next_scheduled_at: row.next_scheduled_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
        current_version: decode_version(version)?,
    })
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

fn terms_for_version(
    version: &CreditReplenishmentPlanVersionSnapshot,
) -> Result<CreditReplenishmentTerms, CreditReplenishmentRepositoryError> {
    match version.mode {
        CreditReplenishmentMode::FixedGrant => CreditReplenishmentTerms::fixed_grant(
            version.amount_picos,
            version.cap_amount_picos.ok_or_else(|| {
                CreditReplenishmentRepositoryError::Integrity(
                    "FIXED_GRANT version is missing cap".to_string(),
                )
            })?,
        ),
        CreditReplenishmentMode::TopUpTo => {
            CreditReplenishmentTerms::top_up_to(version.amount_picos)
        }
    }
    .map_err(Into::into)
}

fn boundary_for_version(
    version: &CreditReplenishmentPlanVersionSnapshot,
    scheduled_at: i64,
) -> Result<crate::credit::CreditCycleBoundary, CreditReplenishmentRepositoryError> {
    let timezone = version.timezone.parse::<Tz>().map_err(|_| {
        CreditReplenishmentRepositoryError::Integrity(
            "persisted replenishment timezone is invalid".to_string(),
        )
    })?;
    let instant = Utc
        .timestamp_millis_opt(scheduled_at)
        .single()
        .ok_or_else(|| {
            CreditReplenishmentRepositoryError::Integrity(
                "persisted replenishment schedule is outside calendar range".to_string(),
            )
        })?;
    let boundary = cycle_containing(version.interval, timezone, instant)?;
    if boundary.scheduled_at_ms != scheduled_at {
        return Err(CreditReplenishmentRepositoryError::Integrity(
            "replenishment header is not on its version calendar boundary".to_string(),
        ));
    }
    Ok(boundary)
}

fn applicable_version(
    versions: &[CreditReplenishmentPlanVersionSnapshot],
    scheduled_at: i64,
) -> Result<&CreditReplenishmentPlanVersionSnapshot, CreditReplenishmentRepositoryError> {
    versions
        .iter()
        .filter(|version| version.effective_from <= scheduled_at)
        .max_by_key(|version| (version.effective_from, version.version))
        .ok_or_else(|| {
            CreditReplenishmentRepositoryError::Integrity(
                "no replenishment plan version applies to the scheduled cycle".to_string(),
            )
        })
}

fn next_schedule_after(
    versions: &[CreditReplenishmentPlanVersionSnapshot],
    current_boundary: &crate::credit::CreditCycleBoundary,
) -> Result<i64, CreditReplenishmentRepositoryError> {
    let mut next_scheduled_at = next_cycle(current_boundary)?.scheduled_at_ms;
    if let Some(transition_at) = versions
        .iter()
        .filter(|version| version.effective_from > current_boundary.scheduled_at_ms)
        .map(|version| version.effective_from)
        .min()
    {
        next_scheduled_at = next_scheduled_at.min(transition_at);
    }
    let next_version = applicable_version(versions, next_scheduled_at)?;
    let _ = boundary_for_version(next_version, next_scheduled_at)?;
    Ok(next_scheduled_at)
}

fn decode_projection_for_cycle(
    row: CreditBalanceProjectionRow,
) -> Result<CreditBalanceProjectionRow, CreditReplenishmentRepositoryError> {
    if row.credit_account_id <= 0
        || row.revision < 0
        || row.consumed_amount_picos < 0
        || row.unknown_exposure_count < 0
        || row.updated_at < 0
        || (row.revision == 0) != row.last_transaction_id.is_none()
    {
        return Err(CreditReplenishmentRepositoryError::Integrity(
            "invalid credit balance projection for replenishment".to_string(),
        ));
    }
    Ok(row)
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

impl CreditReplenishmentRepository {
    pub async fn load_by_account(
        database: &DatabaseRuntime,
        account_id: i64,
    ) -> Result<Option<CreditReplenishmentPlanSnapshot>, CreditReplenishmentRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let (plan, version) = load_plan_rows!(conn, account_id);
                        match (plan, version) {
                            (Some(plan), Some(version)) => decode_plan(plan, version).map(Some),
                            (None, None) => Ok(None),
                            _ => Err(CreditReplenishmentRepositoryError::Integrity(
                                "replenishment plan/version shape is invalid".to_string(),
                            )),
                        }
                    })
                })
            })
            .await
    }

    pub async fn list_due(
        database: &DatabaseRuntime,
        now_ms: i64,
        after_plan_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<DueCreditReplenishmentPlan>, CreditReplenishmentRepositoryError> {
        if now_ms < 0 || after_plan_id.is_some_and(|id| id <= 0) || !(1..=100).contains(&limit) {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "due plan query is invalid",
            ));
        }
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut query = credit_replenishment_plan::table
                            .filter(credit_replenishment_plan::dsl::enabled.eq(true))
                            .filter(credit_replenishment_plan::dsl::next_scheduled_at.le(now_ms))
                            .into_boxed();
                        if let Some(after_plan_id) = after_plan_id {
                            query =
                                query.filter(credit_replenishment_plan::dsl::id.gt(after_plan_id));
                        }
                        let rows = diesel_async::RunQueryDsl::load::<CreditReplenishmentPlanRowDb>(
                            query
                                .order(credit_replenishment_plan::dsl::id.asc())
                                .limit(i64::try_from(limit).map_err(|_| {
                                    CreditReplenishmentRepositoryError::Validation(
                                        "due plan limit is invalid",
                                    )
                                })?)
                                .select(CreditReplenishmentPlanRowDb::as_select()),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("list due replenishment plans", source))?;
                        rows.into_iter()
                            .map(|row| {
                                let row = row.from_db();
                                Ok(DueCreditReplenishmentPlan {
                                    id: row.id,
                                    credit_account_id: row.credit_account_id,
                                    next_scheduled_at: row.next_scheduled_at.ok_or_else(|| {
                                        CreditReplenishmentRepositoryError::Integrity(
                                            "enabled replenishment plan has no schedule"
                                                .to_string(),
                                        )
                                    })?,
                                })
                            })
                            .collect()
                    })
                })
            })
            .await
    }

    pub async fn list_enabled(
        database: &DatabaseRuntime,
        after_plan_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<CreditReplenishmentPlanSnapshot>, CreditReplenishmentRepositoryError> {
        if after_plan_id.is_some_and(|id| id <= 0) || !(1..=100).contains(&limit) {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "enabled plan query is invalid",
            ));
        }
        let ids = database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut query = credit_replenishment_plan::table
                            .filter(credit_replenishment_plan::dsl::enabled.eq(true))
                            .into_boxed();
                        if let Some(after_plan_id) = after_plan_id {
                            query =
                                query.filter(credit_replenishment_plan::dsl::id.gt(after_plan_id));
                        }
                        diesel_async::RunQueryDsl::load::<i64>(
                            query
                                .order(credit_replenishment_plan::dsl::id.asc())
                                .limit(i64::try_from(limit).map_err(|_| {
                                    CreditReplenishmentRepositoryError::Validation(
                                        "enabled plan limit is invalid",
                                    )
                                })?)
                                .select(credit_replenishment_plan::dsl::id),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("list enabled replenishment plans", source))
                    })
                })
            })
            .await?;
        let mut snapshots = Vec::with_capacity(ids.len());
        for id in ids {
            let snapshot = database
                .run_domain_error(DatabaseWorkload::Background, move |connection| {
                    Box::pin(async move {
                        async_db_execute!(connection as conn, {
                            let plan = diesel_async::RunQueryDsl::first::<
                                CreditReplenishmentPlanRowDb,
                            >(
                                credit_replenishment_plan::table
                                    .filter(credit_replenishment_plan::dsl::id.eq(id))
                                    .select(CreditReplenishmentPlanRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("load enabled replenishment plan", source))?
                            .from_db();
                            let version = diesel_async::RunQueryDsl::first::<
                                CreditReplenishmentPlanVersionRowDb,
                            >(
                                credit_replenishment_plan_version::table
                                    .filter(credit_replenishment_plan_version::dsl::plan_id.eq(id))
                                    .order(credit_replenishment_plan_version::dsl::version.desc())
                                    .select(CreditReplenishmentPlanVersionRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load enabled replenishment version", source)
                            })?
                            .from_db();
                            decode_plan(plan, version)
                        })
                    })
                })
                .await?;
            snapshots.push(snapshot);
        }
        Ok(snapshots)
    }

    pub async fn execute_due_cycle(
        database: &DatabaseRuntime,
        plan_id: i64,
        now_ms: i64,
    ) -> Result<ExecuteCreditReplenishmentCycleOutcome, CreditReplenishmentRepositoryError> {
        Self::execute_due_cycle_with_failpoint(
            database,
            plan_id,
            now_ms,
            CreditReplenishmentFailpoint::None,
        )
        .await
    }

    async fn execute_due_cycle_with_failpoint(
        database: &DatabaseRuntime,
        plan_id: i64,
        now_ms: i64,
        failpoint: CreditReplenishmentFailpoint,
    ) -> Result<ExecuteCreditReplenishmentCycleOutcome, CreditReplenishmentRepositoryError> {
        if plan_id <= 0 || now_ms < 0 {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "plan id and worker timestamp are invalid",
            ));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    credit_plan_transaction!(connection as conn, {
                        if backend == DatabaseBackendKind::Sqlite {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_replenishment_plan::table
                                        .filter(credit_replenishment_plan::dsl::id.eq(plan_id)),
                                )
                                .set(
                                    credit_replenishment_plan::dsl::updated_at
                                        .eq(credit_replenishment_plan::dsl::updated_at),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("acquire SQLite cycle writer lock", source)
                            })?;
                        }
                        let initial = diesel_async::RunQueryDsl::first::<
                            CreditReplenishmentPlanRowDb,
                        >(
                            credit_replenishment_plan::table
                                .filter(credit_replenishment_plan::dsl::id.eq(plan_id))
                                .select(CreditReplenishmentPlanRowDb::as_select()),
                            &mut *conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load replenishment plan for cycle", source))?
                        .map(|row| row.from_db())
                        .ok_or(CreditReplenishmentRepositoryError::PlanIdNotFound(plan_id))?;
                        let account =
                            lock_account_row_for_cycle!(conn, backend, initial.credit_account_id);
                        let mut plan = lock_plan_row_for_cycle!(conn, backend, plan_id);
                        if plan.credit_account_id != account.id {
                            return Err(CreditReplenishmentRepositoryError::Integrity(
                                "replenishment plan account changed while locking".to_string(),
                            ));
                        }
                        if now_ms < account.created_at || now_ms < plan.created_at {
                            return Err(CreditReplenishmentRepositoryError::Validation(
                                "worker timestamp precedes the replenishment aggregate",
                            ));
                        }
                        if account.status != CreditAccountStatus::Open {
                            if plan.enabled || plan.next_scheduled_at.is_some() {
                                plan.enabled = false;
                                plan.next_scheduled_at = None;
                                plan.updated_at = now_ms.max(plan.updated_at);
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        credit_replenishment_plan::table
                                            .filter(credit_replenishment_plan::dsl::id.eq(plan.id)),
                                    )
                                    .set((
                                        credit_replenishment_plan::dsl::enabled.eq(false),
                                        credit_replenishment_plan::dsl::next_scheduled_at
                                            .eq(None::<i64>),
                                        credit_replenishment_plan::dsl::updated_at
                                            .eq(plan.updated_at),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("stop replenishment plan for closed account", source)
                                })?;
                            }
                            return Ok(ExecuteCreditReplenishmentCycleOutcome::Closed);
                        }
                        if !plan.enabled {
                            return Ok(ExecuteCreditReplenishmentCycleOutcome::Disabled);
                        }
                        let scheduled_at = plan.next_scheduled_at.ok_or_else(|| {
                            CreditReplenishmentRepositoryError::Integrity(
                                "enabled replenishment plan has no schedule".to_string(),
                            )
                        })?;
                        if scheduled_at > now_ms {
                            return Ok(ExecuteCreditReplenishmentCycleOutcome::NotDue {
                                next_scheduled_at: scheduled_at,
                            });
                        }
                        let versions = load_plan_versions!(conn, plan_id);
                        let version = applicable_version(&versions, scheduled_at)?.clone();
                        let boundary = boundary_for_version(&version, scheduled_at)?;
                        let next_scheduled_at = next_schedule_after(&versions, &boundary)?;

                        let existing_cycle = diesel_async::RunQueryDsl::first::<
                            CreditReplenishmentCycleRowDb,
                        >(
                            credit_replenishment_cycle::table
                                .filter(credit_replenishment_cycle::dsl::plan_id.eq(plan_id))
                                .filter(
                                    credit_replenishment_cycle::dsl::local_cycle_key
                                        .eq(&boundary.local_cycle_key),
                                )
                                .select(CreditReplenishmentCycleRowDb::as_select()),
                            &mut *conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("find replenishment cycle receipt", source))?;
                        if existing_cycle.is_some() {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_replenishment_plan::table
                                        .filter(credit_replenishment_plan::dsl::id.eq(plan_id)),
                                )
                                .set((
                                    credit_replenishment_plan::dsl::next_scheduled_at
                                        .eq(Some(next_scheduled_at)),
                                    credit_replenishment_plan::dsl::updated_at
                                        .eq(now_ms.max(plan.updated_at)),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("advance duplicate replenishment cycle", source)
                            })?;
                            return Ok(ExecuteCreditReplenishmentCycleOutcome::AdvancedExisting {
                                next_scheduled_at,
                            });
                        }

                        let projection =
                            diesel_async::RunQueryDsl::first::<CreditBalanceProjectionRowDb>(
                                credit_balance_projection::table
                                    .filter(
                                        credit_balance_projection::dsl::credit_account_id
                                            .eq(account.id),
                                    )
                                    .select(CreditBalanceProjectionRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| {
                                db_error("load CreditBalanceProjection for cycle", source)
                            })?
                            .map(|row| row.from_db())
                            .ok_or_else(|| {
                                CreditReplenishmentRepositoryError::Integrity(
                                    "credit account has no balance projection".to_string(),
                                )
                            })?;
                        let mut projection = decode_projection_for_cycle(projection)?;
                        let balance_before_picos = projection.available_amount_picos;
                        let (granted_amount_picos, balance_after_picos) =
                            terms_for_version(&version)?.apply_to_balance(balance_before_picos)?;
                        let cycle = CreditReplenishmentCycleRow {
                            id: ID_GENERATOR.generate_id(),
                            plan_id,
                            plan_version_id: version.id,
                            local_cycle_key: boundary.local_cycle_key.clone(),
                            scheduled_at,
                            balance_before_picos,
                            balance_after_picos,
                            granted_amount_picos,
                            created_at: now_ms,
                        };
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(credit_replenishment_cycle::table)
                                .values(CreditReplenishmentCycleRowDb::to_db(&cycle)),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("insert replenishment cycle receipt", source))?;
                        #[cfg(test)]
                        if failpoint == CreditReplenishmentFailpoint::AfterCycleInsert {
                            return Err(CreditReplenishmentRepositoryError::InjectedFailure);
                        }
                        #[cfg(not(test))]
                        let _ = failpoint;

                        let credit_transaction_id = if granted_amount_picos > 0 {
                            let transaction = CreditTransactionRow {
                                id: ID_GENERATOR.generate_id(),
                                credit_account_id: account.id,
                                kind: CreditTransactionKind::PeriodicGrant,
                                amount_picos: granted_amount_picos,
                                operation_id: None,
                                reason: None,
                                request_record_id: None,
                                replenishment_cycle_id: Some(cycle.id),
                                created_at: now_ms,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_transaction::table)
                                    .values(CreditTransactionRowDb::to_db(&transaction)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("insert periodic replenishment transaction", source)
                            })?;
                            projection.revision = projection.revision.checked_add(1).ok_or(
                                CreditReplenishmentRepositoryError::Validation(
                                    "credit projection revision overflow",
                                ),
                            )?;
                            projection.available_amount_picos = balance_after_picos;
                            projection.last_transaction_id = Some(transaction.id);
                            projection.updated_at = now_ms.max(projection.updated_at);
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_balance_projection::table.filter(
                                        credit_balance_projection::dsl::credit_account_id
                                            .eq(account.id),
                                    ),
                                )
                                .set((
                                    credit_balance_projection::dsl::revision
                                        .eq(projection.revision),
                                    credit_balance_projection::dsl::available_amount_picos
                                        .eq(projection.available_amount_picos),
                                    credit_balance_projection::dsl::consumed_amount_picos
                                        .eq(projection.consumed_amount_picos),
                                    credit_balance_projection::dsl::unknown_exposure_count
                                        .eq(projection.unknown_exposure_count),
                                    credit_balance_projection::dsl::last_transaction_id
                                        .eq(projection.last_transaction_id),
                                    credit_balance_projection::dsl::updated_at
                                        .eq(projection.updated_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("replace CreditBalanceProjection for cycle", source)
                            })?;
                            if affected != 1 {
                                return Err(CreditReplenishmentRepositoryError::Integrity(
                                    "periodic projection update affected no row".to_string(),
                                ));
                            }
                            Some(transaction.id)
                        } else {
                            None
                        };

                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                credit_replenishment_plan::table
                                    .filter(credit_replenishment_plan::dsl::id.eq(plan_id)),
                            )
                            .set((
                                credit_replenishment_plan::dsl::next_scheduled_at
                                    .eq(Some(next_scheduled_at)),
                                credit_replenishment_plan::dsl::updated_at
                                    .eq(now_ms.max(plan.updated_at)),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("advance replenishment plan", source))?;
                        if affected != 1 {
                            return Err(CreditReplenishmentRepositoryError::Integrity(
                                "replenishment plan advance affected no row".to_string(),
                            ));
                        }
                        Ok(ExecuteCreditReplenishmentCycleOutcome::Applied {
                            cycle: CreditReplenishmentCycleSnapshot {
                                id: cycle.id,
                                plan_id,
                                plan_version_id: version.id,
                                plan_version: version.version,
                                timezone: version.timezone,
                                local_cycle_key: cycle.local_cycle_key,
                                scheduled_at,
                                balance_before_picos,
                                balance_after_picos,
                                granted_amount_picos,
                                credit_transaction_id,
                                projection_revision: projection.revision,
                                created_at: now_ms,
                            },
                            next_scheduled_at,
                        })
                    })
                })
            })
            .await
    }

    pub async fn version_server_timezone(
        database: &DatabaseRuntime,
        plan_id: i64,
        timezone: Tz,
        now_ms: i64,
    ) -> Result<VersionServerTimezoneOutcome, CreditReplenishmentRepositoryError> {
        if plan_id <= 0 || now_ms < 0 {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "plan id and timezone transition timestamp are invalid",
            ));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    credit_plan_transaction!(connection as conn, {
                        if backend == DatabaseBackendKind::Sqlite {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_replenishment_plan::table
                                        .filter(credit_replenishment_plan::dsl::id.eq(plan_id)),
                                )
                                .set(
                                    credit_replenishment_plan::dsl::updated_at
                                        .eq(credit_replenishment_plan::dsl::updated_at),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("acquire SQLite timezone writer lock", source)
                            })?;
                        }
                        let initial =
                            diesel_async::RunQueryDsl::first::<CreditReplenishmentPlanRowDb>(
                                credit_replenishment_plan::table
                                    .filter(credit_replenishment_plan::dsl::id.eq(plan_id))
                                    .select(CreditReplenishmentPlanRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| {
                                db_error("load replenishment plan for timezone transition", source)
                            })?
                            .map(|row| row.from_db())
                            .ok_or(CreditReplenishmentRepositoryError::PlanIdNotFound(plan_id))?;
                        let account =
                            lock_account_row_for_cycle!(conn, backend, initial.credit_account_id);
                        let mut plan = lock_plan_row_for_cycle!(conn, backend, plan_id);
                        if now_ms < account.created_at || now_ms < plan.created_at {
                            return Err(CreditReplenishmentRepositoryError::Validation(
                                "timezone transition precedes the replenishment aggregate",
                            ));
                        }
                        if account.status != CreditAccountStatus::Open {
                            if plan.enabled || plan.next_scheduled_at.is_some() {
                                plan.enabled = false;
                                plan.next_scheduled_at = None;
                                plan.updated_at = now_ms.max(plan.updated_at);
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        credit_replenishment_plan::table
                                            .filter(credit_replenishment_plan::dsl::id.eq(plan_id)),
                                    )
                                    .set((
                                        credit_replenishment_plan::dsl::enabled.eq(false),
                                        credit_replenishment_plan::dsl::next_scheduled_at
                                            .eq(None::<i64>),
                                        credit_replenishment_plan::dsl::updated_at
                                            .eq(plan.updated_at),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error(
                                        "stop closed-account plan during timezone transition",
                                        source,
                                    )
                                })?;
                            }
                            return Ok(VersionServerTimezoneOutcome::Closed);
                        }
                        if !plan.enabled {
                            return Ok(VersionServerTimezoneOutcome::Disabled);
                        }
                        let scheduled_at = plan.next_scheduled_at.ok_or_else(|| {
                            CreditReplenishmentRepositoryError::Integrity(
                                "enabled replenishment plan has no schedule".to_string(),
                            )
                        })?;
                        if scheduled_at <= now_ms {
                            return Ok(VersionServerTimezoneOutcome::Due);
                        }
                        let versions = load_plan_versions!(conn, plan_id);
                        let latest = versions
                            .iter()
                            .max_by_key(|version| version.version)
                            .ok_or_else(|| {
                                CreditReplenishmentRepositoryError::Integrity(
                                    "replenishment plan has no latest version".to_string(),
                                )
                            })?;
                        if latest.timezone == timezone.name() {
                            return Ok(VersionServerTimezoneOutcome::Unchanged);
                        }
                        let now = Utc.timestamp_millis_opt(now_ms).single().ok_or(
                            CreditReplenishmentRepositoryError::Validation(
                                "timezone transition timestamp is outside calendar range",
                            ),
                        )?;
                        let effective_boundary =
                            next_cycle(&cycle_containing(latest.interval, timezone, now)?)?;
                        let version = CreditReplenishmentPlanVersionRow {
                            id: ID_GENERATOR.generate_id(),
                            plan_id,
                            version: latest.version.checked_add(1).ok_or(
                                CreditReplenishmentRepositoryError::Validation(
                                    "plan version overflow",
                                ),
                            )?,
                            mode: latest.mode,
                            amount_picos: latest.amount_picos,
                            cap_amount_picos: latest.cap_amount_picos,
                            interval_kind: latest.interval,
                            timezone: timezone.name().to_string(),
                            effective_from: effective_boundary.scheduled_at_ms,
                            created_at: now_ms,
                        };
                        plan.revision = plan.revision.checked_add(1).ok_or(
                            CreditReplenishmentRepositoryError::Validation(
                                "plan revision overflow",
                            ),
                        )?;
                        plan.next_scheduled_at = Some(effective_boundary.scheduled_at_ms);
                        plan.updated_at = now_ms.max(plan.updated_at);
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(credit_replenishment_plan_version::table)
                                .values(CreditReplenishmentPlanVersionRowDb::to_db(&version)),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("append server-timezone plan version", source)
                        })?;
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                credit_replenishment_plan::table
                                    .filter(credit_replenishment_plan::dsl::id.eq(plan_id)),
                            )
                            .set((
                                credit_replenishment_plan::dsl::revision.eq(plan.revision),
                                credit_replenishment_plan::dsl::next_scheduled_at
                                    .eq(plan.next_scheduled_at),
                                credit_replenishment_plan::dsl::updated_at.eq(plan.updated_at),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("activate server-timezone plan version", source)
                        })?;
                        if affected != 1 {
                            return Err(CreditReplenishmentRepositoryError::Integrity(
                                "timezone plan update affected no row".to_string(),
                            ));
                        }
                        Ok(VersionServerTimezoneOutcome::Appended(decode_plan(
                            plan, version,
                        )?))
                    })
                })
            })
            .await
    }

    pub async fn replace(
        database: &DatabaseRuntime,
        account_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
        timezone: Tz,
        now_ms: i64,
    ) -> Result<CreditReplenishmentPlanSnapshot, CreditReplenishmentRepositoryError> {
        if account_id <= 0 || expected_revision < 0 {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "account id must be positive and expected_revision non-negative",
            ));
        }
        let validated = payload.validate_at(now_ms, timezone)?;
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    credit_plan_transaction!(connection as conn, {
                        let _account = lock_account!(conn, backend, account_id);
                        let (existing, latest_version) = load_plan_rows!(conn, account_id);
                        let (plan, version_number, effective_from) = if let Some(mut plan) =
                            existing
                        {
                            if plan.revision != expected_revision {
                                return Err(CreditReplenishmentRepositoryError::RevisionConflict {
                                    expected: expected_revision,
                                    actual: plan.revision,
                                });
                            }
                            plan.revision = plan.revision.checked_add(1).ok_or(
                                CreditReplenishmentRepositoryError::Validation(
                                    "plan revision overflow",
                                ),
                            )?;
                            let preserve_due = plan.enabled
                                && plan
                                    .next_scheduled_at
                                    .is_some_and(|scheduled| scheduled <= now_ms);
                            plan.enabled = true;
                            plan.next_scheduled_at = Some(if preserve_due {
                                plan.next_scheduled_at
                                    .expect("enabled due plan has a schedule")
                            } else {
                                validated.next_scheduled_at
                            });
                            plan.updated_at = now_ms;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    credit_replenishment_plan::table
                                        .filter(credit_replenishment_plan::dsl::id.eq(plan.id))
                                        .filter(
                                            credit_replenishment_plan::dsl::revision
                                                .eq(expected_revision),
                                        ),
                                )
                                .set((
                                    credit_replenishment_plan::dsl::revision.eq(plan.revision),
                                    credit_replenishment_plan::dsl::enabled.eq(true),
                                    credit_replenishment_plan::dsl::next_scheduled_at
                                        .eq(plan.next_scheduled_at),
                                    credit_replenishment_plan::dsl::updated_at.eq(now_ms),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("replace replenishment plan", source))?;
                            if affected != 1 {
                                return Err(CreditReplenishmentRepositoryError::Integrity(
                                    "replenishment plan update affected no row".to_string(),
                                ));
                            }
                            let latest = latest_version.ok_or_else(|| {
                                CreditReplenishmentRepositoryError::Integrity(
                                    "replenishment plan is missing its version".to_string(),
                                )
                            })?;
                            (
                                plan,
                                latest.version.checked_add(1).ok_or(
                                    CreditReplenishmentRepositoryError::Validation(
                                        "plan version overflow",
                                    ),
                                )?,
                                validated.next_scheduled_at,
                            )
                        } else {
                            if expected_revision != 0 {
                                return Err(CreditReplenishmentRepositoryError::RevisionConflict {
                                    expected: expected_revision,
                                    actual: 0,
                                });
                            }
                            let plan = CreditReplenishmentPlanRow {
                                id: ID_GENERATOR.generate_id(),
                                credit_account_id: account_id,
                                revision: 1,
                                enabled: true,
                                next_scheduled_at: Some(validated.next_scheduled_at),
                                created_at: now_ms,
                                updated_at: now_ms,
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(credit_replenishment_plan::table)
                                    .values(CreditReplenishmentPlanRowDb::to_db(&plan)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("create replenishment plan", source))?;
                            (plan, 1, validated.effective_from)
                        };
                        let version = CreditReplenishmentPlanVersionRow {
                            id: ID_GENERATOR.generate_id(),
                            plan_id: plan.id,
                            version: version_number,
                            mode: validated.mode,
                            amount_picos: validated.amount_picos,
                            cap_amount_picos: validated.cap_amount_picos,
                            interval_kind: validated.interval,
                            timezone: validated.timezone,
                            effective_from,
                            created_at: now_ms,
                        };
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(credit_replenishment_plan_version::table)
                                .values(CreditReplenishmentPlanVersionRowDb::to_db(&version)),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("insert replenishment plan version", source))?;
                        decode_plan(plan, version)
                    })
                })
            })
            .await
    }

    pub async fn disable(
        database: &DatabaseRuntime,
        account_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<CreditReplenishmentPlanSnapshot, CreditReplenishmentRepositoryError> {
        if account_id <= 0 || expected_revision <= 0 || now_ms < 0 {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "account id, expected_revision, and timestamp are invalid",
            ));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    credit_plan_transaction!(connection as conn, {
                        let _account = lock_account!(conn, backend, account_id);
                        let (plan, version) = load_plan_rows!(conn, account_id);
                        let mut plan = plan
                            .ok_or(CreditReplenishmentRepositoryError::PlanNotFound(account_id))?;
                        let version = version.ok_or_else(|| {
                            CreditReplenishmentRepositoryError::Integrity(
                                "replenishment plan is missing its version".to_string(),
                            )
                        })?;
                        if plan.revision != expected_revision {
                            return Err(CreditReplenishmentRepositoryError::RevisionConflict {
                                expected: expected_revision,
                                actual: plan.revision,
                            });
                        }
                        if !plan.enabled {
                            return Err(CreditReplenishmentRepositoryError::AlreadyDisabled);
                        }
                        plan.revision = plan.revision.checked_add(1).ok_or(
                            CreditReplenishmentRepositoryError::Validation(
                                "plan revision overflow",
                            ),
                        )?;
                        plan.enabled = false;
                        plan.next_scheduled_at = None;
                        plan.updated_at = now_ms;
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                credit_replenishment_plan::table
                                    .filter(credit_replenishment_plan::dsl::id.eq(plan.id))
                                    .filter(
                                        credit_replenishment_plan::dsl::revision
                                            .eq(expected_revision),
                                    ),
                            )
                            .set((
                                credit_replenishment_plan::dsl::revision.eq(plan.revision),
                                credit_replenishment_plan::dsl::enabled.eq(false),
                                credit_replenishment_plan::dsl::next_scheduled_at.eq(None::<i64>),
                                credit_replenishment_plan::dsl::updated_at.eq(now_ms),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("disable replenishment plan", source))?;
                        if affected != 1 {
                            return Err(CreditReplenishmentRepositoryError::Integrity(
                                "replenishment plan disable affected no row".to_string(),
                            ));
                        }
                        decode_plan(plan, version)
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::TimeZone;
    use serde_json::json;
    use uuid::Uuid;

    use super::*;
    use crate::{
        credit::AccountCurrency,
        database::{
            TestDatabase,
            api_key::{
                ApiKey, CreateApiKeyCreditAccountPayload, CreateApiKeyPayload, RequiredNullable,
            },
            credit_account::{CreditAccountRepository, ManagerAdjustmentInput},
        },
        schema::enum_def::Action,
    };

    fn key_payload() -> CreateApiKeyPayload {
        CreateApiKeyPayload {
            name: "credit-plan-repository".to_string(),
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
                replenishment_plan: RequiredNullable(None),
            },
        }
    }

    fn fixed() -> CreditReplenishmentPlanPayload {
        CreditReplenishmentPlanPayload {
            mode: CreditReplenishmentMode::FixedGrant,
            interval: CreditReplenishmentInterval::Daily,
            grant_amount_micros: Some(10),
            cap_amount_micros: Some(30),
            target_amount_micros: None,
        }
    }

    #[test]
    fn plan_payload_is_strict_and_mode_specific() {
        assert!(
            serde_json::from_value::<CreditReplenishmentPlanPayload>(json!({
                "mode": "FIXED_GRANT",
                "interval": "DAILY",
                "grant_amount_micros": 1,
                "cap_amount_micros": 2,
                "target_amount_micros": null
            }))
            .is_ok()
        );
        assert!(
            serde_json::from_value::<CreditReplenishmentPlanPayload>(json!({
                "mode": "FIXED_GRANT",
                "interval": "DAILY",
                "grant_amount_micros": 1,
                "cap_amount_micros": 2,
                "target_amount_micros": null,
                "timezone": "UTC"
            }))
            .is_err()
        );
        let mut invalid = fixed();
        invalid.target_amount_micros = Some(1);
        assert!(matches!(
            invalid.validate_at(1_777_000_000_000, chrono_tz::UTC),
            Err(CreditReplenishmentRepositoryError::Validation(_))
        ));
    }

    #[tokio::test]
    async fn sqlite_plan_replace_disable_and_revision_contract_is_versioned() {
        let database = TestDatabase::new_sqlite_default("r76-credit-plan-repository.sqlite").await;
        let created = ApiKey::create_test_aggregate(database.runtime().as_ref(), &key_payload())
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;

        let first = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            account_id,
            0,
            fixed(),
            chrono_tz::Asia::Shanghai,
            1_777_000_000_000,
        )
        .await
        .unwrap();
        assert_eq!(first.revision, 1);
        assert_eq!(first.current_version.version, 1);
        assert!(first.enabled);
        assert!(matches!(
            CreditReplenishmentRepository::replace(
                database.runtime().as_ref(),
                account_id,
                0,
                fixed(),
                chrono_tz::Asia::Shanghai,
                1_777_000_000_001,
            )
            .await,
            Err(CreditReplenishmentRepositoryError::RevisionConflict {
                expected: 0,
                actual: 1
            })
        ));

        let disabled = CreditReplenishmentRepository::disable(
            database.runtime().as_ref(),
            account_id,
            1,
            1_777_000_000_002,
        )
        .await
        .unwrap();
        assert_eq!(disabled.revision, 2);
        assert!(!disabled.enabled);
        assert_eq!(disabled.current_version.version, 1);

        let top_up = CreditReplenishmentPlanPayload {
            mode: CreditReplenishmentMode::TopUpTo,
            interval: CreditReplenishmentInterval::Monthly,
            grant_amount_micros: None,
            cap_amount_micros: None,
            target_amount_micros: Some(50),
        };
        let reenabled = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            account_id,
            2,
            top_up,
            chrono_tz::UTC,
            1_777_000_000_003,
        )
        .await
        .unwrap();
        assert_eq!(reenabled.revision, 3);
        assert_eq!(reenabled.current_version.version, 2);
        assert!(reenabled.enabled);
    }

    #[tokio::test]
    async fn sqlite_five_missed_cycles_are_atomic_capped_and_zero_grants_keep_receipts() {
        let database = TestDatabase::new_sqlite_default("r76-credit-plan-catch-up.sqlite").await;
        let created = ApiKey::create_test_aggregate(database.runtime().as_ref(), &key_payload())
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;
        let created_at = Utc
            .with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let due_at = Utc
            .with_ymd_and_hms(2030, 8, 25, 0, 0, 0)
            .unwrap()
            .timestamp_millis();
        let plan = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            account_id,
            0,
            fixed(),
            chrono_tz::UTC,
            created_at,
        )
        .await
        .unwrap();

        let mut grants = Vec::new();
        let mut transactions = Vec::new();
        for expected_day in 21..=25 {
            let outcome = CreditReplenishmentRepository::execute_due_cycle(
                database.runtime().as_ref(),
                plan.id,
                due_at,
            )
            .await
            .unwrap();
            let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } = outcome else {
                panic!("missed cycle should be applied")
            };
            assert_eq!(
                cycle.local_cycle_key,
                format!("DAILY:2030-08-{expected_day}")
            );
            assert_eq!(cycle.timezone, "UTC");
            assert_eq!(
                cycle
                    .balance_before_picos
                    .checked_add(cycle.granted_amount_picos)
                    .unwrap(),
                cycle.balance_after_picos
            );
            grants.push(cycle.granted_amount_picos);
            transactions.push(cycle.credit_transaction_id);
        }
        assert_eq!(grants, vec![10_000_000, 10_000_000, 10_000_000, 0, 0]);
        assert_eq!(transactions.iter().filter(|id| id.is_some()).count(), 3);
        assert!(matches!(
            CreditReplenishmentRepository::execute_due_cycle(
                database.runtime().as_ref(),
                plan.id,
                due_at,
            )
            .await
            .unwrap(),
            ExecuteCreditReplenishmentCycleOutcome::NotDue { .. }
        ));
        let account = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(account.projection.available_amount_picos, 30_000_000);
        assert_eq!(account.projection.revision, 3);
    }

    #[tokio::test]
    async fn sqlite_top_up_repairs_negative_balance_without_deducting_above_target() {
        let database = TestDatabase::new_sqlite_default("r76-credit-plan-top-up.sqlite").await;
        let created = ApiKey::create_test_aggregate(database.runtime().as_ref(), &key_payload())
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;
        let now_ms = Utc::now().timestamp_millis();
        CreditAccountRepository::adjust(
            database.runtime().as_ref(),
            ManagerAdjustmentInput {
                account_id,
                operation_id: Uuid::from_u128(1),
                operation: crate::credit::CreditAdjustmentOperation::Deduct,
                amount: ManagerAmountMicros::try_new(10).unwrap(),
                reason: "create negative balance".to_string(),
                created_at: now_ms + 1,
            },
        )
        .await
        .unwrap();
        let plan = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            account_id,
            0,
            CreditReplenishmentPlanPayload {
                mode: CreditReplenishmentMode::TopUpTo,
                interval: CreditReplenishmentInterval::Daily,
                grant_amount_micros: None,
                cap_amount_micros: None,
                target_amount_micros: Some(25),
            },
            chrono_tz::UTC,
            now_ms + 2,
        )
        .await
        .unwrap();
        let due_at = plan.next_scheduled_at.unwrap();
        let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
            CreditReplenishmentRepository::execute_due_cycle(
                database.runtime().as_ref(),
                plan.id,
                due_at,
            )
            .await
            .unwrap()
        else {
            panic!("top-up cycle should apply")
        };
        assert_eq!(cycle.balance_before_picos, -10_000_000);
        assert_eq!(cycle.granted_amount_picos, 35_000_000);
        assert_eq!(cycle.balance_after_picos, 25_000_000);

        let next_due =
            CreditReplenishmentRepository::load_by_account(database.runtime().as_ref(), account_id)
                .await
                .unwrap()
                .unwrap()
                .next_scheduled_at
                .unwrap();
        let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
            CreditReplenishmentRepository::execute_due_cycle(
                database.runtime().as_ref(),
                plan.id,
                next_due,
            )
            .await
            .unwrap()
        else {
            panic!("no-op top-up cycle should still form a receipt")
        };
        assert_eq!(cycle.granted_amount_picos, 0);
        assert_eq!(cycle.balance_before_picos, 25_000_000);
        assert_eq!(cycle.balance_after_picos, 25_000_000);
        assert!(cycle.credit_transaction_id.is_none());
    }

    #[tokio::test]
    async fn sqlite_cycle_failpoint_rolls_back_and_two_workers_form_one_due_receipt() {
        let database = TestDatabase::new_sqlite_default("r76-credit-plan-concurrent.sqlite").await;
        let created = ApiKey::create_test_aggregate(database.runtime().as_ref(), &key_payload())
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;
        let plan = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            account_id,
            0,
            fixed(),
            chrono_tz::UTC,
            Utc.with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
                .unwrap()
                .timestamp_millis(),
        )
        .await
        .unwrap();
        let due_at = plan.next_scheduled_at.unwrap();
        assert!(matches!(
            CreditReplenishmentRepository::execute_due_cycle_with_failpoint(
                database.runtime().as_ref(),
                plan.id,
                due_at,
                CreditReplenishmentFailpoint::AfterCycleInsert,
            )
            .await,
            Err(CreditReplenishmentRepositoryError::InjectedFailure)
        ));
        let unchanged = CreditAccountRepository::load(database.runtime().as_ref(), account_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unchanged.projection.revision, 0);

        let runtime = database.runtime();
        let left = tokio::spawn({
            let runtime = Arc::clone(&runtime);
            async move {
                CreditReplenishmentRepository::execute_due_cycle(&runtime, plan.id, due_at).await
            }
        });
        let right = tokio::spawn({
            let runtime = Arc::clone(&runtime);
            async move {
                CreditReplenishmentRepository::execute_due_cycle(&runtime, plan.id, due_at).await
            }
        });
        let outcomes = [left.await.unwrap().unwrap(), right.await.unwrap().unwrap()];
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(
                    outcome,
                    ExecuteCreditReplenishmentCycleOutcome::Applied { .. }
                ))
                .count(),
            1
        );
        assert_eq!(
            outcomes
                .iter()
                .filter(|outcome| matches!(
                    outcome,
                    ExecuteCreditReplenishmentCycleOutcome::NotDue { .. }
                ))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn sqlite_timezone_change_waits_for_old_missed_cycles_then_versions_future_boundary() {
        let database = TestDatabase::new_sqlite_default("r76-credit-plan-timezone.sqlite").await;
        let created = ApiKey::create_test_aggregate(database.runtime().as_ref(), &key_payload())
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;
        let created_at = Utc
            .with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let catch_up_at = Utc
            .with_ymd_and_hms(2030, 8, 21, 0, 0, 0)
            .unwrap()
            .timestamp_millis();
        let plan = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            account_id,
            0,
            fixed(),
            chrono_tz::UTC,
            created_at,
        )
        .await
        .unwrap();
        assert_eq!(
            CreditReplenishmentRepository::version_server_timezone(
                database.runtime().as_ref(),
                plan.id,
                chrono_tz::Asia::Shanghai,
                catch_up_at,
            )
            .await
            .unwrap(),
            VersionServerTimezoneOutcome::Due
        );
        let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
            CreditReplenishmentRepository::execute_due_cycle(
                database.runtime().as_ref(),
                plan.id,
                catch_up_at,
            )
            .await
            .unwrap()
        else {
            panic!("old UTC cycle should catch up")
        };
        assert_eq!(cycle.timezone, "UTC");
        let transitioned = CreditReplenishmentRepository::version_server_timezone(
            database.runtime().as_ref(),
            plan.id,
            chrono_tz::Asia::Shanghai,
            catch_up_at,
        )
        .await
        .unwrap();
        let VersionServerTimezoneOutcome::Appended(transitioned) = transitioned else {
            panic!("future timezone version should append")
        };
        assert_eq!(transitioned.revision, 2);
        assert_eq!(transitioned.current_version.version, 2);
        assert_eq!(transitioned.current_version.timezone, "Asia/Shanghai");
        assert!(transitioned.current_version.effective_from > catch_up_at);
        assert_eq!(
            transitioned.next_scheduled_at,
            Some(transitioned.current_version.effective_from)
        );
    }

    #[tokio::test]
    async fn sqlite_plan_update_preserves_due_old_version_and_applies_new_terms_only_in_future() {
        let database =
            TestDatabase::new_sqlite_default("r76-credit-plan-update-boundary.sqlite").await;
        let created = ApiKey::create_test_aggregate(database.runtime().as_ref(), &key_payload())
            .await
            .unwrap();
        let account_id = created.detail.credit_account.id;
        let created_at = Utc
            .with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let update_at = Utc
            .with_ymd_and_hms(2030, 8, 22, 12, 0, 0)
            .unwrap()
            .timestamp_millis();
        let first = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            account_id,
            0,
            fixed(),
            chrono_tz::UTC,
            created_at,
        )
        .await
        .unwrap();
        let updated = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            account_id,
            1,
            CreditReplenishmentPlanPayload {
                mode: CreditReplenishmentMode::TopUpTo,
                interval: CreditReplenishmentInterval::Daily,
                grant_amount_micros: None,
                cap_amount_micros: None,
                target_amount_micros: Some(50),
            },
            chrono_tz::UTC,
            update_at,
        )
        .await
        .unwrap();
        assert_eq!(updated.next_scheduled_at, first.next_scheduled_at);
        assert_eq!(updated.current_version.version, 2);
        assert_eq!(
            updated.current_version.effective_from,
            Utc.with_ymd_and_hms(2030, 8, 23, 0, 0, 0)
                .unwrap()
                .timestamp_millis()
        );

        for day in 21..=22 {
            let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
                CreditReplenishmentRepository::execute_due_cycle(
                    database.runtime().as_ref(),
                    first.id,
                    update_at,
                )
                .await
                .unwrap()
            else {
                panic!("old cycle should catch up")
            };
            assert_eq!(cycle.plan_version, 1);
            assert_eq!(cycle.local_cycle_key, format!("DAILY:2030-08-{day}"));
            assert_eq!(cycle.granted_amount_picos, 10_000_000);
        }
        let future_at = updated.current_version.effective_from;
        let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
            CreditReplenishmentRepository::execute_due_cycle(
                database.runtime().as_ref(),
                first.id,
                future_at,
            )
            .await
            .unwrap()
        else {
            panic!("new plan version should apply at its future boundary")
        };
        assert_eq!(cycle.plan_version, 2);
        assert_eq!(cycle.granted_amount_picos, 30_000_000);
        assert_eq!(cycle.balance_after_picos, 50_000_000);
    }

    #[tokio::test]
    async fn sqlite_due_plan_scan_is_stable_keyset_bounded_to_one_hundred() {
        let database = TestDatabase::new_sqlite_default("r76-credit-plan-keyset.sqlite").await;
        let mut sql = String::new();
        for ordinal in 1_i64..=101 {
            let api_key_id = 10_000 + ordinal;
            let account_id = 20_000 + ordinal;
            let plan_id = 30_000 + ordinal;
            let version_id = 40_000 + ordinal;
            sql.push_str(&format!(
                "INSERT INTO api_key (
                    id, api_key_hash, key_prefix, key_last4, name, default_action,
                    is_enabled, created_at, updated_at
                 ) VALUES (
                    {api_key_id}, 'due-hash-{ordinal}', 'cyde', 'last',
                    'due-key-{ordinal}', 'ALLOW', TRUE, 1, 1
                 );
                 INSERT INTO credit_account (
                    id, api_key_id, currency, status, revision, created_at, updated_at
                 ) VALUES ({account_id}, {api_key_id}, 'CNY', 'OPEN', 0, 1, 1);
                 INSERT INTO credit_replenishment_plan (
                    id, credit_account_id, revision, enabled, next_scheduled_at,
                    created_at, updated_at
                 ) VALUES ({plan_id}, {account_id}, 1, TRUE, 100, 1, 1);
                 INSERT INTO credit_replenishment_plan_version (
                    id, plan_id, version, mode, amount_picos, cap_amount_picos,
                    interval_kind, timezone, effective_from, created_at
                 ) VALUES (
                    {version_id}, {plan_id}, 1, 'FIXED_GRANT', 1, 1,
                    'DAILY', 'UTC', 1, 1
                 );"
            ));
        }
        database.execute_unbounded_fixture_batch(sql).await;

        let started = std::time::Instant::now();
        let first =
            CreditReplenishmentRepository::list_due(database.runtime().as_ref(), 100, None, 100)
                .await
                .unwrap();
        assert_eq!(first.len(), 100);
        assert!(first.windows(2).all(|pair| pair[0].id < pair[1].id));
        eprintln!(
            "R7.6 performance: fixture=100 missed replenishment cycles scan; elapsed_ms={}; query_count={}; peak_rss_kib={}",
            started.elapsed().as_millis(),
            CREDIT_REPLENISHMENT_DUE_SCAN_QUERY_COUNT,
            crate::database::test_support::process_peak_resident_kib().unwrap_or(0),
        );
        let second = CreditReplenishmentRepository::list_due(
            database.runtime().as_ref(),
            100,
            Some(first.last().unwrap().id),
            100,
        )
        .await
        .unwrap();
        assert_eq!(second.len(), 1);
        assert!(second[0].id > first.last().unwrap().id);
        assert!(matches!(
            CreditReplenishmentRepository::list_due(database.runtime().as_ref(), 100, None, 101,)
                .await,
            Err(CreditReplenishmentRepositoryError::Validation(_))
        ));
    }

    #[tokio::test]
    #[ignore = "requires dedicated PostgreSQL 17 database; executed by Task 21"]
    async fn postgres17_replenishment_cycle_matches_sqlite_atomic_contract() {
        let database_url = std::env::var("CYDER_R76_POSTGRES_MIGRATION_TEST_URL").expect(
            "CYDER_R76_POSTGRES_MIGRATION_TEST_URL must target the dedicated PG17 test database",
        );
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_r76_migration_test",
            "postgres",
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        let created = ApiKey::create_test_aggregate(database.runtime().as_ref(), &key_payload())
            .await
            .unwrap();
        let plan = CreditReplenishmentRepository::replace(
            database.runtime().as_ref(),
            created.detail.credit_account.id,
            0,
            fixed(),
            chrono_tz::UTC,
            Utc.with_ymd_and_hms(2030, 8, 20, 12, 0, 0)
                .unwrap()
                .timestamp_millis(),
        )
        .await
        .unwrap();
        let ExecuteCreditReplenishmentCycleOutcome::Applied { cycle, .. } =
            CreditReplenishmentRepository::execute_due_cycle(
                database.runtime().as_ref(),
                plan.id,
                plan.next_scheduled_at.unwrap(),
            )
            .await
            .unwrap()
        else {
            panic!("PostgreSQL due cycle should apply")
        };
        assert_eq!(cycle.granted_amount_picos, 10_000_000);
        assert!(cycle.credit_transaction_id.is_some());
    }
}
