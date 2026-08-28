use super::*;

impl CreditReplenishmentRepository {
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
        let id_generator = std::sync::Arc::clone(database.id_generator());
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
                            id: id_generator.generate_id(),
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
}
