use std::collections::HashMap;

use chrono::Utc;
use diesel::prelude::*;
use serde::Serialize;
use thiserror::Error;

use crate::error::PersistenceError;
use crate::logical_public_name::{
    LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError,
    logical_public_name_transaction, upsert_impact_precondition, validate_final_state,
    validate_projected_final_state, verify_impact_contract_version, verify_impact_fingerprint,
};
use crate::model::{ModelRepository, NewModel};
use crate::schema::db_enum::{DbBillingMode, DbModelKind};
use crate::{
    DbResult,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use cyder_domain::logical_model::{
    LogicalPublicNameBindingState, LogicalPublicNameImpactFingerprint,
    LogicalPublicNameImpactOperation, LogicalPublicNameImpactPrecondition,
    LogicalPublicNameImpactRoot, LogicalPublicNameImpactRootKind, LogicalPublicNameImpactV1,
    LogicalPublicNameRegistry,
};
use cyder_domain::model::{
    Model, ModelSourceBinding, ModelSourceBindingInput, ModelSourceConfig, SourceBindingCandidate,
    validate_binding_sources,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelSourceConfigMutationPreview {
    pub source_config: ModelSourceConfig,
    pub public_name_impact: LogicalPublicNameImpactV1,
    pub state_fingerprint: LogicalPublicNameImpactFingerprint,
}

#[derive(Debug, Error)]
pub enum ModelSourceConfigMutationError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    PublicName(#[from] LogicalPublicNameRepositoryError),
    #[error("Model {model_id} Source Config replacement requires Preview/Apply")]
    PreviewRequired { model_id: i64 },
}

impl From<diesel::result::Error> for ModelSourceConfigMutationError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("Model Source Config transaction", source)
    }
}

fn db_error(
    operation: &'static str,
    source: diesel::result::Error,
) -> ModelSourceConfigMutationError {
    ModelSourceConfigMutationError::PublicName(LogicalPublicNameRepositoryError::Database {
        operation,
        source,
    })
}

fn build_model_source_config_impact(
    before: &LogicalPublicNameDatabaseSnapshot,
    model_id: i64,
    config: &ModelSourceConfig,
) -> Result<LogicalPublicNameImpactV1, ModelSourceConfigMutationError> {
    let mut after = before.clone();
    let target = after
        .state
        .target_models
        .iter_mut()
        .find(|target| target.model_id == model_id)
        .ok_or_else(|| PersistenceError::NotFound(Some(format!("model {model_id} not found"))))?;
    target.source_selection_mode = config.source_selection_mode.clone();
    after
        .state
        .bindings
        .retain(|binding| binding.model_id != model_id);
    after
        .state
        .bindings
        .extend(
            config
                .bindings
                .iter()
                .map(|binding| LogicalPublicNameBindingState {
                    model_id,
                    source_id: binding.source_id,
                }),
        );
    after.registry = LogicalPublicNameRegistry::build(&after.state);

    let affected_logical_model_ids = before
        .state
        .logical_models
        .iter()
        .filter(|logical| !logical.deleted && logical.target_model_id == model_id)
        .map(|logical| logical.logical_model_id)
        .collect::<Vec<_>>();
    let mut affected_source_ids = std::collections::BTreeSet::new();
    let mut affected_variant_ids = std::collections::BTreeSet::new();
    for family in before
        .registry
        .families
        .iter()
        .chain(after.registry.families.iter())
        .filter(|family| affected_logical_model_ids.contains(&family.logical_model_id))
    {
        affected_source_ids.extend(family.declared_source_ids.iter().copied());
        for provenance in family.entries.iter().flat_map(|entry| &entry.provenance) {
            affected_source_ids.insert(provenance.source_id);
            affected_variant_ids.insert(provenance.variant_id);
        }
    }
    affected_source_ids.extend(config.bindings.iter().map(|binding| binding.source_id));
    let root = LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::Model,
        id: model_id,
        affected_logical_model_ids,
        affected_source_ids: affected_source_ids.into_iter().collect(),
        affected_variant_ids: affected_variant_ids.into_iter().collect(),
    };
    validate_final_state(&root, before, &after)?;
    Ok(before.build_impact(
        LogicalPublicNameImpactOperation::ModelSourceConfigReplace,
        root,
        &after,
    )?)
}

#[derive(Queryable)]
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

