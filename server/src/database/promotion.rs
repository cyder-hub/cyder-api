use chrono::Utc;
use thiserror::Error;

use super::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::{
    cost::promotion::{
        PromotionMetadata, PromotionMultiplier, PromotionPhase, PromotionScope, PromotionSnapshot,
        PromotionTarget, PromotionValidationError,
    },
    database::error::PersistenceError,
    db_object_no_default,
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = promotion)]
    pub struct PromotionRow {
        pub(crate) id: i64,
        pub(crate) name: String,
        pub(crate) description: Option<String>,
        pub(crate) scope: String,
        pub(crate) provider_id: Option<i64>,
        pub(crate) model_id: Option<i64>,
        pub(crate) multiplier_ppm: i64,
        pub(crate) starts_at: i64,
        pub(crate) ends_at: Option<i64>,
        pub(crate) revision: i64,
        pub(crate) cancelled_at: Option<i64>,
        pub(crate) terminated_at: Option<i64>,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedPromotion {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub target: PromotionTarget,
    pub multiplier: PromotionMultiplier,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
    pub revision: i64,
    pub cancelled_at: Option<i64>,
    pub terminated_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl PersistedPromotion {
    pub fn snapshot(&self) -> PromotionSnapshot {
        PromotionSnapshot::try_new(
            self.id,
            self.revision,
            self.target,
            self.multiplier,
            self.starts_at,
            self.ends_at,
            self.cancelled_at,
            self.terminated_at,
        )
        .expect("persisted Promotion passed schema and repository validation")
    }

    pub fn phase_at(&self, now: i64) -> Result<PromotionPhase, PromotionValidationError> {
        self.snapshot().phase_at(now)
    }
}

#[derive(Clone, Debug)]
pub struct CreatePromotionInput {
    pub promotion_id: i64,
    pub metadata: PromotionMetadata,
    pub target: PromotionTarget,
    pub multiplier: PromotionMultiplier,
    pub starts_at: Option<i64>,
    pub ends_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct UpdatePromotionInput {
    pub promotion_id: i64,
    pub expected_revision: i64,
    pub metadata: PromotionMetadata,
    pub multiplier: PromotionMultiplier,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
}

#[derive(Clone, Copy, Debug)]
pub struct PromotionLifecycleInput {
    pub promotion_id: i64,
    pub expected_revision: i64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PromotionListFilter {
    pub scope: Option<PromotionScope>,
    pub target: Option<PromotionTarget>,
    pub phase: Option<PromotionPhase>,
    pub active_at: Option<i64>,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromotionPage {
    pub total: i64,
    pub items: Vec<PersistedPromotion>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PromotionWriteReceipt {
    pub promotion_id: i64,
    pub target: PromotionTarget,
    pub revision: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromotionMissingTarget {
    Promotion(i64),
    Provider(i64),
    Model(i64),
}

#[derive(Debug, Error)]
pub enum PromotionRepositoryError {
    #[error(transparent)]
    Validation(#[from] PromotionValidationError),
    #[error("Promotion resource not found: {0:?}")]
    NotFound(PromotionMissingTarget),
    #[error("Promotion {promotion_id} revision conflict; expected {expected}")]
    RevisionConflict { promotion_id: i64, expected: i64 },
    #[error("Promotion overlaps another non-cancelled interval for target {target:?}")]
    TimelineConflict { target: PromotionTarget },
    #[error("Promotion state conflict during {operation}: {reason}")]
    StateConflict {
        operation: &'static str,
        reason: &'static str,
    },
    #[error("Promotion interval cannot start before transaction time")]
    BackdatedStart,
    #[error("Promotion database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for PromotionRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

pub struct PromotionRepository;

/// A target timeline is loaded in one set-based statement regardless of length.
pub const PROMOTION_TIMELINE_QUERY_COUNT: usize = 1;

/// Promotion list filtering and paging use one set-based parent statement.
pub const PROMOTION_LIST_QUERY_COUNT: usize = 1;

fn db_error(operation: &'static str, source: diesel::result::Error) -> PromotionRepositoryError {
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

fn target_columns(target: PromotionTarget) -> (&'static str, Option<i64>, Option<i64>) {
    match target {
        PromotionTarget::Provider { provider_id } => ("PROVIDER", Some(provider_id), None),
        PromotionTarget::Model { model_id } => ("MODEL", None, Some(model_id)),
    }
}

fn decode_row(row: PromotionRow) -> Result<PersistedPromotion, PromotionRepositoryError> {
    let target = match (row.scope.as_str(), row.provider_id, row.model_id) {
        ("PROVIDER", Some(provider_id), None) => PromotionTarget::provider(provider_id)?,
        ("MODEL", None, Some(model_id)) => PromotionTarget::model(model_id)?,
        _ => {
            return Err(PromotionRepositoryError::StateConflict {
                operation: "decode persisted Promotion",
                reason: "invalid target discriminator",
            });
        }
    };
    let multiplier = PromotionMultiplier::from_ppm(row.multiplier_ppm).map_err(|_| {
        PromotionRepositoryError::StateConflict {
            operation: "decode persisted Promotion",
            reason: "invalid multiplier",
        }
    })?;
    let persisted = PersistedPromotion {
        id: row.id,
        name: row.name,
        description: row.description,
        target,
        multiplier,
        starts_at: row.starts_at,
        ends_at: row.ends_at,
        revision: row.revision,
        cancelled_at: row.cancelled_at,
        terminated_at: row.terminated_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
    };
    PromotionMetadata::try_new(persisted.name.clone(), persisted.description.clone())?;
    let _ = persisted.snapshot();
    Ok(persisted)
}

fn validate_interval(
    promotion_id: i64,
    target: PromotionTarget,
    multiplier: PromotionMultiplier,
    starts_at: i64,
    ends_at: Option<i64>,
) -> Result<(), PromotionRepositoryError> {
    PromotionSnapshot::try_new(
        promotion_id,
        0,
        target,
        multiplier,
        starts_at,
        ends_at,
        None,
        None,
    )?;
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        database::{
            provider::{NewProvider, Provider},
            test_support::TestDatabase,
            upstream_source::NewUpstreamSource,
        },
        schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType},
    };

    const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
    const POSTGRES_DATABASE: &str = "cyder_r74_migration_test";
    const POSTGRES_USER: &str = "postgres";

    async fn database(name: &str) -> TestDatabase {
        let database =
            TestDatabase::new_sqlite(name, 4, crate::config::DatabaseIoConfig::default()).await;
        database
            .execute_sqlite_batch(
                "INSERT INTO provider (
                    id, provider_key, name, is_enabled, deleted_at,
                    created_at, updated_at, provider_api_key_mode
                 ) VALUES
                    (101, 'p101', 'Provider 101', 1, NULL, 1, 1, 'QUEUE'),
                    (102, 'p102', 'Provider 102', 1, NULL, 1, 1, 'QUEUE');
                 INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, is_enabled, deleted_at, created_at, updated_at
                 ) VALUES
                    (201, 101, 'm201', NULL, 'CHAT', 'EXPLICIT', 1, NULL, 1, 1),
                    (202, 101, 'm202', NULL, 'CHAT', 'EXPLICIT', 1, NULL, 1, 1);",
            )
            .await
            .unwrap();
        database
    }

    async fn seed_portable_provider(database: &TestDatabase, provider_id: i64) {
        Provider::create(
            &database.runtime(),
            &NewProvider {
                id: provider_id,
                provider_key: format!("promotion-{provider_id}"),
                name: format!("Promotion {provider_id}"),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: provider_id + 10_000,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://api.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .unwrap();
    }

    fn metadata(name: &str) -> PromotionMetadata {
        PromotionMetadata::try_new(name, Some("operator note".to_string())).unwrap()
    }

    fn create_input(
        id: i64,
        target: PromotionTarget,
        starts_at: i64,
        ends_at: Option<i64>,
    ) -> CreatePromotionInput {
        CreatePromotionInput {
            promotion_id: id,
            metadata: metadata(&format!("Promotion {id}")),
            target,
            multiplier: PromotionMultiplier::from_ppm(800_000).unwrap(),
            starts_at: Some(starts_at),
            ends_at,
        }
    }

    #[tokio::test]
    async fn lifecycle_derives_all_phases_and_rejects_stale_or_illegal_actions() {
        let database = database("promotion-lifecycle.sqlite").await;
        let runtime = database.runtime();
        let target = PromotionTarget::provider(101).unwrap();

        let receipt = PromotionRepository::create_at(
            &runtime,
            create_input(1_001, target, 200, Some(300)),
            100,
        )
        .await
        .unwrap();
        assert_eq!(receipt.revision, 0);
        let future = PromotionRepository::get(&runtime, 1_001)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(future.phase_at(199).unwrap(), PromotionPhase::Future);
        assert_eq!(future.phase_at(200).unwrap(), PromotionPhase::Current);
        assert_eq!(future.phase_at(300).unwrap(), PromotionPhase::Historical);

        let updated = PromotionRepository::update_at(
            &runtime,
            UpdatePromotionInput {
                promotion_id: 1_001,
                expected_revision: 0,
                metadata: metadata("Updated"),
                multiplier: PromotionMultiplier::from_ppm(700_000).unwrap(),
                starts_at: 250,
                ends_at: Some(350),
            },
            150,
        )
        .await
        .unwrap();
        assert_eq!(updated.revision, 1);
        assert!(matches!(
            PromotionRepository::update_at(
                &runtime,
                UpdatePromotionInput {
                    promotion_id: 1_001,
                    expected_revision: 0,
                    metadata: metadata("Stale"),
                    multiplier: PromotionMultiplier::from_ppm(600_000).unwrap(),
                    starts_at: 260,
                    ends_at: Some(360),
                },
                160,
            )
            .await,
            Err(PromotionRepositoryError::RevisionConflict { .. })
        ));

        let cancelled = PromotionRepository::cancel_at(
            &runtime,
            PromotionLifecycleInput {
                promotion_id: 1_001,
                expected_revision: 1,
            },
            200,
        )
        .await
        .unwrap();
        assert_eq!(cancelled.revision, 2);
        let cancelled = PromotionRepository::get(&runtime, 1_001)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cancelled.cancelled_at, Some(200));
        assert_eq!(cancelled.phase_at(300).unwrap(), PromotionPhase::Cancelled);
        assert!(matches!(
            PromotionRepository::terminate_at(
                &runtime,
                PromotionLifecycleInput {
                    promotion_id: 1_001,
                    expected_revision: 2,
                },
                300,
            )
            .await,
            Err(PromotionRepositoryError::StateConflict { .. })
        ));

        PromotionRepository::create_at(&runtime, create_input(1_002, target, 100, Some(400)), 100)
            .await
            .unwrap();
        let terminated = PromotionRepository::terminate_at(
            &runtime,
            PromotionLifecycleInput {
                promotion_id: 1_002,
                expected_revision: 0,
            },
            250,
        )
        .await
        .unwrap();
        assert_eq!(terminated.revision, 1);
        let terminated = PromotionRepository::get(&runtime, 1_002)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(terminated.ends_at, Some(250));
        assert_eq!(terminated.terminated_at, Some(250));
        assert_eq!(terminated.phase_at(249).unwrap(), PromotionPhase::Current);
        assert_eq!(
            terminated.phase_at(250).unwrap(),
            PromotionPhase::Historical
        );
        assert!(matches!(
            PromotionRepository::update_at(
                &runtime,
                UpdatePromotionInput {
                    promotion_id: 1_002,
                    expected_revision: 1,
                    metadata: metadata("Historical"),
                    multiplier: PromotionMultiplier::from_ppm(500_000).unwrap(),
                    starts_at: 300,
                    ends_at: Some(350),
                },
                300,
            )
            .await,
            Err(PromotionRepositoryError::StateConflict { .. })
        ));
    }

    #[tokio::test]
    async fn overlap_is_half_open_and_target_scoped() {
        let database = database("promotion-overlap.sqlite").await;
        let runtime = database.runtime();
        let provider = PromotionTarget::provider(101).unwrap();
        let model = PromotionTarget::model(201).unwrap();
        PromotionRepository::create_at(
            &runtime,
            create_input(2_001, provider, 200, Some(300)),
            100,
        )
        .await
        .unwrap();
        PromotionRepository::create_at(
            &runtime,
            create_input(2_002, provider, 300, Some(400)),
            100,
        )
        .await
        .expect("adjacent half-open intervals must be accepted");
        PromotionRepository::create_at(&runtime, create_input(2_003, model, 250, Some(350)), 100)
            .await
            .expect("Provider and Model targets have independent timelines");
        assert!(matches!(
            PromotionRepository::create_at(
                &runtime,
                create_input(2_004, provider, 299, Some(301)),
                100,
            )
            .await,
            Err(PromotionRepositoryError::TimelineConflict { .. })
        ));
        assert!(matches!(
            PromotionRepository::create_at(
                &runtime,
                create_input(2_005, provider, 99, Some(150)),
                100,
            )
            .await,
            Err(PromotionRepositoryError::BackdatedStart)
        ));
    }

    #[tokio::test]
    async fn target_lock_linearizes_double_create_and_update_vs_create() {
        let database = database("promotion-concurrency.sqlite").await;
        let runtime = database.runtime();
        let target = PromotionTarget::provider(101).unwrap();

        let (left, right) = tokio::join!(
            PromotionRepository::create_at(
                &runtime,
                create_input(3_001, target, 200, Some(400)),
                100,
            ),
            PromotionRepository::create_at(
                &runtime,
                create_input(3_002, target, 200, Some(400)),
                100,
            ),
        );
        assert_eq!(usize::from(left.is_ok()) + usize::from(right.is_ok()), 1);
        assert!(
            left.is_ok() || matches!(left, Err(PromotionRepositoryError::TimelineConflict { .. }))
        );
        assert!(
            right.is_ok()
                || matches!(
                    right,
                    Err(PromotionRepositoryError::TimelineConflict { .. })
                )
        );

        let winner_id = if left.is_ok() { 3_001 } else { 3_002 };
        let other_id = if winner_id == 3_001 { 3_002 } else { 3_001 };
        let (update, create) = tokio::join!(
            PromotionRepository::update_at(
                &runtime,
                UpdatePromotionInput {
                    promotion_id: winner_id,
                    expected_revision: 0,
                    metadata: metadata("Expanded"),
                    multiplier: PromotionMultiplier::from_ppm(750_000).unwrap(),
                    starts_at: 200,
                    ends_at: Some(500),
                },
                100,
            ),
            PromotionRepository::create_at(
                &runtime,
                create_input(other_id, target, 400, Some(600)),
                100,
            ),
        );
        assert_eq!(usize::from(update.is_ok()) + usize::from(create.is_ok()), 1);
        assert!(
            update.is_ok()
                || matches!(
                    &update,
                    Err(PromotionRepositoryError::TimelineConflict { .. })
                ),
            "unexpected update result: {update:?}"
        );
        assert!(
            create.is_ok()
                || matches!(
                    &create,
                    Err(PromotionRepositoryError::TimelineConflict { .. })
                ),
            "unexpected create result: {create:?}"
        );
    }

    #[tokio::test]
    async fn cancel_and_terminate_races_preserve_a_non_overlapping_timeline() {
        let database = database("promotion-terminal-races.sqlite").await;
        let runtime = database.runtime();
        let cancel_target = PromotionTarget::provider(101).unwrap();
        PromotionRepository::create_at(
            &runtime,
            create_input(4_001, cancel_target, 200, Some(400)),
            100,
        )
        .await
        .unwrap();
        let (cancel, create) = tokio::join!(
            PromotionRepository::cancel_at(
                &runtime,
                PromotionLifecycleInput {
                    promotion_id: 4_001,
                    expected_revision: 0,
                },
                150,
            ),
            PromotionRepository::create_at(
                &runtime,
                create_input(4_002, cancel_target, 200, Some(400)),
                150,
            ),
        );
        assert!(cancel.is_ok());
        assert!(
            create.is_ok()
                || matches!(
                    create,
                    Err(PromotionRepositoryError::TimelineConflict { .. })
                )
        );
        let timeline = PromotionRepository::load_timeline(&runtime, cancel_target)
            .await
            .unwrap();
        assert!(timeline.len() <= 1);

        let terminate_target = PromotionTarget::provider(102).unwrap();
        PromotionRepository::create_at(
            &runtime,
            create_input(4_101, terminate_target, 100, Some(400)),
            100,
        )
        .await
        .unwrap();
        let (terminate, create) = tokio::join!(
            PromotionRepository::terminate_at(
                &runtime,
                PromotionLifecycleInput {
                    promotion_id: 4_101,
                    expected_revision: 0,
                },
                250,
            ),
            PromotionRepository::create_at(
                &runtime,
                create_input(4_102, terminate_target, 250, Some(500)),
                250,
            ),
        );
        assert!(terminate.is_ok());
        assert!(
            create.is_ok()
                || matches!(
                    create,
                    Err(PromotionRepositoryError::TimelineConflict { .. })
                )
        );
        let timeline = PromotionRepository::load_timeline(&runtime, terminate_target)
            .await
            .unwrap();
        assert!(timeline.windows(2).all(|pair| {
            pair[0]
                .ends_at
                .is_some_and(|ends_at| ends_at <= pair[1].starts_at)
        }));
    }

    #[tokio::test]
    async fn hundred_promotion_timeline_is_set_based_ordered_and_indexed() {
        let database = database("promotion-hundred-timeline.sqlite").await;
        let runtime = database.runtime();
        let target = PromotionTarget::provider(101).unwrap();
        for offset in 0..100_i64 {
            let starts_at = 1_000 + offset * 10;
            PromotionRepository::create_at(
                &runtime,
                create_input(6_000 + offset, target, starts_at, Some(starts_at + 10)),
                100,
            )
            .await
            .unwrap();
        }

        let timeline = PromotionRepository::load_timeline(&runtime, target)
            .await
            .unwrap();
        assert_eq!(timeline.len(), 100);
        assert_eq!(timeline.first().unwrap().id, 6_000);
        assert_eq!(timeline.last().unwrap().id, 6_099);
        assert_eq!(PROMOTION_TIMELINE_QUERY_COUNT, 1);

        let page = PromotionRepository::list(
            &runtime,
            PromotionListFilter {
                target: Some(target),
                limit: 100,
                ..PromotionListFilter::default()
            },
            100,
        )
        .await
        .unwrap();
        assert_eq!(page.total, 100);
        assert_eq!(page.items.len(), 100);
        assert_eq!(PROMOTION_LIST_QUERY_COUNT, 1);

        let timeline_plan = database.sqlite_query_plan(
            "SELECT id FROM promotion
             WHERE cancelled_at IS NULL AND scope = 'PROVIDER' AND provider_id = 101
             ORDER BY starts_at ASC, id ASC",
        );
        assert!(
            timeline_plan
                .iter()
                .any(|step| step.contains("idx_promotion_provider_timeline")),
            "Promotion timeline query missed its covering index: {timeline_plan:?}"
        );
        let list_plan = database.sqlite_query_plan(
            "SELECT id FROM promotion ORDER BY updated_at DESC, id DESC LIMIT 100",
        );
        assert!(
            list_plan
                .iter()
                .any(|step| step.contains("idx_promotion_list")),
            "Promotion list query missed its ordering index: {list_plan:?}"
        );
    }

    #[tokio::test]
    async fn deleted_targets_retain_history_but_reject_new_writes() {
        let database = database("promotion-deleted-target.sqlite").await;
        let runtime = database.runtime();
        let target = PromotionTarget::model(201).unwrap();
        PromotionRepository::create_at(&runtime, create_input(5_001, target, 200, Some(300)), 100)
            .await
            .unwrap();
        database
            .execute_sqlite_batch("UPDATE model SET deleted_at = 150 WHERE id = 201;")
            .await
            .unwrap();
        assert!(
            PromotionRepository::get(&runtime, 5_001)
                .await
                .unwrap()
                .is_some()
        );
        assert_eq!(
            PromotionRepository::load_timeline(&runtime, target)
                .await
                .unwrap()
                .len(),
            1
        );
        assert!(matches!(
            PromotionRepository::create_at(
                &runtime,
                create_input(5_002, target, 300, Some(400)),
                150,
            )
            .await,
            Err(PromotionRepositoryError::NotFound(
                PromotionMissingTarget::Model(201)
            ))
        ));
        database
            .execute_sqlite_batch("UPDATE provider SET deleted_at = 160 WHERE id = 101;")
            .await
            .unwrap();
        assert!(matches!(
            PromotionRepository::create_at(
                &runtime,
                create_input(5_003, PromotionTarget::model(202).unwrap(), 300, Some(400),),
                160,
            )
            .await,
            Err(PromotionRepositoryError::NotFound(
                PromotionMissingTarget::Model(202)
            ))
        ));
    }

    #[tokio::test]
    #[ignore = "requires the destructive dedicated R7.4 PostgreSQL 17 database"]
    async fn r7_4_promotion_postgres_external() {
        let database_url = std::env::var(POSTGRES_URL_ENV).unwrap_or_else(|_| {
            panic!("{POSTGRES_URL_ENV} must point to the dedicated R7.4 PostgreSQL 17 database")
        });
        let version = TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            POSTGRES_DATABASE,
            POSTGRES_USER,
        );
        assert!(version.starts_with("170"));
        let database = TestDatabase::new_postgres(&database_url).await;
        seed_portable_provider(&database, 96_001).await;
        let runtime = database.runtime();
        let target = PromotionTarget::provider(96_001).unwrap();

        let (left, right) = tokio::join!(
            PromotionRepository::create_at(
                &runtime,
                create_input(96_101, target, 200, Some(400)),
                100,
            ),
            PromotionRepository::create_at(
                &runtime,
                create_input(96_102, target, 200, Some(400)),
                100,
            ),
        );
        let left_ok = left.is_ok();
        let right_ok = right.is_ok();
        assert_eq!(usize::from(left_ok) + usize::from(right_ok), 1);
        assert!(left_ok || matches!(left, Err(PromotionRepositoryError::TimelineConflict { .. })));
        assert!(
            right_ok
                || matches!(
                    right,
                    Err(PromotionRepositoryError::TimelineConflict { .. })
                )
        );
        let winner_id = if left_ok { 96_101 } else { 96_102 };
        let other_id = if winner_id == 96_101 { 96_102 } else { 96_101 };

        let (update, create) = tokio::join!(
            PromotionRepository::update_at(
                &runtime,
                UpdatePromotionInput {
                    promotion_id: winner_id,
                    expected_revision: 0,
                    metadata: metadata("PostgreSQL expanded"),
                    multiplier: PromotionMultiplier::from_ppm(700_000).unwrap(),
                    starts_at: 200,
                    ends_at: Some(500),
                },
                100,
            ),
            PromotionRepository::create_at(
                &runtime,
                create_input(other_id, target, 400, Some(600)),
                100,
            ),
        );
        let update_ok = update.is_ok();
        let create_ok = create.is_ok();
        assert_eq!(usize::from(update_ok) + usize::from(create_ok), 1);
        assert!(
            update_ok
                || matches!(
                    update,
                    Err(PromotionRepositoryError::TimelineConflict { .. })
                )
        );
        assert!(
            create_ok
                || matches!(
                    create,
                    Err(PromotionRepositoryError::TimelineConflict { .. })
                )
        );

        seed_portable_provider(&database, 96_002).await;
        let terminal_target = PromotionTarget::provider(96_002).unwrap();
        PromotionRepository::create_at(
            &runtime,
            create_input(96_103, terminal_target, 200, Some(400)),
            100,
        )
        .await
        .unwrap();
        PromotionRepository::cancel_at(
            &runtime,
            PromotionLifecycleInput {
                promotion_id: 96_103,
                expected_revision: 0,
            },
            150,
        )
        .await
        .unwrap();
        PromotionRepository::create_at(
            &runtime,
            create_input(96_104, terminal_target, 150, Some(300)),
            150,
        )
        .await
        .unwrap();
        let (terminate, create) = tokio::join!(
            PromotionRepository::terminate_at(
                &runtime,
                PromotionLifecycleInput {
                    promotion_id: 96_104,
                    expected_revision: 0,
                },
                250,
            ),
            PromotionRepository::create_at(
                &runtime,
                create_input(96_105, terminal_target, 250, Some(350)),
                250,
            ),
        );
        assert!(terminate.is_ok());
        assert!(
            create.is_ok()
                || matches!(
                    create,
                    Err(PromotionRepositoryError::TimelineConflict { .. })
                )
        );
        let timeline = PromotionRepository::load_timeline(&runtime, terminal_target)
            .await
            .unwrap();
        assert!(timeline.windows(2).all(|pair| {
            pair[0]
                .ends_at
                .is_some_and(|ends_at| ends_at <= pair[1].starts_at)
        }));
    }
}
