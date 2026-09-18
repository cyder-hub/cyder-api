use chrono::Utc;
use diesel::prelude::*;
use serde::Deserialize;

use super::{
    DbResult,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use crate::error::PersistenceError;
use crate::request_patch::{RequestPatchVariantAggregate, RequestPatchVariantRepository};
use crate::schema::db_enum::{DbBillingMode, DbModelKind};
use cyder_domain::enums::{BillingMode, ModelKind};
use cyder_domain::model::{Model, ModelSummaryItem};

mod versioned_repository;
mod versioned_write;
pub use versioned_repository::{ModelVersionedReadError, ModelVersionedRepository};
pub use versioned_write::{ModelVersionedWriteError, ModelVersionedWriter};

use serde::Serialize;

#[derive(Deserialize, Debug, Default, Clone)]
pub struct UpdateModelData {
    pub model_name: Option<String>,
    pub real_model_name: Option<Option<String>>, // Allow setting to NULL
    pub billing_mode: Option<BillingMode>,
    pub is_enabled: Option<bool>,
    pub is_direct_access_enabled: Option<bool>,
}

#[derive(Queryable)]
pub(crate) struct ModelDb {
    id: i64,
    provider_id: i64,
    current_version_id: i64,
    revision: i64,
    model_name: String,
    real_model_name: String,
    model_kind: DbModelKind,
    billing_mode: DbBillingMode,
    deleted_at: Option<i64>,
    is_enabled: bool,
    is_direct_access_enabled: bool,
    created_at: i64,
    updated_at: i64,
}

impl ModelDb {
    pub(crate) fn from_db(self) -> Model {
        Model {
            id: self.id,
            provider_id: self.provider_id,
            current_version_id: self.current_version_id,
            revision: self.revision,
            model_name: self.model_name,
            real_model_name: Some(self.real_model_name),
            model_kind: self.model_kind.into(),
            billing_mode: self.billing_mode.into(),
            deleted_at: self.deleted_at,
            is_enabled: self.is_enabled,
            is_direct_access_enabled: self.is_direct_access_enabled,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

mod _postgres_model {}
mod _sqlite_model {}

macro_rules! model_projection {
    () => {
        (
            model::dsl::id,
            model::dsl::provider_id,
            model::dsl::current_version_id,
            model::dsl::revision,
            model_version::dsl::public_name,
            model_version::dsl::upstream_model_name,
            model::dsl::model_kind,
            model::dsl::billing_mode,
            model::dsl::deleted_at,
            model_version::dsl::is_enabled,
            model_version::dsl::direct_access_enabled,
            model::dsl::created_at,
            model::dsl::updated_at,
        )
    };
}

#[derive(Debug, Serialize)]
pub struct StoredModelDetail {
    pub model: Model,
    pub request_patch_variants: Vec<RequestPatchVariantAggregate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelDeleteResult {
    pub updated: usize,
    pub affected_rate_card_ids: Vec<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ModelDeleteError {
    #[error("Model {model_id} is still referenced by active Logical Models")]
    LogicalModelReferences {
        model_id: i64,
        logical_model_ids: Vec<i64>,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for ModelDeleteError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(error.into())
    }
}

pub struct ModelRepository;

impl ModelRepository {
    pub async fn get_by_name_and_provider_id(
        database: &DatabaseRuntime,
        model_name_val: &str,
        provider_id_val: i64,
    ) -> DbResult<Option<Model>> {
        let model_name_val = model_name_val.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = model::table
                            .inner_join(
                                model_version::table
                                    .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                            )
                            .filter(
                                model_version::dsl::public_name
                                    .eq(&model_name_val)
                                    .and(model::dsl::provider_id.eq(provider_id_val))
                                    .and(model::dsl::deleted_at.is_null()),
                            )
                            .select(model_projection!());
                        let result: Result<ModelDb, diesel::result::Error> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        result
                            .optional()
                            .map(|row| row.map(ModelDb::from_db))
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Error fetching model '{}' for provider {}: {}",
                                    model_name_val, provider_id_val, error
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn get_by_id(database: &DatabaseRuntime, id_value: i64) -> DbResult<Model> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = model::table
                            .inner_join(
                                provider::table.on(provider::dsl::id.eq(model::dsl::provider_id)),
                            )
                            .inner_join(
                                model_version::table
                                    .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                            )
                            .filter(
                                model::dsl::id
                                    .eq(id_value)
                                    .and(model::dsl::deleted_at.is_null()),
                            )
                            .filter(provider::dsl::deleted_at.is_null())
                            .select(model_projection!());
                        let result: Result<ModelDb, diesel::result::Error> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        result.map(ModelDb::from_db).map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::ParamInvalid(
                                Some(format!("Model with id {} not found or deleted", id_value)),
                            ),
                            _ => PersistenceError::DatabaseFatal(Some(format!(
                                "Error fetching model {}: {}",
                                id_value, error
                            ))),
                        })
                    })
                })
            })
            .await
    }

    pub async fn list_all(database: &DatabaseRuntime) -> DbResult<Vec<Model>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = model::table
                            .left_join(
                                provider::table.on(provider::dsl::id.eq(model::dsl::provider_id)),
                            )
                            .inner_join(
                                model_version::table
                                    .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                            )
                            .filter(provider::dsl::deleted_at.is_null())
                            .filter(model::dsl::deleted_at.is_null())
                            .order(model::dsl::created_at.desc())
                            .select(model_projection!());
                        let result: Result<Vec<ModelDb>, diesel::result::Error> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn).await;
                        result
                            .map(|rows| rows.into_iter().map(ModelDb::from_db).collect())
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to list all models: {}",
                                    error
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn update(
        database: &DatabaseRuntime,
        id_value: i64,
        data: &UpdateModelData,
    ) -> DbResult<Model> {
        let current_time = Utc::now().timestamp_millis();
        let new_version_id = database.id_generator().generate_id();
        let data = data.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let current =
                                model::table
                                    .inner_join(model_version::table.on(
                                        model_version::dsl::id.eq(model::dsl::current_version_id),
                                    ))
                                    .filter(model::dsl::id.eq(id_value))
                                    .filter(model::dsl::deleted_at.is_null())
                                    .select((
                                        model::dsl::provider_id,
                                        model::dsl::revision,
                                        model::dsl::billing_mode,
                                        model_version::dsl::version_no,
                                        model_version::dsl::public_name,
                                        model_version::dsl::upstream_model_name,
                                        model_version::dsl::is_enabled,
                                        model_version::dsl::direct_access_enabled,
                                    ));
                            let (
                                provider_id,
                                revision,
                                current_billing_mode,
                                version_no,
                                current_public_name,
                                current_upstream_name,
                                current_enabled,
                                current_direct_access,
                            ) = diesel_async::RunQueryDsl::first::<(
                                i64,
                                i64,
                                DbBillingMode,
                                i64,
                                String,
                                String,
                                bool,
                                bool,
                            )>(current, &mut *conn)
                            .await
                            .map_err(PersistenceError::from)?;

                            let public_name = data
                                .model_name
                                .clone()
                                .unwrap_or_else(|| current_public_name.clone());
                            let upstream_model_name = match data.real_model_name.clone() {
                                Some(Some(value)) => value,
                                Some(None) => public_name.clone(),
                                None => current_upstream_name.clone(),
                            };
                            let upstream_model_name =
                                cyder_domain::model::normalize_initial_upstream_name(
                                    &public_name,
                                    Some(&upstream_model_name),
                                )
                                .map_err(|error| {
                                    PersistenceError::ParamInvalid(Some(error.to_string()))
                                })?;
                            let is_enabled = data.is_enabled.unwrap_or(current_enabled);
                            let direct_access_enabled = data
                                .is_direct_access_enabled
                                .unwrap_or(current_direct_access);
                            let execution_changed = public_name != current_public_name
                                || upstream_model_name != current_upstream_name
                                || is_enabled != current_enabled
                                || direct_access_enabled != current_direct_access;
                            let current_billing_mode_domain: BillingMode =
                                current_billing_mode.into();
                            let billing_mode_domain = data
                                .billing_mode
                                .clone()
                                .unwrap_or_else(|| current_billing_mode_domain.clone());
                            let governance_changed =
                                billing_mode_domain != current_billing_mode_domain;
                            let billing_mode = DbBillingMode::from(billing_mode_domain);
                            if !execution_changed && !governance_changed {
                                return Ok(());
                            }
                            let next_revision = revision.checked_add(1).ok_or_else(|| {
                                PersistenceError::ParamInvalid(Some(
                                    "model revision overflow".to_string(),
                                ))
                            })?;
                            let next_version_no = if execution_changed {
                                Some(version_no.checked_add(1).ok_or_else(|| {
                                    PersistenceError::ParamInvalid(Some(
                                        "model version number overflow".to_string(),
                                    ))
                                })?)
                            } else {
                                None
                            };
                            let current_version_id = if execution_changed {
                                new_version_id
                            } else {
                                diesel_async::RunQueryDsl::first::<i64>(
                                    model::table
                                        .filter(model::dsl::id.eq(id_value))
                                        .select(model::dsl::current_version_id),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?
                            };
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    model::table
                                        .filter(model::dsl::id.eq(id_value))
                                        .filter(model::dsl::revision.eq(revision))
                                        .filter(model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    model::dsl::current_version_id.eq(current_version_id),
                                    model::dsl::current_public_name.eq(&public_name),
                                    model::dsl::billing_mode.eq(billing_mode),
                                    model::dsl::revision.eq(next_revision),
                                    model::dsl::updated_at.eq(current_time),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if affected != 1 {
                                return Err(PersistenceError::DatabaseFatal(Some(
                                    "model revision changed during update".to_string(),
                                )));
                            }
                            if let Some(next_version_no) = next_version_no {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(model_version::table).values((
                                        model_version::dsl::id.eq(new_version_id),
                                        model_version::dsl::model_id.eq(id_value),
                                        model_version::dsl::provider_id.eq(provider_id),
                                        model_version::dsl::version_no.eq(next_version_no),
                                        model_version::dsl::public_name.eq(&public_name),
                                        model_version::dsl::upstream_model_name
                                            .eq(&upstream_model_name),
                                        model_version::dsl::is_enabled.eq(is_enabled),
                                        model_version::dsl::direct_access_enabled
                                            .eq(direct_access_enabled),
                                        model_version::dsl::created_at.eq(current_time),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                            }
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await?;
        Self::get_by_id(database, id_value).await
    }

    pub async fn delete_with_dependents(
        database: &DatabaseRuntime,
        id_value: i64,
    ) -> Result<ModelDeleteResult, ModelDeleteError> {
        let current_time = Utc::now().timestamp_millis();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let query = diesel::update(
                                model::table
                                    .filter(model::dsl::id.eq(id_value))
                                    .filter(model::dsl::deleted_at.is_null()),
                            )
                            .set((
                                model::dsl::deleted_at.eq(current_time),
                                model::dsl::updated_at.eq(current_time),
                            ));
                            let updated = diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to delete model {}: {}",
                                        id_value, error
                                    )))
                                })?;
                            if updated == 0 {
                                return Ok(ModelDeleteResult {
                                    updated,
                                    affected_rate_card_ids: Vec::new(),
                                });
                            }
                            let logical_model_ids =
                                diesel_async::RunQueryDsl::load::<i64>(
                                    logical_model::table
                                        .inner_join(logical_model_version::table.on(
                                            logical_model_version::dsl::id.eq(
                                                logical_model::dsl::current_version_id,
                                            ),
                                        ))
                                        .filter(
                                            logical_model_version::dsl::target_model_id.eq(id_value),
                                        )
                                        .filter(logical_model::dsl::deleted_at.is_null())
                                        .select(logical_model::dsl::id)
                                        .order(logical_model::dsl::id.asc()),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to load active Logical Model references for Model {}: {}",
                                        id_value, error
                                    )))
                                })?;
                            if !logical_model_ids.is_empty() {
                                return Err(ModelDeleteError::LogicalModelReferences {
                                    model_id: id_value,
                                    logical_model_ids,
                                });
                            }
                            let affected_rate_card_ids =
                                diesel_async::RunQueryDsl::first::<Option<i64>>(
                                    model::table
                                        .filter(model::dsl::id.eq(id_value))
                                        .select(model::dsl::current_rate_card_id),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?
                                .into_iter()
                                .collect();
                            Ok(ModelDeleteResult {
                                updated,
                                affected_rate_card_ids,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn list_by_provider_id(
        database: &DatabaseRuntime,
        provider_id_val: i64,
    ) -> DbResult<Vec<Model>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = model::table
                            .inner_join(
                                model_version::table
                                    .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                            )
                            .filter(
                                model::dsl::provider_id
                                    .eq(provider_id_val)
                                    .and(model::dsl::deleted_at.is_null()),
                            )
                            .order(model::dsl::created_at.desc())
                            .select(model_projection!());
                        diesel_async::RunQueryDsl::load::<ModelDb>(query, &mut **conn)
                            .await
                            .map(|rows| rows.into_iter().map(ModelDb::from_db).collect())
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to list models for provider {}: {}",
                                    provider_id_val, error
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn get_detail_by_id(
        database: &DatabaseRuntime,
        model_id_val: i64,
    ) -> DbResult<StoredModelDetail> {
        let model = Self::get_by_id(database, model_id_val).await?;
        let request_patch_variants =
            RequestPatchVariantRepository::list_by_model_ids(database, &[model_id_val]).await?;
        Ok(StoredModelDetail {
            model,
            request_patch_variants,
        })
    }

    pub async fn list_summary(database: &DatabaseRuntime) -> DbResult<Vec<ModelSummaryItem>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = model::table
                            .inner_join(
                                provider::table.on(provider::dsl::id.eq(model::dsl::provider_id)),
                            )
                            .inner_join(
                                model_version::table
                                    .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                            )
                            .inner_join(provider_version::table.on(
                                provider_version::dsl::id.eq(provider::dsl::current_version_id),
                            ))
                            .filter(provider::dsl::deleted_at.is_null())
                            .filter(model::dsl::deleted_at.is_null())
                            .order((
                                provider::dsl::current_name.asc(),
                                model::dsl::current_public_name.asc(),
                            ))
                            .select((
                                model::dsl::id,
                                model::dsl::provider_id,
                                model::dsl::current_version_id,
                                model::dsl::revision,
                                provider::dsl::provider_key,
                                provider_version::dsl::name,
                                model_version::dsl::public_name,
                                model_version::dsl::upstream_model_name,
                                model::dsl::model_kind,
                                model::dsl::billing_mode,
                                model_version::dsl::is_enabled,
                                model_version::dsl::direct_access_enabled,
                            ));
                        let rows = diesel_async::RunQueryDsl::load::<(
                            i64,
                            i64,
                            i64,
                            i64,
                            String,
                            String,
                            String,
                            String,
                            DbModelKind,
                            DbBillingMode,
                            bool,
                            bool,
                        )>(query, &mut **conn)
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to list model summaries: {}",
                                error
                            )))
                        })?;
                        Ok(rows
                            .into_iter()
                            .map(
                                |(
                                    id,
                                    provider_id,
                                    current_version_id,
                                    revision,
                                    provider_key,
                                    provider_name,
                                    model_name,
                                    real_model_name,
                                    model_kind,
                                    billing_mode,
                                    is_enabled,
                                    is_direct_access_enabled,
                                )| ModelSummaryItem {
                                    id,
                                    provider_id,
                                    current_version_id,
                                    revision,
                                    provider_key,
                                    provider_name,
                                    model_name,
                                    real_model_name: Some(real_model_name),
                                    model_kind: model_kind.into(),
                                    billing_mode: billing_mode.into(),
                                    is_enabled,
                                    is_direct_access_enabled,
                                },
                            )
                            .collect())
                    })
                })
            })
            .await
    }

    /// Creates a Provider-owned model and its immutable initial version.
    pub async fn create(
        database: &DatabaseRuntime,
        provider_id_val: i64,
        model_name_val: &str,
        real_model_name_val: Option<&str>,
        model_kind_val: ModelKind,
        billing_mode_val: BillingMode,
        is_enabled_val: bool,
    ) -> DbResult<Model> {
        let now = Utc::now().timestamp_millis();
        let model_id = database.id_generator().generate_id();
        let upstream_model_name = cyder_domain::model::normalize_initial_upstream_name(
            model_name_val,
            real_model_name_val,
        )
        .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let aggregate = cyder_domain::model::VersionedModelAggregate {
            root: cyder_domain::model::ModelRoot {
                id: model_id,
                provider_id: provider_id_val,
                current_version_id: model_id,
                current_public_name: model_name_val.to_owned(),
                model_kind: model_kind_val,
                billing_mode: billing_mode_val,
                current_rate_card_id: None,
                revision: 0,
                deleted_at: None,
                created_at: now,
                updated_at: now,
            },
            current: cyder_domain::model::ModelVersion {
                id: model_id,
                model_id,
                provider_id: provider_id_val,
                version_no: 1,
                public_name: model_name_val.to_owned(),
                upstream_model_name,
                is_enabled: is_enabled_val,
                direct_access_enabled: true,
                created_at: now,
            },
        };
        aggregate
            .validate()
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let owner = diesel_async::RunQueryDsl::first::<i64>(
                                provider::table
                                    .filter(provider::dsl::id.eq(provider_id_val))
                                    .filter(provider::dsl::deleted_at.is_null())
                                    .select(provider::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(PersistenceError::from)?;
                            if owner.is_none() {
                                return Err(PersistenceError::ParamInvalid(Some(
                                    "Model Provider is missing or deleted".into(),
                                )));
                            }
                            let root = &aggregate.root;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(model::table).values((
                                    model::dsl::id.eq(root.id),
                                    model::dsl::provider_id.eq(root.provider_id),
                                    model::dsl::current_version_id.eq(root.current_version_id),
                                    model::dsl::current_public_name.eq(&root.current_public_name),
                                    model::dsl::model_kind.eq(DbModelKind::from(root.model_kind)),
                                    model::dsl::billing_mode
                                        .eq(DbBillingMode::from(root.billing_mode)),
                                    model::dsl::current_rate_card_id.eq(None::<i64>),
                                    model::dsl::revision.eq(0_i64),
                                    model::dsl::created_at.eq(now),
                                    model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let version = &aggregate.current;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(model_version::table).values((
                                    model_version::dsl::id.eq(version.id),
                                    model_version::dsl::model_id.eq(version.model_id),
                                    model_version::dsl::provider_id.eq(version.provider_id),
                                    model_version::dsl::version_no.eq(1_i64),
                                    model_version::dsl::public_name.eq(&version.public_name),
                                    model_version::dsl::upstream_model_name
                                        .eq(&version.upstream_model_name),
                                    model_version::dsl::is_enabled.eq(version.is_enabled),
                                    model_version::dsl::direct_access_enabled
                                        .eq(version.direct_access_enabled),
                                    model_version::dsl::created_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            Ok::<(), PersistenceError>(())
                        })
                        .await
                    })
                })
            })
            .await?;
        Self::get_by_id(database, model_id).await
    }
}

#[cfg(test)]
mod tests;
