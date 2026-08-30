use std::collections::HashMap;

use chrono::Utc;
use diesel::prelude::*;

use crate::error::PersistenceError;
use crate::model::{ModelRepository, NewModel};
use crate::schema::db_enum::{DbBillingMode, DbModelKind};
use crate::{
    DbResult,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use cyder_domain::model::{
    Model, ModelSourceBinding, ModelSourceBindingInput, ModelSourceConfig, SourceBindingCandidate,
    validate_binding_sources,
};

macro_rules! binding_rows {
    ($module:ident, $schema:ident) => {
        pub(crate) mod $module {
            use super::*;
            use crate::$schema::model_source_binding;

            #[derive(Queryable, Selectable, Identifiable)]
            #[diesel(table_name = model_source_binding)]
            #[diesel(primary_key(model_id, source_id))]
            pub(crate) struct ModelSourceBindingDb {
                model_id: i64,
                source_id: i64,
                is_default: bool,
                created_at: i64,
                updated_at: i64,
            }

            impl ModelSourceBindingDb {
                pub(crate) fn from_db(self) -> ModelSourceBinding {
                    ModelSourceBinding {
                        model_id: self.model_id,
                        source_id: self.source_id,
                        is_default: self.is_default,
                        created_at: self.created_at,
                        updated_at: self.updated_at,
                    }
                }
            }
        }
    };
}

binding_rows!(_postgres_model, _postgres_schema);
binding_rows!(_sqlite_model, _sqlite_schema);

fn source_validation_error(message: impl Into<String>) -> PersistenceError {
    PersistenceError::ParamInvalid(Some(message.into()))
}

fn normalize_config(config: &ModelSourceConfig) -> DbResult<ModelSourceConfig> {
    config
        .normalized()
        .map_err(|error| source_validation_error(error.to_string()))
}

fn validate_loaded_sources(
    provider_id: i64,
    config: &ModelSourceConfig,
    source_rows: &[(i64, i64, Option<i64>)],
) -> DbResult<()> {
    let candidates = source_rows
        .iter()
        .map(
            |(source_id, provider_id, deleted_at)| SourceBindingCandidate {
                source_id: *source_id,
                provider_id: *provider_id,
                deleted: deleted_at.is_some(),
            },
        )
        .collect::<Vec<_>>();
    validate_binding_sources(provider_id, config, &candidates)
        .map_err(|error| source_validation_error(error.to_string()))
}

macro_rules! load_provider_status_async {
    ($conn:expr, $provider_id:expr) => {{
        let query = provider::table
            .filter(provider::dsl::id.eq($provider_id))
            .select((provider::dsl::id, provider::dsl::deleted_at));
        let provider_exists =
            diesel_async::RunQueryDsl::first::<(i64, Option<i64>)>(query, &mut *$conn)
                .await
                .optional()
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "failed to validate provider {}: {error}",
                        $provider_id
                    )))
                })?;
        match provider_exists {
            Some((_, None)) => Ok::<(), PersistenceError>(()),
            Some((_, Some(_))) => Err(PersistenceError::NotFound(Some(format!(
                "provider {} is deleted",
                $provider_id
            )))),
            None => Err(PersistenceError::NotFound(Some(format!(
                "provider {} not found",
                $provider_id
            )))),
        }
    }};
}

macro_rules! load_source_rows_async {
    ($conn:expr, $source_ids:expr) => {{
        if $source_ids.is_empty() {
            Ok::<Vec<(i64, i64, Option<i64>)>, PersistenceError>(Vec::new())
        } else {
            let query = upstream_source::table
                .filter(upstream_source::dsl::id.eq_any($source_ids))
                .select((
                    upstream_source::dsl::id,
                    upstream_source::dsl::provider_id,
                    upstream_source::dsl::deleted_at,
                ));
            diesel_async::RunQueryDsl::load::<(i64, i64, Option<i64>)>(query, &mut *$conn)
                .await
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "failed to load model source bindings: {error}"
                    )))
                })
        }
    }};
}

