use super::*;

impl CreditReplenishmentRepository {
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

    pub(super) async fn execute_due_cycle_with_failpoint(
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
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    credit_plan_transaction!(connection as conn, {
                        acquire_sqlite_account_writer_for_plan!(conn, backend, plan_id);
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
                        let mut projection = decode_projection_for_cycle(
                            lock_balance_row_for_cycle!(conn, backend, initial.credit_account_id),
                        )?;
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
                                plan.revision = plan.revision.checked_add(1).ok_or(
                                    CreditReplenishmentRepositoryError::Validation(
                                        "plan revision overflow",
                                    ),
                                )?;
                                plan.enabled = false;
                                plan.next_scheduled_at = None;
                                plan.updated_at = now_ms.max(plan.updated_at);
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        credit_replenishment_plan::table
                                            .filter(credit_replenishment_plan::dsl::id.eq(plan.id)),
                                    )
                                    .set((
                                        credit_replenishment_plan::dsl::revision.eq(plan.revision),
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
                        let version = load_applicable_plan_version!(conn, plan_id, scheduled_at);
                        let boundary = boundary_for_version(&version, scheduled_at)?;
                        let calendar_next_scheduled_at = next_cycle(&boundary)?.scheduled_at_ms;
                        let next_version_effective_from = diesel_async::RunQueryDsl::first::<i64>(
                            credit_replenishment_plan_version::table
                                .filter(credit_replenishment_plan_version::dsl::plan_id.eq(plan_id))
                                .filter(
                                    credit_replenishment_plan_version::dsl::effective_from
                                        .gt(scheduled_at),
                                )
                                .order(credit_replenishment_plan_version::dsl::effective_from.asc())
                                .select(credit_replenishment_plan_version::dsl::effective_from),
                            &mut *conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| {
                            db_error("load next replenishment version boundary", source)
                        })?;
                        let next_scheduled_at = next_version_effective_from
                            .map_or(calendar_next_scheduled_at, |effective_from| {
                                effective_from.min(calendar_next_scheduled_at)
                            });
                        let next_version =
                            load_applicable_plan_version!(conn, plan_id, next_scheduled_at);
                        let _ = boundary_for_version(&next_version, next_scheduled_at)?;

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
                        if let Some(existing_cycle) = existing_cycle {
                            let existing_cycle = existing_cycle.from_db();
                            if existing_cycle.credit_account_id != account.id
                                || existing_cycle.plan_version_id != version.id
                                || existing_cycle.scheduled_at != scheduled_at
                            {
                                return Err(CreditReplenishmentRepositoryError::Integrity(
                                    "existing replenishment cycle conflicts with its schedule"
                                        .to_string(),
                                ));
                            }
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

                        let balance_before_picos = projection.available_amount_picos;
                        let (granted_amount_picos, balance_after_picos) =
                            terms_for_version(&version)?.apply_to_balance(balance_before_picos)?;
                        let cycle = CreditReplenishmentCycleRow {
                            id: id_generator.generate_id(),
                            credit_account_id: account.id,
                            plan_id,
                            plan_version_id: version.id,
                            local_cycle_key: boundary.local_cycle_key.clone(),
                            scheduled_at,
                            balance_before_picos,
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
                                id: id_generator.generate_id(),
                                credit_account_id: account.id,
                                kind: CreditTransactionKind::PeriodicGrant,
                                amount_picos: granted_amount_picos,
                                manager_operation_id: None,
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
                                credit_account_id: account.id,
                                plan_id,
                                plan_version_id: version.id,
                                plan_version_no: version.version_no,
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
}
