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

use serde::Serialize;

#[derive(Deserialize, Debug, Clone)]
pub struct NewModel {
    pub id: i64,
    pub provider_id: i64,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub source_selection_mode: String,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
    pub is_direct_access_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Deserialize, Debug, Default, Clone)]
pub struct UpdateModelData {
    pub model_name: Option<String>,
    pub real_model_name: Option<Option<String>>, // Allow setting to NULL
    pub billing_mode: Option<BillingMode>,
    pub is_enabled: Option<bool>,
    pub is_direct_access_enabled: Option<bool>,
}

macro_rules! model_rows {
    ($module:ident, $schema:ident) => {
        pub(crate) mod $module {
            use super::*;
            use crate::$schema::model;

            #[derive(Queryable, Selectable, Identifiable)]
            #[diesel(table_name = model)]
            pub(crate) struct ModelDb {
                id: i64,
                provider_id: i64,
                model_name: String,
                real_model_name: Option<String>,
                #[diesel(deserialize_as = crate::schema::db_enum::DbModelKind)]
                model_kind: ModelKind,
                source_selection_mode: String,
                #[diesel(deserialize_as = crate::schema::db_enum::DbBillingMode)]
                billing_mode: BillingMode,
                deleted_at: Option<i64>,
                is_enabled: bool,
                is_direct_access_enabled: bool,
                created_at: i64,
                updated_at: i64,
            }

            #[derive(Insertable)]
            #[diesel(table_name = model)]
            pub(crate) struct NewModelDb {
                id: i64,
                provider_id: i64,
                model_name: String,
                real_model_name: Option<String>,
                #[diesel(serialize_as = crate::schema::db_enum::DbModelKind)]
                model_kind: ModelKind,
                source_selection_mode: String,
                #[diesel(serialize_as = crate::schema::db_enum::DbBillingMode)]
                billing_mode: BillingMode,
                is_enabled: bool,
                is_direct_access_enabled: bool,
                created_at: i64,
                updated_at: i64,
            }

            #[derive(AsChangeset)]
            #[diesel(table_name = model)]
            pub(crate) struct UpdateModelDataDb {
                model_name: Option<String>,
                real_model_name: Option<Option<String>>,
                #[diesel(serialize_as = crate::schema::db_enum::DbBillingMode)]
                billing_mode: Option<BillingMode>,
                is_enabled: Option<bool>,
                is_direct_access_enabled: Option<bool>,
            }

            impl ModelDb {
                pub(crate) fn from_db(self) -> Model {
                    Model {
                        id: self.id,
                        provider_id: self.provider_id,
                        model_name: self.model_name,
                        real_model_name: self.real_model_name,
                        model_kind: self.model_kind,
                        source_selection_mode: self.source_selection_mode,
                        billing_mode: self.billing_mode,
                        deleted_at: self.deleted_at,
                        is_enabled: self.is_enabled,
                        is_direct_access_enabled: self.is_direct_access_enabled,
                        created_at: self.created_at,
                        updated_at: self.updated_at,
                    }
                }
            }

            impl NewModelDb {
                pub(crate) fn to_db(value: &NewModel) -> Self {
                    Self {
                        id: value.id,
                        provider_id: value.provider_id,
                        model_name: value.model_name.clone(),
                        real_model_name: value.real_model_name.clone(),
                        model_kind: value.model_kind,
                        source_selection_mode: value.source_selection_mode.clone(),
                        billing_mode: value.billing_mode,
                        is_enabled: value.is_enabled,
                        is_direct_access_enabled: value.is_direct_access_enabled,
                        created_at: value.created_at,
                        updated_at: value.updated_at,
                    }
                }
            }

            impl UpdateModelDataDb {
                pub(crate) fn to_db(value: &UpdateModelData) -> Self {
                    Self {
                        model_name: value.model_name.clone(),
                        real_model_name: value.real_model_name.clone(),
                        billing_mode: value.billing_mode,
                        is_enabled: value.is_enabled,
                        is_direct_access_enabled: value.is_direct_access_enabled,
                    }
                }
            }
        }
    };
}

