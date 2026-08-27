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
}
