use super::*;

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
        after: Option<CreditReplenishmentDueCursor>,
        limit: usize,
    ) -> Result<Vec<DueCreditReplenishmentPlan>, CreditReplenishmentRepositoryError> {
        if now_ms < 0
            || after.is_some_and(|cursor| cursor.next_scheduled_at < 0 || cursor.id <= 0)
            || !(1..=100).contains(&limit)
        {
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
                        if let Some(after) = after {
                            query = query.filter(
                                credit_replenishment_plan::dsl::next_scheduled_at
                                    .gt(after.next_scheduled_at)
                                    .or(credit_replenishment_plan::dsl::next_scheduled_at
                                        .eq(after.next_scheduled_at)
                                        .and(credit_replenishment_plan::dsl::id.gt(after.id))),
                            );
                        }
                        let rows = diesel_async::RunQueryDsl::load::<CreditReplenishmentPlanRowDb>(
                            query
                                .order((
                                    credit_replenishment_plan::dsl::next_scheduled_at.asc(),
                                    credit_replenishment_plan::dsl::id.asc(),
                                ))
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
        database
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
                        let plans =
                            diesel_async::RunQueryDsl::load::<CreditReplenishmentPlanRowDb>(
                                query
                                    .order(credit_replenishment_plan::dsl::id.asc())
                                    .limit(i64::try_from(limit).map_err(|_| {
                                        CreditReplenishmentRepositoryError::Validation(
                                            "enabled plan limit is invalid",
                                        )
                                    })?)
                                    .select(CreditReplenishmentPlanRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("list enabled replenishment plans", source))?
                            .into_iter()
                            .map(|row| row.from_db())
                            .collect::<Vec<_>>();
                        if plans.is_empty() {
                            return Ok(Vec::new());
                        }
                        let plan_ids = plans.iter().map(|plan| plan.id).collect::<Vec<_>>();
                        let versions =
                            diesel_async::RunQueryDsl::load::<CreditReplenishmentPlanVersionRowDb>(
                                credit_replenishment_plan_version::table
                                    .filter(
                                        credit_replenishment_plan_version::dsl::plan_id
                                            .eq_any(&plan_ids),
                                    )
                                    .order((
                                        credit_replenishment_plan_version::dsl::plan_id.asc(),
                                        credit_replenishment_plan_version::dsl::version_no.desc(),
                                    ))
                                    .select(CreditReplenishmentPlanVersionRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("load enabled replenishment versions", source)
                            })?;
                        let mut latest_by_plan = std::collections::HashMap::new();
                        for version in versions {
                            let version = version.from_db();
                            latest_by_plan.entry(version.plan_id).or_insert(version);
                        }
                        plans
                            .into_iter()
                            .map(|plan| {
                                let version = latest_by_plan.remove(&plan.id).ok_or_else(|| {
                                    CreditReplenishmentRepositoryError::Integrity(
                                        "enabled replenishment plan has no version".to_string(),
                                    )
                                })?;
                                decode_plan(plan, version)
                            })
                            .collect()
                    })
                })
            })
            .await
    }
}
