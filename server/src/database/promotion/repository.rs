use chrono::Utc;

use super::*;
use crate::database::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};

pub(super) fn db_error(
    operation: &'static str,
    source: diesel::result::Error,
) -> PromotionRepositoryError {
    PromotionRepositoryError::Database { operation, source }
}

fn next_revision(revision: i64) -> Result<i64, PromotionRepositoryError> {
    revision
        .checked_add(1)
        .ok_or(PromotionRepositoryError::StateConflict {
            operation: "increment revision",
            reason: "revision exhausted",
        })
}

fn current_time_ms() -> i64 {
    Utc::now().timestamp_millis().max(0)
}

macro_rules! load_promotion {
    ($conn:expr, $promotion_id:expr) => {{
        diesel_async::RunQueryDsl::first::<PromotionRowDb>(
            promotion::table
                .filter(promotion::dsl::id.eq($promotion_id))
                .select(PromotionRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load Promotion", source))?
        .map(|row| decode_row(row.from_db()))
        .transpose()?
        .ok_or(PromotionRepositoryError::NotFound(
            PromotionMissingTarget::Promotion($promotion_id),
        ))?
    }};
}

// SQLite begins ordinary Diesel transactions in deferred mode. A zero-row write
// acquires its database write reservation before we read the Promotion target,
// avoiding a read-then-write BUSY_SNAPSHOT race. PostgreSQL locks no row here;
// its first real row lock remains the target owner below.
macro_rules! serialize_sqlite_write {
    ($conn:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::update(promotion::table.filter(promotion::dsl::id.eq(0_i64)))
                .set(promotion::dsl::id.eq(0_i64)),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("serialize Promotion write transaction", source))?;
    }};
}

macro_rules! lock_target {
    ($conn:expr, $target:expr) => {{
        let affected = match $target {
            PromotionTarget::Provider { provider_id } => diesel_async::RunQueryDsl::execute(
                diesel::update(
                    provider::table
                        .filter(provider::dsl::id.eq(provider_id))
                        .filter(provider::dsl::deleted_at.is_null()),
                )
                .set(provider::dsl::id.eq(provider_id)),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("lock Promotion Provider target", source))?,
            PromotionTarget::Model { model_id } => {
                let provider_id = diesel_async::RunQueryDsl::first::<i64>(
                    model::table
                        .filter(model::dsl::id.eq(model_id))
                        .filter(model::dsl::deleted_at.is_null())
                        .select(model::dsl::provider_id),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("load Promotion Model target owner", source))?
                .ok_or(PromotionRepositoryError::NotFound(
                    PromotionMissingTarget::Model(model_id),
                ))?;
                let provider_affected = diesel_async::RunQueryDsl::execute(
                    diesel::update(
                        provider::table
                            .filter(provider::dsl::id.eq(provider_id))
                            .filter(provider::dsl::deleted_at.is_null()),
                    )
                    .set(provider::dsl::id.eq(provider_id)),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("lock Promotion Model Provider owner", source))?;
                if provider_affected != 1 {
                    return Err(PromotionRepositoryError::NotFound(
                        PromotionMissingTarget::Model(model_id),
                    ));
                }
                diesel_async::RunQueryDsl::execute(
                    diesel::update(
                        model::table
                            .filter(model::dsl::id.eq(model_id))
                            .filter(model::dsl::provider_id.eq(provider_id))
                            .filter(model::dsl::deleted_at.is_null()),
                    )
                    .set(model::dsl::id.eq(model_id)),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("lock Promotion Model target", source))?
            }
        };
        if affected != 1 {
            return Err(PromotionRepositoryError::NotFound(match $target {
                PromotionTarget::Provider { provider_id } => {
                    PromotionMissingTarget::Provider(provider_id)
                }
                PromotionTarget::Model { model_id } => PromotionMissingTarget::Model(model_id),
            }));
        }
    }};
}