macro_rules! insert_model_source_bindings_async {
    ($conn:expr, $model_id:expr, $config:expr, $now:expr) => {{
        for binding in &$config.bindings {
            let query = diesel::insert_into(model_source_binding::table).values((
                model_source_binding::dsl::model_id.eq($model_id),
                model_source_binding::dsl::source_id.eq(binding.source_id),
                model_source_binding::dsl::is_default.eq(binding.is_default),
                model_source_binding::dsl::created_at.eq($now),
                model_source_binding::dsl::updated_at.eq($now),
            ));
            diesel_async::RunQueryDsl::execute(query, &mut *$conn)
                .await
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "failed to insert model source binding: {error}"
                    )))
                })?;
        }
        Ok::<(), PersistenceError>(())
    }};
}

pub struct ModelSourceBindingRepository;

impl ModelSourceBindingRepository {
    pub async fn create_model_with_config(
        database: &DatabaseRuntime,
        new_model: &NewModel,
        config: Option<&ModelSourceConfig>,
    ) -> DbResult<Model> {
        let effective_config = normalize_config(
            &config
                .cloned()
                .unwrap_or_else(ModelSourceConfig::inherit_all),
        )?;
        if new_model.source_selection_mode != effective_config.source_selection_mode {
            return Err(source_validation_error(
                "model source mode and source config mode must match",
            ));
        }
        let source_ids = effective_config
            .bindings
            .iter()
            .map(|binding| binding.source_id)
            .collect::<Vec<_>>();
        let new_model = new_model.clone();
        let model_id = new_model.id;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            load_provider_status_async!(conn, new_model.provider_id)?;
                            let source_rows = load_source_rows_async!(conn, &source_ids)?;
                            validate_loaded_sources(
                                new_model.provider_id,
                                &effective_config,
                                &source_rows,
                            )?;
                            let query = diesel::insert_into(model::table).values((
                                model::dsl::id.eq(new_model.id),
                                model::dsl::provider_id.eq(new_model.provider_id),
                                model::dsl::model_name.eq(new_model.model_name),
                                model::dsl::real_model_name.eq(new_model.real_model_name),
                                model::dsl::model_kind.eq(DbModelKind::from(new_model.model_kind)),
                                model::dsl::source_selection_mode
                                    .eq(new_model.source_selection_mode),
                                model::dsl::billing_mode
                                    .eq(DbBillingMode::from(new_model.billing_mode)),
                                model::dsl::is_enabled.eq(new_model.is_enabled),
                                model::dsl::is_direct_access_enabled
                                    .eq(new_model.is_direct_access_enabled),
                                model::dsl::created_at.eq(new_model.created_at),
                                model::dsl::updated_at.eq(new_model.updated_at),
                            ));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "failed to create model with source config: {error}"
                                    )))
                                })?;
                            insert_model_source_bindings_async!(
                                conn,
                                model_id,
                                effective_config,
                                new_model.created_at
                            )?;
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await?;
        ModelRepository::get_by_id(database, model_id).await
    }

    pub async fn replace_for_model(
        database: &DatabaseRuntime,
        model_id_value: i64,
        config: &ModelSourceConfig,
    ) -> DbResult<ModelSourceConfig> {
        let normalized = normalize_config(config)?;
        let source_ids = normalized
            .bindings
            .iter()
            .map(|binding| binding.source_id)
            .collect::<Vec<_>>();
        let now = Utc::now().timestamp_millis();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let query = model::table
                                .filter(model::dsl::id.eq(model_id_value))
                                .select((model::dsl::provider_id, model::dsl::deleted_at));
                            let (provider_id, deleted_at) = diesel_async::RunQueryDsl::first::<(
                            i64,
                            Option<i64>,
                        )>(
                            query, &mut *conn
                        )
                        .await
                        .optional()
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to load model {} for source config replacement: {error}",
                                model_id_value
                            )))
                        })?
                        .ok_or_else(|| {
                            PersistenceError::NotFound(Some(format!(
                                "model {} not found",
                                model_id_value
                            )))
                        })?;
                            if deleted_at.is_some() {
                                return Err(PersistenceError::NotFound(Some(format!(
                                    "model {} is deleted",
                                    model_id_value
                                ))));
                            }
                            load_provider_status_async!(conn, provider_id)?;
                            let source_rows = load_source_rows_async!(conn, &source_ids)?;
                            validate_loaded_sources(provider_id, &normalized, &source_rows)?;
                            let query = diesel::delete(
                                model_source_binding::table
                                    .filter(model_source_binding::dsl::model_id.eq(model_id_value)),
                            );
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "failed to clear model {} source bindings: {error}",
                                        model_id_value
                                    )))
                                })?;
                            let query = diesel::update(
                                model::table.filter(model::dsl::id.eq(model_id_value)),
                            )
                            .set((
                                model::dsl::source_selection_mode
                                    .eq(normalized.source_selection_mode.clone()),
                                model::dsl::updated_at.eq(now),
                            ));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "failed to update model {} source selection mode: {error}",
                                        model_id_value
                                    )))
                                })?;
                            insert_model_source_bindings_async!(
                                conn,
                                model_id_value,
                                normalized,
                                now
                            )?;
                            Ok(normalized)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn get_config(
        database: &DatabaseRuntime,
        model_id_value: i64,
    ) -> DbResult<ModelSourceConfig> {
        let model = ModelRepository::get_by_id(database, model_id_value).await?;
        let bindings = Self::list_visible_by_model_id(database, model_id_value).await?;
        Ok(ModelSourceConfig {
            source_selection_mode: model.source_selection_mode,
            bindings: bindings
                .into_iter()
                .map(|binding| ModelSourceBindingInput {
                    source_id: binding.source_id,
                    is_default: binding.is_default,
                })
                .collect(),
        })
    }

    #[cfg(test)]
    pub async fn list_all_by_model_id(
        database: &DatabaseRuntime,
        model_id_value: i64,
    ) -> DbResult<Vec<ModelSourceBinding>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = model_source_binding::table
                            .filter(model_source_binding::dsl::model_id.eq(model_id_value))
                            .order(model_source_binding::dsl::source_id.asc())
                            .select(ModelSourceBindingDb::as_select());
                        diesel_async::RunQueryDsl::load::<ModelSourceBindingDb>(query, &mut **conn)
                            .await
                            .map(|rows| {
                                rows.into_iter()
                                    .map(ModelSourceBindingDb::from_db)
                                    .collect()
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to load all source bindings for model {}: {error}",
                                    model_id_value
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn list_visible_by_model_id(
        database: &DatabaseRuntime,
        model_id_value: i64,
    ) -> DbResult<Vec<ModelSourceBinding>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = model_source_binding::table
                            .inner_join(upstream_source::table.on(
                                upstream_source::dsl::id.eq(model_source_binding::dsl::source_id),
                            ))
                            .filter(
                                model_source_binding::dsl::model_id
                                    .eq(model_id_value)
                                    .and(upstream_source::dsl::deleted_at.is_null()),
                            )
                            .order(model_source_binding::dsl::source_id.asc())
                            .select(ModelSourceBindingDb::as_select());
                        let result: Result<Vec<ModelSourceBindingDb>, diesel::result::Error> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn).await;
                        result
                            .map(|rows| {
                                rows.into_iter()
                                    .map(ModelSourceBindingDb::from_db)
                                    .collect()
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to load visible source bindings for model {}: {error}",
                                    model_id_value
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn list_visible_by_model_ids(
        database: &DatabaseRuntime,
        model_ids: &[i64],
    ) -> DbResult<HashMap<i64, Vec<ModelSourceBinding>>> {
        if model_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let model_ids = model_ids.to_vec();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = model_source_binding::table
                            .inner_join(upstream_source::table.on(
                                upstream_source::dsl::id.eq(model_source_binding::dsl::source_id),
                            ))
                            .filter(
                                model_source_binding::dsl::model_id
                                    .eq_any(&model_ids)
                                    .and(upstream_source::dsl::deleted_at.is_null()),
                            )
                            .order((
                                model_source_binding::dsl::model_id.asc(),
                                model_source_binding::dsl::source_id.asc(),
                            ))
                            .select(ModelSourceBindingDb::as_select());
                        let rows: Vec<ModelSourceBindingDb> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "failed to load visible source bindings for models: {error}"
                                    )))
                                })?;

                        let mut grouped = HashMap::new();
                        for row in rows {
                            let row = row.from_db();
                            grouped
                                .entry(row.model_id)
                                .or_insert_with(Vec::new)
                                .push(row);
                        }
                        Ok(grouped)
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests;