mod _postgres_model {}
mod _sqlite_model {}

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
    ($conn:expr, $model_version_id:expr, $provider_id:expr, $config:expr) => {{
        for binding in &$config.bindings {
            let query = diesel::insert_into(model_version_source_binding::table).values((
                model_version_source_binding::dsl::model_version_id.eq($model_version_id),
                model_version_source_binding::dsl::provider_id.eq($provider_id),
                model_version_source_binding::dsl::source_id.eq(binding.source_id),
                model_version_source_binding::dsl::is_default.eq(binding.is_default),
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

macro_rules! augment_model_source_preconditions_async {
    ($conn:expr, $snapshot:expr, $model_id:expr, $requested_source_ids:expr) => {{
        let query = model::table
            .inner_join(
                model_version::table.on(model_version::dsl::id.eq(model::dsl::current_version_id)),
            )
            .filter(model::dsl::id.eq($model_id))
            .select((
                model::dsl::provider_id,
                model_version::dsl::source_selection_mode,
                model::dsl::deleted_at,
                model::dsl::updated_at,
            ));
        let (provider_id, source_selection_mode, deleted_at, updated_at) =
            diesel_async::RunQueryDsl::first::<(i64, String, Option<i64>, i64)>(query, &mut *$conn)
                .await
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "failed to load Model Source Config fingerprint root: {error}"
                    )))
                })?;
        upsert_impact_precondition(
            $snapshot,
            LogicalPublicNameImpactPrecondition::TargetModel {
                id: $model_id,
                provider_id,
                source_selection_mode,
                updated_at,
                deleted: deleted_at.is_some(),
            },
        );
        let query = model_version_source_binding::table
            .inner_join(
                model::table.on(model::dsl::current_version_id
                    .eq(model_version_source_binding::dsl::model_version_id)),
            )
            .filter(model::dsl::id.eq($model_id))
            .select((
                model::dsl::id,
                model_version_source_binding::dsl::source_id,
                model_version_source_binding::dsl::is_default,
                model::dsl::updated_at,
            ));
        let binding_rows =
            diesel_async::RunQueryDsl::load::<(i64, i64, bool, i64)>(query, &mut *$conn)
                .await
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "failed to load Model Source Config binding fingerprint: {error}"
                    )))
                })?;
        let mut source_ids = binding_rows
            .iter()
            .map(|(_, source_id, _, _)| *source_id)
            .chain($requested_source_ids.iter().copied())
            .collect::<std::collections::BTreeSet<_>>();
        for (model_id, source_id, is_default, updated_at) in binding_rows {
            upsert_impact_precondition(
                $snapshot,
                LogicalPublicNameImpactPrecondition::ModelSourceBinding {
                    model_id,
                    source_id,
                    is_default,
                    updated_at,
                },
            );
        }
        if !source_ids.is_empty() {
            let query = upstream_source::table
                .inner_join(upstream_source_version::table.on(
                    upstream_source_version::dsl::id.eq(upstream_source::dsl::current_version_id),
                ))
                .filter(upstream_source::dsl::id.eq_any(source_ids.iter().copied()))
                .select((
                    upstream_source::dsl::id,
                    upstream_source::dsl::provider_id,
                    upstream_source_version::dsl::is_enabled,
                    upstream_source::dsl::deleted_at,
                    upstream_source::dsl::updated_at,
                ));
            let source_rows =
                diesel_async::RunQueryDsl::load::<(i64, i64, bool, Option<i64>, i64)>(
                    query,
                    &mut *$conn,
                )
                .await
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "failed to load Model Source Config Source fingerprint: {error}"
                    )))
                })?;
            for (id, provider_id, enabled, deleted_at, updated_at) in source_rows {
                upsert_impact_precondition(
                    $snapshot,
                    LogicalPublicNameImpactPrecondition::Source {
                        id,
                        provider_id,
                        enabled,
                        updated_at,
                        deleted: deleted_at.is_some(),
                    },
                );
                source_ids.remove(&id);
            }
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
                                model::dsl::current_version_id.eq(new_model.id),
                                model::dsl::current_public_name.eq(&new_model.model_name),
                                model::dsl::model_kind.eq(DbModelKind::from(new_model.model_kind)),
                                model::dsl::billing_mode
                                    .eq(DbBillingMode::from(new_model.billing_mode)),
                                model::dsl::current_rate_card_id.eq(None::<i64>),
                                model::dsl::revision.eq(0_i64),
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
                            let query = diesel::insert_into(model_version::table).values((
                                model_version::dsl::id.eq(new_model.id),
                                model_version::dsl::model_id.eq(new_model.id),
                                model_version::dsl::provider_id.eq(new_model.provider_id),
                                model_version::dsl::version_no.eq(1_i64),
                                model_version::dsl::public_name.eq(&new_model.model_name),
                                model_version::dsl::upstream_model_name.eq(new_model
                                    .real_model_name
                                    .as_deref()
                                    .unwrap_or(&new_model.model_name)),
                                model_version::dsl::source_selection_mode
                                    .eq(&new_model.source_selection_mode),
                                model_version::dsl::is_enabled.eq(new_model.is_enabled),
                                model_version::dsl::direct_access_enabled
                                    .eq(new_model.is_direct_access_enabled),
                                model_version::dsl::created_at.eq(new_model.created_at),
                            ));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "failed to create initial model version: {error}"
                                    )))
                                })?;
                            insert_model_source_bindings_async!(
                                conn,
                                model_id,
                                new_model.provider_id,
                                effective_config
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
        _database: &DatabaseRuntime,
        model_id_value: i64,
        _config: &ModelSourceConfig,
    ) -> Result<ModelSourceConfig, ModelSourceConfigMutationError> {
        Err(ModelSourceConfigMutationError::PreviewRequired {
            model_id: model_id_value,
        })
    }

    pub async fn preview_replace_for_model(
        database: &DatabaseRuntime,
        model_id_value: i64,
        config: &ModelSourceConfig,
    ) -> Result<ModelSourceConfigMutationPreview, ModelSourceConfigMutationError> {
        let normalized = normalize_config(config)?;
        let source_ids = normalized
            .bindings
            .iter()
            .map(|binding| binding.source_id)
            .collect::<Vec<_>>();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let mut before = load_public_names!();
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
                                )))
                                .into());
                            }
                            load_provider_status_async!(conn, provider_id)?;
                            let source_rows = load_source_rows_async!(conn, &source_ids)?;
                            validate_loaded_sources(provider_id, &normalized, &source_rows)?;
                            augment_model_source_preconditions_async!(
                                conn,
                                &mut before,
                                model_id_value,
                                &source_ids
                            )?;
                            let public_name_impact = build_model_source_config_impact(
                                &before,
                                model_id_value,
                                &normalized,
                            )?;
                            let state_fingerprint = public_name_impact
                                .fingerprint()
                                .map_err(LogicalPublicNameRepositoryError::from)?;
                            Ok(ModelSourceConfigMutationPreview {
                                source_config: normalized,
                                public_name_impact,
                                state_fingerprint,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn apply_replace_for_model(
        database: &DatabaseRuntime,
        model_id_value: i64,
        config: &ModelSourceConfig,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<ModelSourceConfig, ModelSourceConfigMutationError> {
        let normalized = normalize_config(config)?;
        let source_ids = normalized
            .bindings
            .iter()
            .map(|binding| binding.source_id)
            .collect::<Vec<_>>();
        let now = Utc::now().timestamp_millis();
        let new_version_id = database.id_generator().generate_id();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            verify_impact_contract_version(contract_version)?;
                            let mut before = load_public_names!();
                            let query = model::table
                                .filter(model::dsl::id.eq(model_id_value))
                                .select((model::dsl::provider_id, model::dsl::deleted_at));
                            let (provider_id, deleted_at) = diesel_async::RunQueryDsl::first::<(
                                i64,
                                Option<i64>,
                            )>(query, &mut *conn)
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
                                )))
                                .into());
                            }
                            load_provider_status_async!(conn, provider_id)?;
                            let source_rows = load_source_rows_async!(conn, &source_ids)?;
                            validate_loaded_sources(provider_id, &normalized, &source_rows)?;
                            augment_model_source_preconditions_async!(
                                conn,
                                &mut before,
                                model_id_value,
                                &source_ids
                            )?;
                            let public_name_impact = build_model_source_config_impact(
                                &before,
                                model_id_value,
                                &normalized,
                            )?;
                            verify_impact_fingerprint(state_fingerprint, &public_name_impact)?;
                            let current = model::table
                                .inner_join(
                                    model_version::table.on(
                                        model_version::dsl::id
                                            .eq(model::dsl::current_version_id),
                                    ),
                                )
                                .filter(model::dsl::id.eq(model_id_value))
                                .select((
                                    model::dsl::provider_id,
                                    model::dsl::revision,
                                    model_version::dsl::version_no,
                                    model_version::dsl::public_name,
                                    model_version::dsl::upstream_model_name,
                                    model_version::dsl::is_enabled,
                                    model_version::dsl::direct_access_enabled,
                                ));
                            let (
                                provider_id,
                                revision,
                                version_no,
                                public_name,
                                upstream_model_name,
                                is_enabled,
                                direct_access_enabled,
                            ) = diesel_async::RunQueryDsl::first::<(
                                i64,
                                i64,
                                i64,
                                String,
                                String,
                                bool,
                                bool,
                            )>(current, &mut *conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to load current model version: {error}"
                                )))
                            })?;
                            let next_version_no = version_no.checked_add(1).ok_or_else(|| {
                                PersistenceError::ParamInvalid(Some(
                                    "model version number overflow".to_string(),
                                ))
                            })?;
                            let next_revision = revision.checked_add(1).ok_or_else(|| {
                                PersistenceError::ParamInvalid(Some(
                                    "model revision overflow".to_string(),
                                ))
                            })?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(model_version::table).values((
                                    model_version::dsl::id.eq(new_version_id),
                                    model_version::dsl::model_id.eq(model_id_value),
                                    model_version::dsl::provider_id.eq(provider_id),
                                    model_version::dsl::version_no.eq(next_version_no),
                                    model_version::dsl::public_name.eq(public_name),
                                    model_version::dsl::upstream_model_name
                                        .eq(upstream_model_name),
                                    model_version::dsl::source_selection_mode
                                        .eq(&normalized.source_selection_mode),
                                    model_version::dsl::is_enabled.eq(is_enabled),
                                    model_version::dsl::direct_access_enabled
                                        .eq(direct_access_enabled),
                                    model_version::dsl::created_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to append model source-config version: {error}"
                                )))
                            })?;
                            insert_model_source_bindings_async!(
                                conn,
                                new_version_id,
                                provider_id,
                                normalized
                            )?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    model::table
                                        .filter(model::dsl::id.eq(model_id_value))
                                        .filter(model::dsl::revision.eq(revision)),
                                )
                                .set((
                                    model::dsl::current_version_id.eq(new_version_id),
                                    model::dsl::revision.eq(next_revision),
                                    model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to switch model source-config version: {error}"
                                )))
                            })?;
                            if affected != 1 {
                                return Err(PersistenceError::DatabaseFatal(Some(
                                    "model revision changed during source-config update"
                                        .to_string(),
                                ))
                                .into());
                            }
                            let after = load_public_names!();
                            validate_projected_final_state(&public_name_impact, &after)?;
                            Ok(normalized)
                        }
                    )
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
                        let query = model_version_source_binding::table
                            .inner_join(
                                model::table.on(model::dsl::current_version_id
                                    .eq(model_version_source_binding::dsl::model_version_id)),
                            )
                            .filter(model::dsl::id.eq(model_id_value))
                            .order(model_version_source_binding::dsl::source_id.asc())
                            .select((
                                model::dsl::id,
                                model_version_source_binding::dsl::source_id,
                                model_version_source_binding::dsl::is_default,
                                model::dsl::created_at,
                                model::dsl::updated_at,
                            ));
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
                        let query = model_version_source_binding::table
                            .inner_join(
                                model::table.on(model::dsl::current_version_id
                                    .eq(model_version_source_binding::dsl::model_version_id)),
                            )
                            .inner_join(
                                upstream_source::table.on(upstream_source::dsl::id
                                    .eq(model_version_source_binding::dsl::source_id)),
                            )
                            .filter(
                                model::dsl::id
                                    .eq(model_id_value)
                                    .and(upstream_source::dsl::deleted_at.is_null()),
                            )
                            .order(model_version_source_binding::dsl::source_id.asc())
                            .select((
                                model::dsl::id,
                                model_version_source_binding::dsl::source_id,
                                model_version_source_binding::dsl::is_default,
                                model::dsl::created_at,
                                model::dsl::updated_at,
                            ));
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
                        let query = model_version_source_binding::table
                            .inner_join(
                                model::table.on(model::dsl::current_version_id
                                    .eq(model_version_source_binding::dsl::model_version_id)),
                            )
                            .inner_join(
                                upstream_source::table.on(upstream_source::dsl::id
                                    .eq(model_version_source_binding::dsl::source_id)),
                            )
                            .filter(
                                model::dsl::id
                                    .eq_any(&model_ids)
                                    .and(upstream_source::dsl::deleted_at.is_null()),
                            )
                            .order((
                                model::dsl::id.asc(),
                                model_version_source_binding::dsl::source_id.asc(),
                            ))
                            .select((
                                model::dsl::id,
                                model_version_source_binding::dsl::source_id,
                                model_version_source_binding::dsl::is_default,
                                model::dsl::created_at,
                                model::dsl::updated_at,
                            ));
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