model_rows!(_postgres_model, _postgres_schema);
model_rows!(_sqlite_model, _sqlite_schema);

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
                            .filter(
                                model::dsl::model_name
                                    .eq(&model_name_val)
                                    .and(model::dsl::provider_id.eq(provider_id_val))
                                    .and(model::dsl::deleted_at.is_null()),
                            )
                            .select(ModelDb::as_select());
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
                            .filter(
                                model::dsl::id
                                    .eq(id_value)
                                    .and(model::dsl::deleted_at.is_null()),
                            )
                            .filter(provider::dsl::deleted_at.is_null())
                            .select(ModelDb::as_select());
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
                            .filter(provider::dsl::deleted_at.is_null())
                            .filter(model::dsl::deleted_at.is_null())
                            .order(model::dsl::created_at.desc())
                            .select(ModelDb::as_select());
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

    pub async fn create_with_source_config(
        database: &DatabaseRuntime,
        provider_id_val: i64,
        model_name_val: &str,
        real_model_name_val: Option<&str>,
        model_kind_val: ModelKind,
        billing_mode_val: BillingMode,
        is_enabled_val: bool,
        source_config: Option<&cyder_domain::model::ModelSourceConfig>,
    ) -> DbResult<Model> {
        let now = Utc::now().timestamp_millis();
        let source_selection_mode = source_config
            .map(|config| config.source_selection_mode.clone())
            .unwrap_or_else(|| "INHERIT_ALL".to_string());
        let new_model = NewModel {
            id: database.id_generator().generate_id(),
            provider_id: provider_id_val,
            model_name: model_name_val.to_string(),
            real_model_name: real_model_name_val.map(str::to_string),
            model_kind: model_kind_val,
            source_selection_mode,
            billing_mode: billing_mode_val,
            is_enabled: is_enabled_val,
            is_direct_access_enabled: true,
            created_at: now,
            updated_at: now,
        };
        crate::model_source_binding::ModelSourceBindingRepository::create_model_with_config(
            database,
            &new_model,
            source_config,
        )
        .await
    }

    pub async fn update(
        database: &DatabaseRuntime,
        id_value: i64,
        data: &UpdateModelData,
    ) -> DbResult<Model> {
        let current_time = Utc::now().timestamp_millis();
        let data = data.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(model::table.find(id_value))
                            .set((
                                UpdateModelDataDb::to_db(&data),
                                model::dsl::updated_at.eq(current_time),
                            ))
                            .returning(ModelDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ModelDb>(query, &mut **conn)
                            .await
                            .map(ModelDb::from_db)
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to update model {}: {}",
                                    id_value, error
                                )))
                            })
                    })
                })
            })
            .await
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
                                model::dsl::is_enabled.eq(false),
                                model::dsl::is_direct_access_enabled.eq(false),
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
                                        .filter(
                                            logical_model::dsl::target_model_id.eq(id_value),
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
                            let affected_rate_card_ids = diesel_async::RunQueryDsl::load::<i64>(
                                model_rate_card_binding::table
                                    .filter(model_rate_card_binding::dsl::model_id.eq(id_value))
                                    .select(model_rate_card_binding::dsl::rate_card_id),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load Rate Card bindings for deleted model {}: {}",
                                    id_value, error
                                )))
                            })?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    model_rate_card_binding::table.filter(
                                        model_rate_card_binding::dsl::model_id.eq(id_value),
                                    ),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to delete Rate Card bindings for model {}: {}",
                                    id_value, error
                                )))
                            })?;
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
                            .filter(
                                model::dsl::provider_id
                                    .eq(provider_id_val)
                                    .and(model::dsl::deleted_at.is_null()),
                            )
                            .order(model::dsl::created_at.desc())
                            .select(ModelDb::as_select());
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
                            .filter(provider::dsl::deleted_at.is_null())
                            .filter(model::dsl::deleted_at.is_null())
                            .order((provider::dsl::name.asc(), model::dsl::model_name.asc()))
                            .select((
                                model::dsl::id,
                                model::dsl::provider_id,
                                provider::dsl::provider_key,
                                provider::dsl::name,
                                model::dsl::model_name,
                                model::dsl::real_model_name,
                                model::dsl::model_kind,
                                model::dsl::source_selection_mode,
                                model::dsl::billing_mode,
                                model::dsl::is_enabled,
                                model::dsl::is_direct_access_enabled,
                            ));
                        let rows = diesel_async::RunQueryDsl::load::<(
                            i64,
                            i64,
                            String,
                            String,
                            String,
                            Option<String>,
                            DbModelKind,
                            String,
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
                                    provider_key,
                                    provider_name,
                                    model_name,
                                    real_model_name,
                                    model_kind,
                                    source_selection_mode,
                                    billing_mode,
                                    is_enabled,
                                    is_direct_access_enabled,
                                )| ModelSummaryItem {
                                    id,
                                    provider_id,
                                    provider_key,
                                    provider_name,
                                    model_name,
                                    real_model_name,
                                    model_kind: model_kind.into(),
                                    source_selection_mode,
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

    /// Creates a new model record.
    pub async fn create(
        database: &DatabaseRuntime,
        provider_id_val: i64,
        model_name_val: &str,
        real_model_name_val: Option<&str>,
        model_kind_val: ModelKind,
        billing_mode_val: BillingMode,
        is_enabled_val: bool,
    ) -> DbResult<Model> {
        Self::create_with_source_config(
            database,
            provider_id_val,
            model_name_val,
            real_model_name_val,
            model_kind_val,
            billing_mode_val,
            is_enabled_val,
            None,
        )
        .await
    }
}

#[cfg(test)]
mod tests;