macro_rules! ensure_no_overlap {
    ($conn:expr, $target:expr, $starts_at:expr, $ends_at:expr, $exclude_id:expr) => {{
        let mut query = promotion::table
            .filter(promotion::dsl::cancelled_at.is_null())
            .filter(promotion::dsl::id.ne($exclude_id))
            .into_boxed();
        query = match $target {
            PromotionTarget::Provider { provider_id } => query
                .filter(promotion::dsl::scope.eq("PROVIDER"))
                .filter(promotion::dsl::provider_id.eq(provider_id)),
            PromotionTarget::Model { model_id } => query
                .filter(promotion::dsl::scope.eq("MODEL"))
                .filter(promotion::dsl::model_id.eq(model_id)),
        };
        if let Some(ends_at) = $ends_at {
            query = query.filter(promotion::dsl::starts_at.lt(ends_at));
        }
        query = query.filter(
            promotion::dsl::ends_at
                .is_null()
                .or(promotion::dsl::ends_at.gt($starts_at)),
        );
        let overlap = diesel_async::RunQueryDsl::get_result::<i64>(query.count(), &mut *$conn)
            .await
            .map_err(|source| db_error("check Promotion overlap", source))?;
        if overlap != 0 {
            return Err(PromotionRepositoryError::TimelineConflict { target: $target });
        }
    }};
}

impl PromotionRepository {
    pub async fn create(
        database: &DatabaseRuntime,
        input: CreatePromotionInput,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        Self::create_with_time(database, input, None).await
    }

    #[cfg(test)]
    pub(crate) async fn create_at(
        database: &DatabaseRuntime,
        input: CreatePromotionInput,
        now: i64,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        Self::create_with_time(database, input, Some(now)).await
    }

