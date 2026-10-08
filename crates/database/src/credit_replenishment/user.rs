//! Candidate User-owned replenishment. The registered source schema keeps its
//! existing Key-era writer until the coordinated runtime cutover.

use super::*;
use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use crate::user::{UserRepository, UserUpdateResult};
use cyder_domain::credit::{UserDueCycleDecision, user_due_cycle_decision};
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};
use cyder_domain::user::{UserMutationPlan, UserUpdateDraft};
use diesel::sql_types::{BigInt, Bool, Integer, Nullable, Text};

#[derive(QueryableByName)]
pub(super) struct UserLockRow {
    #[diesel(sql_type = BigInt)]
    pub(super) id: i64,
    #[diesel(sql_type = Bool)]
    pub(super) is_enabled: bool,
}

#[derive(QueryableByName)]
struct DuePlanRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    credit_account_id: i64,
    #[diesel(sql_type = BigInt)]
    next_scheduled_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserPlanMutation {
    pub plan: CreditReplenishmentPlanSnapshot,
    pub enable_cycle: Option<CreditReplenishmentCycleSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserReenableResult {
    pub update: UserUpdateResult,
    pub enable_cycle: Option<CreditReplenishmentCycleSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserCycleOutcome {
    Applied {
        cycle: CreditReplenishmentCycleSnapshot,
        next_scheduled_at: i64,
    },
    Advanced {
        next_scheduled_at: i64,
    },
    NotDue,
    UserDisabled,
    PlanDisabled,
    AccountClosed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CycleWrite {
    New(CreditReplenishmentCycleSnapshot),
    Existing,
    ZeroTopUp,
}

macro_rules! lock_user {
    ($conn:ident, $backend:expr, $account_id:expr) => {{
        let sql = if $backend == DatabaseBackendKind::Postgres {
            "SELECT u.id,u.is_enabled FROM users u JOIN credit_account a ON a.user_id=u.id WHERE a.id=$1 FOR UPDATE OF u"
        } else {
            "SELECT u.id,u.is_enabled FROM users u JOIN credit_account a ON a.user_id=u.id WHERE a.id=$1"
        };
        diesel_async::RunQueryDsl::get_result::<$crate::credit_replenishment::user::UserLockRow>(
            diesel::sql_query(sql).bind::<diesel::sql_types::BigInt, _>($account_id),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("lock User for replenishment", source))?
        .ok_or_else(|| CreditReplenishmentRepositoryError::Integrity(
            "Credit Account has no User owner".to_owned(),
        ))?
    }};
}

pub(super) use lock_user;

macro_rules! write_cycle {
    ($conn:ident, $generator:expr, $account_id:expr, $plan_id:expr,
     $version:expr, $projection:ident, $boundary:expr, $reason:expr, $now_ms:expr) => {{
        let version: &CreditReplenishmentPlanVersionSnapshot = $version;
        let boundary: &cyder_domain::credit::CreditCycleBoundary = $boundary;
        let existing = diesel_async::RunQueryDsl::first::<CreditReplenishmentCycleRowDb>(
            credit_replenishment_cycle::table
                .filter(credit_replenishment_cycle::dsl::plan_id.eq($plan_id))
                .filter(credit_replenishment_cycle::dsl::local_cycle_key.eq(&boundary.local_cycle_key))
                .select(CreditReplenishmentCycleRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("find User replenishment cycle", source))?;
        if existing.is_some() {
            CycleWrite::Existing
        } else {
            let before = $projection.available_amount_picos;
            let (grant, after) = terms_for_version(version)?.apply_to_balance(before)?;
            if grant == 0 && version.mode == CreditReplenishmentMode::TopUpTo {
                CycleWrite::ZeroTopUp
            } else {
                let cycle_id = $generator.generate_id();
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query("INSERT INTO credit_replenishment_cycle(id,credit_account_id,plan_id,plan_version_id,local_cycle_key,scheduled_at,balance_before_picos,granted_amount_picos,created_at,execution_reason,executed_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)")
                        .bind::<BigInt,_>(cycle_id)
                        .bind::<BigInt,_>($account_id)
                        .bind::<BigInt,_>($plan_id)
                        .bind::<BigInt,_>(version.id)
                        .bind::<Text,_>(&boundary.local_cycle_key)
                        .bind::<BigInt,_>(boundary.scheduled_at_ms)
                        .bind::<BigInt,_>(before)
                        .bind::<BigInt,_>(grant)
                        .bind::<BigInt,_>($now_ms)
                        .bind::<Text,_>($reason)
                        .bind::<BigInt,_>($now_ms),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("insert User replenishment cycle", source))?;
                let transaction_id = if grant > 0 {
                    let transaction_id = $generator.generate_id();
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,replenishment_cycle_id,created_at) VALUES($1,$2,'PERIODIC_GRANT',$3,$4,$5)")
                            .bind::<BigInt,_>(transaction_id)
                            .bind::<BigInt,_>($account_id)
                            .bind::<BigInt,_>(grant)
                            .bind::<BigInt,_>(cycle_id)
                            .bind::<BigInt,_>($now_ms),
                        &mut *$conn,
                    )
                    .await
                    .map_err(|source| db_error("insert User replenishment grant", source))?;
                    let revision = $projection.revision.checked_add(1).ok_or(
                        CreditReplenishmentRepositoryError::Validation("balance revision overflow"),
                    )?;
                    let affected = diesel_async::RunQueryDsl::execute(
                        diesel::update(credit_balance_projection::table.filter(
                            credit_balance_projection::dsl::credit_account_id.eq($account_id),
                        ))
                        .set((
                            credit_balance_projection::dsl::revision.eq(revision),
                            credit_balance_projection::dsl::available_amount_picos.eq(after),
                            credit_balance_projection::dsl::updated_at.eq($now_ms.max($projection.updated_at)),
                        )),
                        &mut *$conn,
                    )
                    .await
                    .map_err(|source| db_error("apply User replenishment grant", source))?;
                    if affected != 1 {
                        return Err(CreditReplenishmentRepositoryError::Integrity(
                            "User replenishment balance update affected no row".to_owned(),
                        ));
                    }
                    $projection.revision = revision;
                    $projection.available_amount_picos = after;
                    $projection.updated_at = $now_ms.max($projection.updated_at);
                    Some(transaction_id)
                } else {
                    None
                };
                CycleWrite::New(CreditReplenishmentCycleSnapshot {
                    id: cycle_id,
                    credit_account_id: $account_id,
                    plan_id: $plan_id,
                    plan_version_id: version.id,
                    plan_version_no: version.version_no,
                    timezone: version.timezone.clone(),
                    local_cycle_key: boundary.local_cycle_key.clone(),
                    scheduled_at: boundary.scheduled_at_ms,
                    balance_before_picos: before,
                    balance_after_picos: after,
                    granted_amount_picos: grant,
                    credit_transaction_id: transaction_id,
                    projection_revision: $projection.revision,
                    created_at: $now_ms,
                })
            }
        }
    }};
}

fn current_boundary(
    version: &CreditReplenishmentPlanVersionSnapshot,
    now_ms: i64,
) -> Result<cyder_domain::credit::CreditCycleBoundary, CreditReplenishmentRepositoryError> {
    let timezone = version.timezone.parse::<Tz>().map_err(|_| {
        CreditReplenishmentRepositoryError::Integrity("invalid User plan timezone".to_owned())
    })?;
    let instant = Utc.timestamp_millis_opt(now_ms).single().ok_or(
        CreditReplenishmentRepositoryError::Validation("User plan timestamp is invalid"),
    )?;
    Ok(cycle_containing(version.interval, timezone, instant)?)
}

pub struct UserCreditReplenishmentRepository;

impl UserCreditReplenishmentRepository {
    /// A real disabled-to-enabled CAS and its optional current-cycle top-up
    /// share the account lock and one transaction. Other edits use the User
    /// aggregate's ordinary CAS and never create an enable event.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_user(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now_ms: i64,
        draft: UserUpdateDraft,
    ) -> Result<UserReenableResult, CreditReplenishmentRepositoryError> {
        Self::update_user_internal(
            database,
            user_id,
            expected_revision,
            now_ms,
            draft,
            false,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    /// The login schema revokes sessions with the policy write when a User is disabled.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_user_authenticated(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now_ms: i64,
        draft: UserUpdateDraft,
    ) -> Result<UserReenableResult, CreditReplenishmentRepositoryError> {
        Self::update_user_internal(
            database,
            user_id,
            expected_revision,
            now_ms,
            draft,
            true,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn update_user_authenticated_audited(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now_ms: i64,
        draft: UserUpdateDraft,
        audit: DatabaseMutationAudit,
    ) -> Result<UserReenableResult, CreditReplenishmentRepositoryError> {
        Self::update_user_internal(
            database,
            user_id,
            expected_revision,
            now_ms,
            draft,
            true,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn update_user_internal(
        database: &DatabaseRuntime,
        user_id: i64,
        expected_revision: i64,
        now_ms: i64,
        draft: UserUpdateDraft,
        auth_revocation: bool,
        audit: MutationAudit,
    ) -> Result<UserReenableResult, CreditReplenishmentRepositoryError> {
        let account = UserRepository::get(database, user_id).await?;
        let plan = account
            .user
            .plan_update(expected_revision, now_ms, draft.clone())
            .map_err(crate::user::UserRepositoryError::InvalidUser)?;
        if auth_revocation && account.user.is_enabled() && !draft.is_enabled {
            let update = UserRepository::update_internal(
                database,
                user_id,
                expected_revision,
                now_ms,
                draft,
                true,
                audit,
            )
            .await?;
            return Ok(UserReenableResult {
                update,
                enable_cycle: None,
            });
        }
        let UserMutationPlan::Update {
            next,
            reenabled: true,
            ..
        } = plan
        else {
            let update = UserRepository::update_internal(
                database,
                user_id,
                expected_revision,
                now_ms,
                draft,
                auth_revocation,
                audit,
            )
            .await?;
            return Ok(UserReenableResult {
                update,
                enable_cycle: None,
            });
        };
        let account_id = account.account_id;
        let backend = database.backend();
        let generator = std::sync::Arc::clone(database.id_generator());
        let state = next.state();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                credit_plan_transaction!(connection as conn, {
                    let locked_account = lock_account_row_for_cycle!(conn,backend,account_id);
                    let mut projection = decode_projection_for_cycle(
                        lock_balance_row_for_cycle!(conn,backend,account_id)
                    )?;
                    let user = lock_user!(conn,backend,account_id);
                    if user.id != user_id || user.is_enabled {
                        return Err(CreditReplenishmentRepositoryError::RevisionConflict {
                            expected:expected_revision,actual:expected_revision,
                        });
                    }
                    let affected = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE users SET nickname=$1,is_enabled=TRUE,rate_limit_rpm=$2,max_concurrent_requests=$3,revision=$4,updated_at=$5 WHERE id=$6 AND revision=$7 AND is_enabled=FALSE")
                            .bind::<Text,_>(&state.nickname)
                            .bind::<Nullable<Integer>,_>(state.rate_limit_rpm)
                            .bind::<Nullable<Integer>,_>(state.max_concurrent_requests)
                            .bind::<BigInt,_>(state.revision)
                            .bind::<BigInt,_>(state.updated_at)
                            .bind::<BigInt,_>(user_id)
                            .bind::<BigInt,_>(expected_revision),
                        &mut *conn,
                    ).await.map_err(|source| db_error("reenable User and plan",source))?;
                    if affected != 1 {
                        return Err(CreditReplenishmentRepositoryError::RevisionConflict {
                            expected:expected_revision,actual:expected_revision,
                        });
                    }
                    let mut enable_cycle = None;
                    if locked_account.status == "OPEN" {
                        let (plan,_) = load_plan_rows!(conn,account_id);
                        if let Some(plan) = plan.filter(|plan| plan.enabled) {
                            let version = load_applicable_plan_version!(conn,plan.id,now_ms);
                            let boundary = current_boundary(&version,now_ms)?;
                            if version.mode == CreditReplenishmentMode::TopUpTo {
                                if let CycleWrite::New(cycle) = write_cycle!(
                                    conn,generator,account_id,plan.id,&version,projection,&boundary,
                                    "USER_ENABLED",now_ms
                                ) {
                                    enable_cycle = Some(cycle);
                                }
                            }
                            let next_scheduled_at = if plan.next_scheduled_at.is_some_and(|at| at <= now_ms) {
                                next_cycle(&boundary)?.scheduled_at_ms
                            } else {
                                plan.next_scheduled_at.ok_or_else(|| CreditReplenishmentRepositoryError::Integrity(
                                    "enabled User plan has no schedule".to_owned()
                                ))?
                            };
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(credit_replenishment_plan::table
                                    .filter(credit_replenishment_plan::dsl::id.eq(plan.id)))
                                    .set((
                                        credit_replenishment_plan::dsl::next_scheduled_at.eq(Some(next_scheduled_at)),
                                        credit_replenishment_plan::dsl::updated_at.eq(now_ms.max(plan.updated_at)),
                                    )),&mut *conn,
                            ).await.map_err(|source| db_error("advance User plan after reenable",source))?;
                        }
                    }
                    audit.require(OperationKind::UserUpdate, OperationTarget::User { id: state.id }, Some(state.revision))?;
                    audit.require_summary(&AuditSummary::User {
                        is_enabled: Some(true), role: None,
                        limits_changed: account.user.state().rate_limit_rpm != state.rate_limit_rpm || account.user.state().max_concurrent_requests != state.max_concurrent_requests,
                        credential_revision: None,
                    })?;
                    append_mutation_audit!(conn, audit);
                    Ok(UserReenableResult {
                        update:UserUpdateResult {user:next,reenabled:true},enable_cycle,
                    })
                })
            })
        }).await
    }

    pub async fn load_by_account(
        database: &DatabaseRuntime,
        account_id: i64,
    ) -> Result<Option<CreditReplenishmentPlanSnapshot>, CreditReplenishmentRepositoryError> {
        CreditReplenishmentRepository::load_by_account(database, account_id).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn disable(
        database: &DatabaseRuntime,
        account_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<CreditReplenishmentPlanSnapshot, CreditReplenishmentRepositoryError> {
        CreditReplenishmentRepository::disable(database, account_id, expected_revision, now_ms)
            .await
    }

    pub async fn disable_audited(
        database: &DatabaseRuntime,
        account_id: i64,
        expected_revision: i64,
        now_ms: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<CreditReplenishmentPlanSnapshot, CreditReplenishmentRepositoryError> {
        CreditReplenishmentRepository::disable_internal(
            database,
            account_id,
            expected_revision,
            now_ms,
            MutationAudit::Required(audit),
        )
        .await
    }

    pub async fn execute_due(
        database: &DatabaseRuntime,
        plan_id: i64,
        now_ms: i64,
        startup_recovery: bool,
    ) -> Result<UserCycleOutcome, CreditReplenishmentRepositoryError> {
        if plan_id <= 0 || now_ms < 0 {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "invalid User cycle identity or timestamp",
            ));
        }
        let backend = database.backend();
        let generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    credit_plan_transaction!(connection as conn, {
                        acquire_sqlite_account_writer_for_plan!(conn, backend, plan_id);
                        let initial =
                            diesel_async::RunQueryDsl::first::<CreditReplenishmentPlanRowDb>(
                                credit_replenishment_plan::table
                                    .filter(credit_replenishment_plan::dsl::id.eq(plan_id))
                                    .select(CreditReplenishmentPlanRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("load User plan for execution", source))?
                            .map(|row| row.from_db())
                            .ok_or(CreditReplenishmentRepositoryError::PlanIdNotFound(plan_id))?;
                        let account =
                            lock_account_row_for_cycle!(conn, backend, initial.credit_account_id);
                        let mut projection = decode_projection_for_cycle(
                            lock_balance_row_for_cycle!(conn, backend, initial.credit_account_id),
                        )?;
                        let user = lock_user!(conn, backend, initial.credit_account_id);
                        let plan = lock_plan_row_for_cycle!(conn, backend, plan_id);
                        if account.id != plan.credit_account_id {
                            return Err(CreditReplenishmentRepositoryError::Integrity(
                                "User plan account changed".to_owned(),
                            ));
                        }
                        if now_ms < account.created_at || now_ms < plan.created_at {
                            return Err(CreditReplenishmentRepositoryError::Validation(
                                "User cycle predates its plan",
                            ));
                        }
                        if account.status != "OPEN" {
                            return Ok(UserCycleOutcome::AccountClosed);
                        }
                        if !user.is_enabled {
                            return Ok(UserCycleOutcome::UserDisabled);
                        }
                        if !plan.enabled {
                            return Ok(UserCycleOutcome::PlanDisabled);
                        }
                        let scheduled_at = plan.next_scheduled_at.ok_or_else(|| {
                            CreditReplenishmentRepositoryError::Integrity(
                                "enabled User plan has no schedule".to_owned(),
                            )
                        })?;
                        if scheduled_at > now_ms {
                            return Ok(UserCycleOutcome::NotDue);
                        }
                        let version = load_applicable_plan_version!(conn, plan_id, now_ms);
                        let boundary = current_boundary(&version, now_ms)?;
                        let mut next_scheduled_at = next_cycle(&boundary)?.scheduled_at_ms;
                        let next_version_effective = diesel_async::RunQueryDsl::first::<i64>(
                            credit_replenishment_plan_version::table
                                .filter(credit_replenishment_plan_version::dsl::plan_id.eq(plan_id))
                                .filter(
                                    credit_replenishment_plan_version::dsl::effective_from
                                        .gt(now_ms),
                                )
                                .order(credit_replenishment_plan_version::dsl::effective_from.asc())
                                .select(credit_replenishment_plan_version::dsl::effective_from),
                            &mut *conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load next User plan version", source))?;
                        if let Some(effective_at) = next_version_effective {
                            next_scheduled_at = next_scheduled_at.min(effective_at);
                        }
                        let write = if user_due_cycle_decision(
                            version.mode,
                            scheduled_at,
                            &boundary,
                            startup_recovery,
                        ) == UserDueCycleDecision::SkipToNext
                        {
                            None
                        } else {
                            if version.mode == CreditReplenishmentMode::FixedGrant
                                && scheduled_at != boundary.scheduled_at_ms
                            {
                                return Err(CreditReplenishmentRepositoryError::Integrity(
                                    "fixed User plan due time is not current calendar boundary"
                                        .to_owned(),
                                ));
                            }
                            if version.mode == CreditReplenishmentMode::TopUpTo
                                && scheduled_at != boundary.scheduled_at_ms
                            {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        credit_replenishment_plan::table
                                            .filter(credit_replenishment_plan::dsl::id.eq(plan_id)),
                                    )
                                    .set(
                                        credit_replenishment_plan::dsl::next_scheduled_at
                                            .eq(Some(boundary.scheduled_at_ms)),
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("align User top-up current cycle", source)
                                })?;
                            }
                            Some(write_cycle!(
                                conn,
                                generator,
                                account.id,
                                plan_id,
                                &version,
                                projection,
                                &boundary,
                                "SCHEDULED",
                                now_ms
                            ))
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
                        .map_err(|source| db_error("advance User plan schedule", source))?;
                        if affected != 1 {
                            return Err(CreditReplenishmentRepositoryError::Integrity(
                                "User plan advance affected no row".to_owned(),
                            ));
                        }
                        match write {
                            Some(CycleWrite::New(cycle)) => Ok(UserCycleOutcome::Applied {
                                cycle,
                                next_scheduled_at,
                            }),
                            None | Some(CycleWrite::Existing) | Some(CycleWrite::ZeroTopUp) => {
                                Ok(UserCycleOutcome::Advanced { next_scheduled_at })
                            }
                        }
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn replace(
        database: &DatabaseRuntime,
        account_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
        timezone: Tz,
        now_ms: i64,
    ) -> Result<UserPlanMutation, CreditReplenishmentRepositoryError> {
        Self::replace_internal(
            database,
            account_id,
            expected_revision,
            payload,
            timezone,
            now_ms,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn replace_audited(
        database: &DatabaseRuntime,
        account_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
        timezone: Tz,
        now_ms: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<UserPlanMutation, CreditReplenishmentRepositoryError> {
        Self::replace_internal(
            database,
            account_id,
            expected_revision,
            payload,
            timezone,
            now_ms,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn replace_internal(
        database: &DatabaseRuntime,
        account_id: i64,
        expected_revision: i64,
        payload: CreditReplenishmentPlanPayload,
        timezone: Tz,
        now_ms: i64,
        audit: MutationAudit,
    ) -> Result<UserPlanMutation, CreditReplenishmentRepositoryError> {
        if account_id <= 0 || expected_revision < 0 {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "invalid User plan identity or revision",
            ));
        }
        let validated = payload.validate_at(now_ms, timezone)?;
        let backend = database.backend();
        let generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    credit_plan_transaction!(connection as conn, {
                        let account = lock_account!(conn, backend, account_id);
                        if now_ms < account.created_at {
                            return Err(CreditReplenishmentRepositoryError::Validation(
                                "User plan precedes account creation",
                            ));
                        }
                        let user = lock_user!(conn, backend, account_id);
                        let mut projection = decode_projection_for_cycle(
                            lock_balance_row_for_cycle!(conn, backend, account_id),
                        )?;
                        let (existing, latest) = load_plan_rows!(conn, account_id);
                        let (plan, version_no, effective_from, enabled_transition) =
                            if let Some(mut plan) = existing {
                                if plan.revision != expected_revision {
                                    return Err(
                                        CreditReplenishmentRepositoryError::RevisionConflict {
                                            expected: expected_revision,
                                            actual: plan.revision,
                                        },
                                    );
                                }
                                if now_ms < plan.created_at || now_ms < plan.updated_at {
                                    return Err(CreditReplenishmentRepositoryError::Validation(
                                        "User plan mutation timestamp is stale",
                                    ));
                                }
                                let was_enabled = plan.enabled;
                                let latest = latest.ok_or_else(|| {
                                    CreditReplenishmentRepositoryError::Integrity(
                                        "User plan has no version".to_owned(),
                                    )
                                })?;
                                let version_no = latest.version_no.checked_add(1).ok_or(
                                    CreditReplenishmentRepositoryError::Validation(
                                        "User plan version overflow",
                                    ),
                                )?;
                                plan.revision = plan.revision.checked_add(1).ok_or(
                                    CreditReplenishmentRepositoryError::Validation(
                                        "User plan revision overflow",
                                    ),
                                )?;
                                let preserve_due = was_enabled
                                    && plan.next_scheduled_at.is_some_and(|at| at <= now_ms);
                                plan.enabled = true;
                                plan.next_scheduled_at = Some(if preserve_due {
                                    plan.next_scheduled_at.unwrap()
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
                                .map_err(|source| {
                                    db_error("update User replenishment plan", source)
                                })?;
                                if affected != 1 {
                                    return Err(
                                        CreditReplenishmentRepositoryError::RevisionConflict {
                                            expected: expected_revision,
                                            actual: expected_revision,
                                        },
                                    );
                                }
                                (
                                    plan,
                                    version_no,
                                    if was_enabled {
                                        validated.next_scheduled_at
                                    } else {
                                        now_ms
                                    },
                                    !was_enabled,
                                )
                            } else {
                                if expected_revision != 0 {
                                    return Err(
                                        CreditReplenishmentRepositoryError::RevisionConflict {
                                            expected: expected_revision,
                                            actual: 0,
                                        },
                                    );
                                }
                                let plan = CreditReplenishmentPlanRow {
                                    id: match &audit {
                                        MutationAudit::Required(audit) => {
                                            match audit.operation().target() {
                                                OperationTarget::UserPlan { id, .. } => *id,
                                                _ => {
                                                    return Err(PersistenceError::ParamInvalid(
                                                        None,
                                                    )
                                                    .into());
                                                }
                                            }
                                        }
                                        #[cfg(any(test, feature = "test-support"))]
                                        MutationAudit::HistoricalFixture => generator.generate_id(),
                                    },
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
                                .map_err(|source| {
                                    db_error("create User replenishment plan", source)
                                })?;
                                (plan, 1, now_ms, true)
                            };
                        let version = CreditReplenishmentPlanVersionRow {
                            id: generator.generate_id(),
                            plan_id: plan.id,
                            version_no,
                            schema_version: validated.schema_version as i16,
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
                        .map_err(|source| db_error("append User replenishment version", source))?;
                        let mut enable_cycle = None;
                        if enabled_transition
                            && user.is_enabled
                            && version.mode == CreditReplenishmentMode::TopUpTo
                        {
                            let decoded = decode_version(version.clone())?;
                            let boundary = current_boundary(&decoded, now_ms)?;
                            if let CycleWrite::New(cycle) = write_cycle!(
                                conn,
                                generator,
                                account_id,
                                plan.id,
                                &decoded,
                                projection,
                                &boundary,
                                "PLAN_ENABLED",
                                now_ms
                            ) {
                                enable_cycle = Some(cycle);
                            }
                        }
                        audit.require(
                            OperationKind::UserPlanReplace,
                            OperationTarget::UserPlan {
                                user_id: user.id,
                                id: plan.id,
                            },
                            Some(plan.revision),
                        )?;
                        audit.require_summary(&AuditSummary::Plan {
                            is_enabled: plan.enabled,
                        })?;
                        let result = UserPlanMutation {
                            plan: decode_plan(plan, version)?,
                            enable_cycle,
                        };
                        append_mutation_audit!(conn, audit);
                        Ok(result)
                    })
                })
            })
            .await
    }

    /// A keyset scan excludes disabled Users in SQL, so an old due row cannot
    /// repeatedly occupy a bounded page and starve eligible plans.
    pub async fn list_due(
        database: &DatabaseRuntime,
        now_ms: i64,
        after: Option<CreditReplenishmentDueCursor>,
        limit: usize,
    ) -> Result<Vec<DueCreditReplenishmentPlan>, CreditReplenishmentRepositoryError> {
        if now_ms < 0
            || !(1..=100).contains(&limit)
            || after.is_some_and(|value| value.next_scheduled_at < 0 || value.id <= 0)
        {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "invalid User due page",
            ));
        }
        let after_at = after.map_or(-1, |value| value.next_scheduled_at);
        let after_id = after.map_or(-1, |value| value.id);
        database.run_domain_error(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    let rows = diesel_async::RunQueryDsl::load::<DuePlanRow>(
                        diesel::sql_query("SELECT p.id,p.credit_account_id,p.next_scheduled_at FROM credit_replenishment_plan p JOIN credit_account a ON a.id=p.credit_account_id JOIN users u ON u.id=a.user_id WHERE p.enabled=TRUE AND u.is_enabled=TRUE AND a.status='OPEN' AND p.next_scheduled_at<=$1 AND (p.next_scheduled_at>$2 OR (p.next_scheduled_at=$2 AND p.id>$3)) ORDER BY p.next_scheduled_at,p.id LIMIT $4")
                            .bind::<BigInt,_>(now_ms)
                            .bind::<BigInt,_>(after_at)
                            .bind::<BigInt,_>(after_id)
                            .bind::<BigInt,_>(limit as i64),
                        &mut **conn,
                    ).await.map_err(|source| db_error("list User due plans",source))?;
                    Ok(rows.into_iter().map(|row| DueCreditReplenishmentPlan {
                        id:row.id,credit_account_id:row.credit_account_id,
                        next_scheduled_at:row.next_scheduled_at,
                    }).collect())
                })
            })
        }).await
    }

    pub async fn list_enabled(
        database: &DatabaseRuntime,
        after_plan_id: Option<i64>,
        limit: usize,
    ) -> Result<Vec<DueCreditReplenishmentPlan>, CreditReplenishmentRepositoryError> {
        if after_plan_id.is_some_and(|id| id <= 0) || !(1..=100).contains(&limit) {
            return Err(CreditReplenishmentRepositoryError::Validation(
                "invalid User enabled page",
            ));
        }
        let after_id = after_plan_id.unwrap_or(0);
        database.run_domain_error(DatabaseWorkload::Background, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    let rows = diesel_async::RunQueryDsl::load::<DuePlanRow>(
                        diesel::sql_query("SELECT p.id,p.credit_account_id,p.next_scheduled_at FROM credit_replenishment_plan p JOIN credit_account a ON a.id=p.credit_account_id JOIN users u ON u.id=a.user_id WHERE p.enabled=TRUE AND u.is_enabled=TRUE AND a.status='OPEN' AND p.id>$1 ORDER BY p.id LIMIT $2")
                            .bind::<BigInt,_>(after_id)
                            .bind::<BigInt,_>(limit as i64),
                        &mut **conn,
                    ).await.map_err(|source| db_error("list User enabled plans",source))?;
                    Ok(rows.into_iter().map(|row| DueCreditReplenishmentPlan {
                        id:row.id,credit_account_id:row.credit_account_id,
                        next_scheduled_at:row.next_scheduled_at,
                    }).collect())
                })
            })
        }).await
    }
}
