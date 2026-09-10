use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::schema::db_enum::DbModelKind;
use cyder_domain::logical_model::{
    LogicalModelRoot, LogicalModelVersion, VersionedLogicalModelAggregate,
};

mod _postgres_model {}
mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum LogicalModelVersionedReadError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("persisted Logical Model aggregate is inconsistent")]
    Inconsistent,
}

pub struct LogicalModelVersionedRepository;

impl LogicalModelVersionedRepository {
    pub async fn get(
        database: &DatabaseRuntime,
        logical_model_id: i64,
    ) -> Result<VersionedLogicalModelAggregate, LogicalModelVersionedReadError> {
        let mut rows = load(database, Some(logical_model_id)).await?;
        rows.pop().ok_or_else(|| {
            LogicalModelVersionedReadError::Persistence(PersistenceError::NotFound(Some(format!(
                "Logical Model {logical_model_id} was not found"
            ))))
        })
    }

    pub async fn list(
        database: &DatabaseRuntime,
    ) -> Result<Vec<VersionedLogicalModelAggregate>, LogicalModelVersionedReadError> {
        load(database, None).await
    }
}

async fn load(
    database: &DatabaseRuntime,
    only_logical_model_id: Option<i64>,
) -> Result<Vec<VersionedLogicalModelAggregate>, LogicalModelVersionedReadError> {
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = logical_model::table
                        .inner_join(
                            logical_model_version::table.on(logical_model_version::dsl::id
                                .eq(logical_model::dsl::current_version_id)),
                        )
                        .filter(logical_model::dsl::deleted_at.is_null())
                        .into_boxed();
                    if let Some(logical_model_id) = only_logical_model_id {
                        query = query.filter(logical_model::dsl::id.eq(logical_model_id));
                    }
                    let rows = diesel_async::RunQueryDsl::load::<(
                        i64,
                        i64,
                        String,
                        DbModelKind,
                        Option<String>,
                        i64,
                        Option<i64>,
                        i64,
                        i64,
                        i64,
                        i64,
                        i64,
                        String,
                        i64,
                        bool,
                        i64,
                    )>(
                        query.order(logical_model::dsl::id.asc()).select((
                            logical_model::dsl::id,
                            logical_model::dsl::current_version_id,
                            logical_model::dsl::current_public_name,
                            logical_model::dsl::model_kind,
                            logical_model::dsl::description,
                            logical_model::dsl::revision,
                            logical_model::dsl::deleted_at,
                            logical_model::dsl::created_at,
                            logical_model::dsl::updated_at,
                            logical_model_version::dsl::id,
                            logical_model_version::dsl::logical_model_id,
                            logical_model_version::dsl::version_no,
                            logical_model_version::dsl::public_name,
                            logical_model_version::dsl::target_model_id,
                            logical_model_version::dsl::is_enabled,
                            logical_model_version::dsl::created_at,
                        )),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    rows.into_iter()
                        .map(|row| {
                            if row.1 != row.9 || row.0 != row.10 || row.2 != row.12 {
                                return Err(LogicalModelVersionedReadError::Inconsistent);
                            }
                            Ok(VersionedLogicalModelAggregate {
                                root: LogicalModelRoot {
                                    id: row.0,
                                    current_version_id: row.1,
                                    current_public_name: row.2,
                                    model_kind: row.3.into(),
                                    description: row.4,
                                    revision: row.5,
                                    deleted_at: row.6,
                                    created_at: row.7,
                                    updated_at: row.8,
                                },
                                current: LogicalModelVersion {
                                    id: row.9,
                                    logical_model_id: row.10,
                                    version_no: row.11,
                                    public_name: row.12,
                                    target_model_id: row.13,
                                    is_enabled: row.14,
                                    created_at: row.15,
                                },
                            })
                        })
                        .collect::<Result<Vec<_>, LogicalModelVersionedReadError>>()
                })
            })
        })
        .await
}
