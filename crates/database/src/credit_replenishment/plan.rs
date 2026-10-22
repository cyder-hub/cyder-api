use super::*;
use crate::operation_audit::mutation::{MutationAudit, append_mutation_audit};
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};

impl CreditReplenishmentRepository {
    #[cfg(any(test, feature = "test-support"))]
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
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    credit_plan_transaction!(connection as conn, {
                        let _account = lock_account!(conn, backend, account_id);
                        let _projection = lock_balance_row_for_cycle!(conn, backend, account_id);
                        let (existing, latest_version) = load_plan_rows!(conn, account_id);
                        let (plan, version_no, effective_from) = if let Some(mut plan) = existing {
                            if now_ms < plan.created_at {
                                return Err(CreditReplenishmentRepositoryError::Validation(
                                    "plan mutation timestamp precedes plan creation",
                                ));
                            }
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
                                latest.version_no.checked_add(1).ok_or(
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
                                id: id_generator.generate_id(),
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
                            id: id_generator.generate_id(),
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
                        .map_err(|source| db_error("insert replenishment plan version", source))?;
                        decode_plan(plan, version)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn disable(
        database: &DatabaseRuntime,
        account_id: i64,
        expected_revision: i64,
        now_ms: i64,
    ) -> Result<CreditReplenishmentPlanSnapshot, CreditReplenishmentRepositoryError> {
        Self::disable_internal(
            database,
            account_id,
            expected_revision,
            now_ms,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub(crate) async fn disable_internal(
        database: &DatabaseRuntime,
        account_id: i64,
        expected_revision: i64,
        now_ms: i64,
        audit: MutationAudit,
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
                        let user = super::user::lock_user!(conn, backend, account_id);
                        let _projection = lock_balance_row_for_cycle!(conn, backend, account_id);
                        let (plan, version) = load_plan_rows!(conn, account_id);
                        let mut plan = plan
                            .ok_or(CreditReplenishmentRepositoryError::PlanNotFound(account_id))?;
                        let version = version.ok_or_else(|| {
                            CreditReplenishmentRepositoryError::Integrity(
                                "replenishment plan is missing its version".to_string(),
                            )
                        })?;
                        if now_ms < plan.created_at {
                            return Err(CreditReplenishmentRepositoryError::Validation(
                                "plan mutation timestamp precedes plan creation",
                            ));
                        }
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
                        audit.require(
                            OperationKind::UserPlanDisable,
                            OperationTarget::UserPlan {
                                user_id: user.id,
                                id: Some(plan.id),
                            },
                            Some(plan.revision),
                        )?;
                        audit.require_summary(&AuditSummary::Plan { is_enabled: false })?;
                        let result = decode_plan(plan, version)?;
                        append_mutation_audit!(conn, audit);
                        Ok(result)
                    })
                })
            })
            .await
    }
}