    async fn create_with_time(
        database: &DatabaseRuntime,
        input: CreatePromotionInput,
        forced_now: Option<i64>,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            serialize_sqlite_write!(conn);
                            let now = forced_now.unwrap_or_else(current_time_ms);
                            let starts_at = input.starts_at.unwrap_or(now);
                            if input.starts_at.is_some() && starts_at < now {
                                return Err(PromotionRepositoryError::BackdatedStart);
                            }
                            validate_interval(
                                input.promotion_id,
                                input.target,
                                input.multiplier,
                                starts_at,
                                input.ends_at,
                            )?;
                            lock_target!(conn, input.target);
                            ensure_no_overlap!(
                                conn,
                                input.target,
                                starts_at,
                                input.ends_at,
                                input.promotion_id
                            );
                            let (scope, provider_id, model_id) = target_columns(input.target);
                            let row = PromotionRow {
                                id: input.promotion_id,
                                name: input.metadata.name().to_string(),
                                description: input.metadata.description().map(str::to_string),
                                scope: scope.to_string(),
                                provider_id,
                                model_id,
                                multiplier_ppm: input.multiplier.ppm(),
                                starts_at,
                                ends_at: input.ends_at,
                                revision: 0,
                                cancelled_at: None,
                                terminated_at: None,
                                created_at: now,
                                updated_at: now,
                            };
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(promotion::table)
                                    .values(PromotionRowDb::to_db(&row)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert Promotion", source))?;
                            if affected != 1 {
                                return Err(PromotionRepositoryError::StateConflict {
                                    operation: "create",
                                    reason: "insert did not affect one row",
                                });
                            }
                            Ok(PromotionWriteReceipt {
                                promotion_id: input.promotion_id,
                                target: input.target,
                                revision: 0,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn update(
        database: &DatabaseRuntime,
        input: UpdatePromotionInput,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        Self::update_with_time(database, input, None).await
    }

    #[cfg(test)]
    pub(crate) async fn update_at(
        database: &DatabaseRuntime,
        input: UpdatePromotionInput,
        now: i64,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        Self::update_with_time(database, input, Some(now)).await
    }

    async fn update_with_time(
        database: &DatabaseRuntime,
        input: UpdatePromotionInput,
        forced_now: Option<i64>,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            serialize_sqlite_write!(conn);
                            let initial = load_promotion!(conn, input.promotion_id);
                            lock_target!(conn, initial.target);
                            let current = load_promotion!(conn, input.promotion_id);
                            if current.revision != input.expected_revision {
                                return Err(PromotionRepositoryError::RevisionConflict {
                                    promotion_id: input.promotion_id,
                                    expected: input.expected_revision,
                                });
                            }
                            let now = forced_now.unwrap_or_else(current_time_ms);
                            if current.phase_at(now)? != PromotionPhase::Future {
                                return Err(PromotionRepositoryError::StateConflict {
                                    operation: "update",
                                    reason: "only future Promotions can be updated",
                                });
                            }
                            if input.starts_at < now {
                                return Err(PromotionRepositoryError::BackdatedStart);
                            }
                            validate_interval(
                                input.promotion_id,
                                current.target,
                                input.multiplier,
                                input.starts_at,
                                input.ends_at,
                            )?;
                            ensure_no_overlap!(
                                conn,
                                current.target,
                                input.starts_at,
                                input.ends_at,
                                input.promotion_id
                            );
                            let revision = next_revision(current.revision)?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    promotion::table
                                        .filter(promotion::dsl::id.eq(input.promotion_id))
                                        .filter(
                                            promotion::dsl::revision.eq(input.expected_revision),
                                        ),
                                )
                                .set((
                                    promotion::dsl::name.eq(input.metadata.name()),
                                    promotion::dsl::description.eq(input.metadata.description()),
                                    promotion::dsl::multiplier_ppm.eq(input.multiplier.ppm()),
                                    promotion::dsl::starts_at.eq(input.starts_at),
                                    promotion::dsl::ends_at.eq(input.ends_at),
                                    promotion::dsl::revision.eq(revision),
                                    promotion::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("update Promotion", source))?;
                            if affected != 1 {
                                return Err(PromotionRepositoryError::RevisionConflict {
                                    promotion_id: input.promotion_id,
                                    expected: input.expected_revision,
                                });
                            }
                            Ok(PromotionWriteReceipt {
                                promotion_id: input.promotion_id,
                                target: current.target,
                                revision,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn cancel(
        database: &DatabaseRuntime,
        input: PromotionLifecycleInput,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        Self::cancel_with_time(database, input, None).await
    }

    #[cfg(test)]
    pub(crate) async fn cancel_at(
        database: &DatabaseRuntime,
        input: PromotionLifecycleInput,
        now: i64,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        Self::cancel_with_time(database, input, Some(now)).await
    }

    async fn cancel_with_time(
        database: &DatabaseRuntime,
        input: PromotionLifecycleInput,
        forced_now: Option<i64>,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        Self::set_terminal(database, input, forced_now, false).await
    }

    pub async fn terminate(
        database: &DatabaseRuntime,
        input: PromotionLifecycleInput,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        Self::set_terminal(database, input, None, true).await
    }

    #[cfg(test)]
    pub(crate) async fn terminate_at(
        database: &DatabaseRuntime,
        input: PromotionLifecycleInput,
        now: i64,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        Self::set_terminal(database, input, Some(now), true).await
    }

    async fn set_terminal(
        database: &DatabaseRuntime,
        input: PromotionLifecycleInput,
        forced_now: Option<i64>,
        terminate: bool,
    ) -> Result<PromotionWriteReceipt, PromotionRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            serialize_sqlite_write!(conn);
                            let initial = load_promotion!(conn, input.promotion_id);
                            lock_target!(conn, initial.target);
                            let current = load_promotion!(conn, input.promotion_id);
                            if current.revision != input.expected_revision {
                                return Err(PromotionRepositoryError::RevisionConflict {
                                    promotion_id: input.promotion_id,
                                    expected: input.expected_revision,
                                });
                            }
                            let now = forced_now.unwrap_or_else(current_time_ms);
                            let expected_phase = if terminate {
                                PromotionPhase::Current
                            } else {
                                PromotionPhase::Future
                            };
                            if current.phase_at(now)? != expected_phase {
                                return Err(PromotionRepositoryError::StateConflict {
                                    operation: if terminate { "terminate" } else { "cancel" },
                                    reason: if terminate {
                                        "only current Promotions can be terminated"
                                    } else {
                                        "only future Promotions can be cancelled"
                                    },
                                });
                            }
                            if terminate && now <= current.starts_at {
                                return Err(PromotionRepositoryError::StateConflict {
                                    operation: "terminate",
                                    reason: "termination must leave a positive interval",
                                });
                            }
                            let revision = next_revision(current.revision)?;
                            let affected = if terminate {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        promotion::table
                                            .filter(promotion::dsl::id.eq(input.promotion_id))
                                            .filter(
                                                promotion::dsl::revision
                                                    .eq(input.expected_revision),
                                            ),
                                    )
                                    .set((
                                        promotion::dsl::ends_at.eq(Some(now)),
                                        promotion::dsl::terminated_at.eq(Some(now)),
                                        promotion::dsl::revision.eq(revision),
                                        promotion::dsl::updated_at.eq(now),
                                    )),
                                    &mut *conn,
                                )
                                .await
                            } else {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        promotion::table
                                            .filter(promotion::dsl::id.eq(input.promotion_id))
                                            .filter(
                                                promotion::dsl::revision
                                                    .eq(input.expected_revision),
                                            ),
                                    )
                                    .set((
                                        promotion::dsl::cancelled_at.eq(Some(now)),
                                        promotion::dsl::revision.eq(revision),
                                        promotion::dsl::updated_at.eq(now),
                                    )),
                                    &mut *conn,
                                )
                                .await
                            }
                            .map_err(|source| {
                                db_error(
                                    if terminate {
                                        "terminate Promotion"
                                    } else {
                                        "cancel Promotion"
                                    },
                                    source,
                                )
                            })?;
                            if affected != 1 {
                                return Err(PromotionRepositoryError::RevisionConflict {
                                    promotion_id: input.promotion_id,
                                    expected: input.expected_revision,
                                });
                            }
                            Ok(PromotionWriteReceipt {
                                promotion_id: input.promotion_id,
                                target: current.target,
                                revision,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn get(
        database: &DatabaseRuntime,
        promotion_id: i64,
    ) -> Result<Option<PersistedPromotion>, PromotionRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<PromotionRowDb>(
                            promotion::table
                                .filter(promotion::dsl::id.eq(promotion_id))
                                .select(PromotionRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("get Promotion", source))?
                        .map(|row| decode_row(row.from_db()))
                        .transpose()
                    })
                })
            })
            .await
    }

    pub async fn load_timeline(
        database: &DatabaseRuntime,
        target: PromotionTarget,
    ) -> Result<Vec<PersistedPromotion>, PromotionRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut query = promotion::table
                            .filter(promotion::dsl::cancelled_at.is_null())
                            .into_boxed();
                        query = match target {
                            PromotionTarget::Provider { provider_id } => query
                                .filter(promotion::dsl::scope.eq("PROVIDER"))
                                .filter(promotion::dsl::provider_id.eq(provider_id)),
                            PromotionTarget::Model { model_id } => query
                                .filter(promotion::dsl::scope.eq("MODEL"))
                                .filter(promotion::dsl::model_id.eq(model_id)),
                        };
                        diesel_async::RunQueryDsl::load::<PromotionRowDb>(
                            query
                                .order((promotion::dsl::starts_at.asc(), promotion::dsl::id.asc()))
                                .select(PromotionRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load Promotion timeline", source))?
                        .into_iter()
                        .map(|row| decode_row(row.from_db()))
                        .collect()
                    })
                })
            })
            .await
    }

    pub async fn list(
        database: &DatabaseRuntime,
        filter: PromotionListFilter,
        now: i64,
    ) -> Result<PromotionPage, PromotionRepositoryError> {
        let rows = database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut query = promotion::table.into_boxed();
                        if let Some(scope) = filter.scope {
                            query = query.filter(promotion::dsl::scope.eq(match scope {
                                PromotionScope::Provider => "PROVIDER",
                                PromotionScope::Model => "MODEL",
                            }));
                        }
                        if let Some(target) = filter.target {
                            query = match target {
                                PromotionTarget::Provider { provider_id } => query
                                    .filter(promotion::dsl::scope.eq("PROVIDER"))
                                    .filter(promotion::dsl::provider_id.eq(provider_id)),
                                PromotionTarget::Model { model_id } => query
                                    .filter(promotion::dsl::scope.eq("MODEL"))
                                    .filter(promotion::dsl::model_id.eq(model_id)),
                            };
                        }
                        diesel_async::RunQueryDsl::load::<PromotionRowDb>(
                            query
                                .order((
                                    promotion::dsl::updated_at.desc(),
                                    promotion::dsl::id.desc(),
                                ))
                                .select(PromotionRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("list Promotions", source))?
                        .into_iter()
                        .map(|row| decode_row(row.from_db()))
                        .collect::<Result<Vec<_>, _>>()
                    })
                })
            })
            .await?;

        let active_at = filter.active_at;
        let mut items = rows
            .into_iter()
            .filter(|item| {
                filter
                    .phase
                    .is_none_or(|phase| item.phase_at(now).ok() == Some(phase))
                    && active_at.is_none_or(|at| item.snapshot().is_effective_at(at))
            })
            .collect::<Vec<_>>();
        let total = i64::try_from(items.len()).unwrap_or(i64::MAX);
        let offset = usize::try_from(filter.offset.max(0)).unwrap_or(usize::MAX);
        let limit = usize::try_from(filter.limit.clamp(1, 100)).unwrap_or(100);
        items = items.into_iter().skip(offset).take(limit).collect();
        Ok(PromotionPage { total, items })
    }
}
