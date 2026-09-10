use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use cyder_domain::logical_model::LogicalModelMutationPlan;

mod _postgres_model {}
mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum LogicalModelVersionedWriteError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("Logical Model revision changed before commit")]
    RevisionConflict,
    #[error("current public name is already in use")]
    PublicNameConflict,
}

impl From<diesel::result::Error> for LogicalModelVersionedWriteError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(PersistenceError::from(error))
    }
}

macro_rules! reject_name_conflict {
    ($conn:ident, $logical_id:expr, $public_name:expr) => {{
        let logical = diesel_async::RunQueryDsl::first::<i64>(
            logical_model::table
                .filter(logical_model::dsl::current_public_name.eq($public_name))
                .filter(logical_model::dsl::id.ne($logical_id))
                .filter(logical_model::dsl::deleted_at.is_null())
                .select(logical_model::dsl::id),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(PersistenceError::from)?;
        if logical.is_some() {
            Err(LogicalModelVersionedWriteError::PublicNameConflict)
        } else {
            Ok(())
        }
    }};
}

pub struct LogicalModelVersionedWriter;

impl LogicalModelVersionedWriter {
    pub async fn commit(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        plan: LogicalModelMutationPlan,
        now: i64,
    ) -> Result<Option<i64>, LogicalModelVersionedWriteError> {
        if matches!(plan, LogicalModelMutationPlan::Noop) {
            return Ok(None);
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| match plan {
                            LogicalModelMutationPlan::Noop => Ok(None),
                            LogicalModelMutationPlan::UpdateRootNote {
                                expected_revision,
                                new_revision,
                                description,
                            } => {
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        logical_model::table
                                            .filter(logical_model::dsl::id.eq(logical_model_id))
                                            .filter(
                                                logical_model::dsl::revision.eq(expected_revision),
                                            )
                                            .filter(logical_model::dsl::deleted_at.is_null()),
                                    )
                                    .set((
                                        logical_model::dsl::description.eq(description),
                                        logical_model::dsl::revision.eq(new_revision),
                                        logical_model::dsl::updated_at.eq(now),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                if affected != 1 {
                                    return Err(LogicalModelVersionedWriteError::RevisionConflict);
                                }
                                Ok(None)
                            }
                            LogicalModelMutationPlan::AppendVersion {
                                expected_revision,
                                new_revision,
                                description,
                                version,
                            } => {
                                reject_name_conflict!(
                                    conn,
                                    logical_model_id,
                                    &version.public_name
                                )?;
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(logical_model_version::table).values((
                                        logical_model_version::dsl::id.eq(version.id),
                                        logical_model_version::dsl::logical_model_id
                                            .eq(version.logical_model_id),
                                        logical_model_version::dsl::version_no
                                            .eq(version.version_no),
                                        logical_model_version::dsl::public_name
                                            .eq(&version.public_name),
                                        logical_model_version::dsl::target_model_id
                                            .eq(version.target_model_id),
                                        logical_model_version::dsl::is_enabled
                                            .eq(version.is_enabled),
                                        logical_model_version::dsl::created_at
                                            .eq(version.created_at),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        logical_model::table
                                            .filter(logical_model::dsl::id.eq(logical_model_id))
                                            .filter(
                                                logical_model::dsl::revision.eq(expected_revision),
                                            )
                                            .filter(logical_model::dsl::deleted_at.is_null()),
                                    )
                                    .set((
                                        logical_model::dsl::current_version_id.eq(version.id),
                                        logical_model::dsl::current_public_name
                                            .eq(&version.public_name),
                                        logical_model::dsl::description.eq(description),
                                        logical_model::dsl::revision.eq(new_revision),
                                        logical_model::dsl::updated_at.eq(now),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                if affected != 1 {
                                    return Err(LogicalModelVersionedWriteError::RevisionConflict);
                                }
                                Ok(Some(version.id))
                            }
                        })
                        .await
                    })
                })
            })
            .await
    }
}
