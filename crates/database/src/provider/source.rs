use diesel::prelude::*;
use serde::Serialize;
use std::collections::HashMap;
use thiserror::Error;

use crate::error::PersistenceError;
use crate::logical_public_name::{
    LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError,
    logical_public_name_transaction, upsert_impact_precondition, validate_final_state,
    validate_projected_final_state, verify_impact_contract_version, verify_impact_fingerprint,
};
use crate::schema::db_enum::{DbReportedCostProfile, DbUpstreamProfileType};
use crate::{
    DbResult,
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
};
use cyder_domain::enums::{ReportedCostProfile, UpstreamProfileType};
use cyder_domain::logical_model::{
    LogicalPublicNameImpactFingerprint, LogicalPublicNameImpactOperation,
    LogicalPublicNameImpactPrecondition, LogicalPublicNameImpactRoot,
    LogicalPublicNameImpactRootKind, LogicalPublicNameImpactV1, LogicalPublicNameRegistry,
};
use cyder_domain::provider::UpstreamSource;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceDeletionPreview {
    pub provider_id: i64,
    pub source_id: i64,
    pub public_name_impact: LogicalPublicNameImpactV1,
    pub state_fingerprint: LogicalPublicNameImpactFingerprint,
}

#[derive(Debug, Error)]
pub enum SourceCreationError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    PublicName(#[from] LogicalPublicNameRepositoryError),
}

#[derive(Debug, Error)]
pub enum SourceDeletionError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    PublicName(#[from] LogicalPublicNameRepositoryError),
    #[error("upstream Source {source_id} deletion requires Preview/Apply")]
    PreviewRequired { source_id: i64 },
}

impl From<diesel::result::Error> for SourceCreationError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("Source creation transaction", source)
    }
}

impl From<diesel::result::Error> for SourceDeletionError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("Source deletion transaction", source)
    }
}

fn db_error<E>(operation: &'static str, source: diesel::result::Error) -> E
where
    E: From<LogicalPublicNameRepositoryError>,
{
    E::from(LogicalPublicNameRepositoryError::Database { operation, source })
}

fn source_creation_impact_root(
    before: &LogicalPublicNameDatabaseSnapshot,
    after: &LogicalPublicNameDatabaseSnapshot,
    source_id: i64,
) -> LogicalPublicNameImpactRoot {
    let mut logical_model_ids = std::collections::BTreeSet::new();
    for family in before
        .registry
        .families
        .iter()
        .chain(after.registry.families.iter())
    {
        if family.declared_source_ids.contains(&source_id)
            || family
                .entries
                .iter()
                .flat_map(|entry| &entry.provenance)
                .any(|provenance| provenance.source_id == source_id)
        {
            logical_model_ids.insert(family.logical_model_id);
        }
    }
    let affected_variant_ids = before
        .state
        .patch_variants
        .iter()
        .chain(after.state.patch_variants.iter())
        .filter(|variant| variant.source_id == source_id)
        .map(|variant| variant.variant_id)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::Source,
        id: source_id,
        affected_logical_model_ids: logical_model_ids.into_iter().collect(),
        affected_source_ids: vec![source_id],
        affected_variant_ids,
    }
}

fn build_source_deletion_impact(
    before: &LogicalPublicNameDatabaseSnapshot,
    source_id: i64,
) -> Result<LogicalPublicNameImpactV1, SourceDeletionError> {
    let mut after = before.clone();
    let source = after
        .state
        .sources
        .iter_mut()
        .find(|source| source.source_id == source_id && !source.deleted)
        .ok_or_else(|| {
            PersistenceError::NotFound(Some(format!("upstream source {source_id} not found")))
        })?;
    source.deleted = true;
    source.enabled = false;
    after
        .state
        .patch_variants
        .retain(|variant| variant.source_id != source_id);
    after
        .state
        .bindings
        .retain(|binding| binding.source_id != source_id);
    after.registry = LogicalPublicNameRegistry::build(&after.state);
    let affected_logical_model_ids = before
        .registry
        .families
        .iter()
        .filter(|family| family.declared_source_ids.contains(&source_id))
        .map(|family| family.logical_model_id)
        .collect::<Vec<_>>();
    let affected_variant_ids = before
        .state
        .patch_variants
        .iter()
        .filter(|variant| variant.source_id == source_id)
        .map(|variant| variant.variant_id)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let root = LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::Source,
        id: source_id,
        affected_logical_model_ids,
        affected_source_ids: vec![source_id],
        affected_variant_ids,
    };
    validate_final_state(&root, before, &after)?;
    Ok(before.build_impact(LogicalPublicNameImpactOperation::SourceDelete, root, &after)?)
}

macro_rules! augment_source_deletion_preconditions_async {
    ($conn:expr, $snapshot:expr, $source_id:expr, $provider_id:expr) => {{
        let query = upstream_source::table
            .filter(upstream_source::dsl::id.eq($source_id))
            .filter(upstream_source::dsl::provider_id.eq($provider_id))
            .select((
                upstream_source::dsl::provider_id,
                upstream_source::dsl::is_enabled,
                upstream_source::dsl::deleted_at,
                upstream_source::dsl::updated_at,
            ));
        let (provider_id, enabled, deleted_at, updated_at) =
            diesel_async::RunQueryDsl::first::<(i64, bool, Option<i64>, i64)>(query, &mut *$conn)
                .await
                .map_err(|error| match error {
                    diesel::result::Error::NotFound => PersistenceError::NotFound(Some(format!(
                        "upstream source {} not found for provider {}",
                        $source_id, $provider_id
                    ))),
                    other => PersistenceError::DatabaseFatal(Some(format!(
                        "failed to load Source deletion fingerprint root: {other}"
                    ))),
                })?;
        upsert_impact_precondition(
            $snapshot,
            LogicalPublicNameImpactPrecondition::Source {
                id: $source_id,
                provider_id,
                enabled,
                updated_at,
                deleted: deleted_at.is_some(),
            },
        );
        let query = model::table
            .filter(model::dsl::provider_id.eq(provider_id))
            .filter(model::dsl::deleted_at.is_null())
            .select((
                model::dsl::id,
                model::dsl::provider_id,
                model::dsl::source_selection_mode,
                model::dsl::deleted_at,
                model::dsl::updated_at,
            ));
        let models = diesel_async::RunQueryDsl::load::<(i64, i64, String, Option<i64>, i64)>(
            query,
            &mut *$conn,
        )
        .await
        .map_err(|error| {
            PersistenceError::DatabaseFatal(Some(format!(
                "failed to load Source deletion Model fingerprints: {error}"
            )))
        })?;
        for (id, provider_id, source_selection_mode, deleted_at, updated_at) in models {
            upsert_impact_precondition(
                $snapshot,
                LogicalPublicNameImpactPrecondition::TargetModel {
                    id,
                    provider_id,
                    source_selection_mode,
                    updated_at,
                    deleted: deleted_at.is_some(),
                },
            );
        }
        let query = model_source_binding::table
            .filter(model_source_binding::dsl::source_id.eq($source_id))
            .select((
                model_source_binding::dsl::model_id,
                model_source_binding::dsl::source_id,
                model_source_binding::dsl::is_default,
                model_source_binding::dsl::updated_at,
            ));
        let bindings = diesel_async::RunQueryDsl::load::<(i64, i64, bool, i64)>(query, &mut *$conn)
            .await
            .map_err(|error| {
                PersistenceError::DatabaseFatal(Some(format!(
                    "failed to load Source deletion binding fingerprints: {error}"
                )))
            })?;
        for (model_id, source_id, is_default, updated_at) in bindings {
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
        let query = request_patch_variant::table
            .filter(request_patch_variant::dsl::source_id.eq($source_id))
            .filter(request_patch_variant::dsl::deleted_at.is_null())
            .select((
                request_patch_variant::dsl::id,
                request_patch_variant::dsl::source_id,
                request_patch_variant::dsl::model_id,
                request_patch_variant::dsl::suffix,
                request_patch_variant::dsl::enabled,
                request_patch_variant::dsl::deleted_at,
                request_patch_variant::dsl::updated_at,
            ));
        let variants = diesel_async::RunQueryDsl::load::<(
            i64,
            i64,
            Option<i64>,
            Option<String>,
            bool,
            Option<i64>,
            i64,
        )>(query, &mut *$conn)
        .await
        .map_err(|error| {
            PersistenceError::DatabaseFatal(Some(format!(
                "failed to load Source deletion Variant fingerprints: {error}"
            )))
        })?;
        for (id, source_id, model_id, suffix, enabled, deleted_at, updated_at) in variants {
            upsert_impact_precondition(
                $snapshot,
                LogicalPublicNameImpactPrecondition::PatchVariant {
                    id,
                    source_id,
                    model_id,
                    suffix,
                    enabled,
                    updated_at,
                    deleted: deleted_at.is_some(),
                },
            );
        }
        Ok::<(), PersistenceError>(())
    }};
}

#[derive(Clone, Debug)]
pub struct NewUpstreamSource {
    pub id: i64,
    pub provider_id: i64,
    pub profile_type: UpstreamProfileType,
    pub reported_cost_profile: ReportedCostProfile,
    pub base_url: String,
    pub use_proxy: bool,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<String>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<String>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<String>,
    pub is_enabled: bool,
    pub is_default: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone)]
pub struct UpdateUpstreamSourceData {
    pub reported_cost_profile: Option<ReportedCostProfile>,
    pub base_url: Option<String>,
    pub use_proxy: Option<bool>,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<Option<String>>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<Option<String>>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<Option<String>>,
    pub is_enabled: Option<bool>,
    pub is_default: Option<bool>,
    pub updated_at: i64,
}

macro_rules! upstream_source_models {
    ($module:ident, $schema:ident) => {
        pub(crate) mod $module {
            use super::*;
            use crate::$schema::upstream_source;

            #[derive(Queryable, Selectable, Identifiable, AsChangeset)]
            #[diesel(table_name = upstream_source)]
            pub(crate) struct UpstreamSourceDb {
                id: i64,
                provider_id: i64,
                #[diesel(deserialize_as = crate::schema::db_enum::DbUpstreamProfileType)]
                #[diesel(serialize_as = crate::schema::db_enum::DbUpstreamProfileType)]
                profile_type: UpstreamProfileType,
                #[diesel(deserialize_as = crate::schema::db_enum::DbReportedCostProfile)]
                #[diesel(serialize_as = crate::schema::db_enum::DbReportedCostProfile)]
                reported_cost_profile: ReportedCostProfile,
                base_url: String,
                use_proxy: bool,
                chat_completions_enabled: Option<bool>,
                chat_completions_path_override: Option<String>,
                embeddings_enabled: Option<bool>,
                embeddings_path_override: Option<String>,
                rerank_enabled: Option<bool>,
                rerank_path_override: Option<String>,
                is_enabled: bool,
                is_default: bool,
                deleted_at: Option<i64>,
                created_at: i64,
                updated_at: i64,
            }

            #[derive(Insertable)]
            #[diesel(table_name = upstream_source)]
            pub(crate) struct NewUpstreamSourceDb {
                id: i64,
                provider_id: i64,
                #[diesel(serialize_as = crate::schema::db_enum::DbUpstreamProfileType)]
                profile_type: UpstreamProfileType,
                #[diesel(serialize_as = crate::schema::db_enum::DbReportedCostProfile)]
                reported_cost_profile: ReportedCostProfile,
                base_url: String,
                use_proxy: bool,
                chat_completions_enabled: Option<bool>,
                chat_completions_path_override: Option<String>,
                embeddings_enabled: Option<bool>,
                embeddings_path_override: Option<String>,
                rerank_enabled: Option<bool>,
                rerank_path_override: Option<String>,
                is_enabled: bool,
                is_default: bool,
                created_at: i64,
                updated_at: i64,
            }

            impl UpstreamSourceDb {
                pub(crate) fn from_db(self) -> UpstreamSource {
                    UpstreamSource {
                        id: self.id,
                        provider_id: self.provider_id,
                        profile_type: self.profile_type,
                        reported_cost_profile: self.reported_cost_profile,
                        base_url: self.base_url,
                        use_proxy: self.use_proxy,
                        chat_completions_enabled: self.chat_completions_enabled,
                        chat_completions_path_override: self.chat_completions_path_override,
                        embeddings_enabled: self.embeddings_enabled,
                        embeddings_path_override: self.embeddings_path_override,
                        rerank_enabled: self.rerank_enabled,
                        rerank_path_override: self.rerank_path_override,
                        is_enabled: self.is_enabled,
                        is_default: self.is_default,
                        deleted_at: self.deleted_at,
                        created_at: self.created_at,
                        updated_at: self.updated_at,
                    }
                }
            }

            impl NewUpstreamSourceDb {
                pub(crate) fn to_db(value: &NewUpstreamSource) -> Self {
                    Self {
                        id: value.id,
                        provider_id: value.provider_id,
                        profile_type: value.profile_type,
                        reported_cost_profile: value.reported_cost_profile,
                        base_url: value.base_url.clone(),
                        use_proxy: value.use_proxy,
                        chat_completions_enabled: value.chat_completions_enabled,
                        chat_completions_path_override: value
                            .chat_completions_path_override
                            .clone(),
                        embeddings_enabled: value.embeddings_enabled,
                        embeddings_path_override: value.embeddings_path_override.clone(),
                        rerank_enabled: value.rerank_enabled,
                        rerank_path_override: value.rerank_path_override.clone(),
                        is_enabled: value.is_enabled,
                        is_default: value.is_default,
                        created_at: value.created_at,
                        updated_at: value.updated_at,
                    }
                }
            }
        }
    };
}

upstream_source_models!(_postgres_model, _postgres_schema);
upstream_source_models!(_sqlite_model, _sqlite_schema);

pub struct UpstreamSourceRepository;

impl UpstreamSourceRepository {
    #[cfg(test)]
    pub async fn deleted_at_for_test(
        database: &DatabaseRuntime,
        source_id: i64,
    ) -> DbResult<Option<i64>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = upstream_source::table
                            .find(source_id)
                            .select(upstream_source::dsl::deleted_at);
                        diesel_async::RunQueryDsl::first::<Option<i64>>(query, &mut **conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load source tombstone {source_id}: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn list_active_by_provider_id(
        database: &DatabaseRuntime,
        provider_id_value: i64,
    ) -> DbResult<Vec<UpstreamSource>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(Self::list_active_by_provider_id_with_connection(
                    connection,
                    provider_id_value,
                ))
            })
            .await
    }

    pub(crate) async fn list_active_by_provider_id_with_connection(
        connection: &mut RuntimeConnection,
        provider_id_value: i64,
    ) -> DbResult<Vec<UpstreamSource>> {
        async_db_execute!(connection as conn, {
            let query = upstream_source::table
                .filter(
                    upstream_source::dsl::provider_id
                        .eq(provider_id_value)
                        .and(upstream_source::dsl::deleted_at.is_null()),
                )
                .order(upstream_source::dsl::id.asc())
                .select(UpstreamSourceDb::as_select());
            let result: Result<Vec<UpstreamSourceDb>, diesel::result::Error> =
                diesel_async::RunQueryDsl::load(query, &mut **conn).await;
            result
                .map(|rows| rows.into_iter().map(UpstreamSourceDb::from_db).collect())
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "failed to load upstream sources for provider {provider_id_value}: {error}"
                    )))
                })
        })
    }

    pub async fn list_active_for_provider_ids(
        database: &DatabaseRuntime,
        provider_ids: &[i64],
    ) -> DbResult<HashMap<i64, Vec<UpstreamSource>>> {
        if provider_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let provider_ids = provider_ids.to_vec();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(Self::list_active_for_provider_ids_with_connection(
                    connection,
                    provider_ids,
                ))
            })
            .await
    }

    pub(crate) async fn list_active_for_provider_ids_with_connection(
        connection: &mut RuntimeConnection,
        provider_ids: Vec<i64>,
    ) -> DbResult<HashMap<i64, Vec<UpstreamSource>>> {
        if provider_ids.is_empty() {
            return Ok(HashMap::new());
        }
        async_db_execute!(connection as conn, {
            let query = upstream_source::table
                .filter(
                    upstream_source::dsl::provider_id
                        .eq_any(&provider_ids)
                        .and(upstream_source::dsl::deleted_at.is_null()),
                )
                .order((
                    upstream_source::dsl::provider_id.asc(),
                    upstream_source::dsl::id.asc(),
                ))
                .select(UpstreamSourceDb::as_select());
            let rows: Vec<UpstreamSourceDb> = diesel_async::RunQueryDsl::load(query, &mut **conn)
                .await
                .map_err(|error| {
                    PersistenceError::DatabaseFatal(Some(format!(
                        "failed to load upstream sources for providers: {error}"
                    )))
                })?;

            let mut grouped: HashMap<i64, Vec<UpstreamSource>> = HashMap::new();
            for row in rows {
                let source = row.from_db();
                grouped.entry(source.provider_id).or_default().push(source);
            }
            Ok(grouped)
        })
    }

    pub async fn create(
        database: &DatabaseRuntime,
        new_source: &NewUpstreamSource,
    ) -> Result<UpstreamSource, SourceCreationError> {
        if new_source.is_default && !new_source.is_enabled {
            return Err(PersistenceError::ParamInvalid(Some(
                "a default upstream source must be enabled".to_string(),
            ))
            .into());
        }
        validate_reported_cost_profile(new_source.profile_type, new_source.reported_cost_profile)?;
        let new_source = new_source.clone();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let before = load_public_names!();
                            let query = provider::table
                                .filter(
                                    provider::dsl::id
                                        .eq(new_source.provider_id)
                                        .and(provider::dsl::deleted_at.is_null()),
                                )
                                .select(provider::dsl::id);
                            let provider_exists = diesel_async::RunQueryDsl::first::<i64>(
                                query, &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to validate provider {} for upstream source: {error}",
                                    new_source.provider_id
                                )))
                            })?;
                            if provider_exists.is_none() {
                                return Err(PersistenceError::NotFound(Some(format!(
                                    "provider {} not found",
                                    new_source.provider_id
                                )))
                                .into());
                            }
                            if new_source.is_default {
                                let query = diesel::update(
                                    upstream_source::table.filter(
                                        upstream_source::dsl::provider_id
                                            .eq(new_source.provider_id)
                                            .and(upstream_source::dsl::deleted_at.is_null())
                                            .and(upstream_source::dsl::is_default.eq(true)),
                                    ),
                                )
                                .set((
                                    upstream_source::dsl::is_default.eq(false),
                                    upstream_source::dsl::updated_at.eq(new_source.updated_at),
                                ));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        PersistenceError::DatabaseFatal(Some(format!(
                                            "failed to demote existing default source: {error}"
                                        )))
                                    })?;
                            }
                            let query = diesel::insert_into(upstream_source::table)
                                .values((
                                    upstream_source::dsl::id.eq(new_source.id),
                                    upstream_source::dsl::provider_id.eq(new_source.provider_id),
                                    upstream_source::dsl::profile_type
                                        .eq(DbUpstreamProfileType::from(new_source.profile_type)),
                                    upstream_source::dsl::reported_cost_profile.eq(
                                        DbReportedCostProfile::from(
                                            new_source.reported_cost_profile,
                                        ),
                                    ),
                                    upstream_source::dsl::base_url.eq(new_source.base_url),
                                    upstream_source::dsl::use_proxy.eq(new_source.use_proxy),
                                    upstream_source::dsl::chat_completions_enabled
                                        .eq(new_source.chat_completions_enabled),
                                    upstream_source::dsl::chat_completions_path_override
                                        .eq(new_source.chat_completions_path_override),
                                    upstream_source::dsl::embeddings_enabled
                                        .eq(new_source.embeddings_enabled),
                                    upstream_source::dsl::embeddings_path_override
                                        .eq(new_source.embeddings_path_override),
                                    upstream_source::dsl::rerank_enabled
                                        .eq(new_source.rerank_enabled),
                                    upstream_source::dsl::rerank_path_override
                                        .eq(new_source.rerank_path_override),
                                    upstream_source::dsl::is_enabled.eq(new_source.is_enabled),
                                    upstream_source::dsl::is_default.eq(new_source.is_default),
                                    upstream_source::dsl::created_at.eq(new_source.created_at),
                                    upstream_source::dsl::updated_at.eq(new_source.updated_at),
                                ))
                                .returning(UpstreamSourceDb::as_returning());
                            let source = diesel_async::RunQueryDsl::get_result::<UpstreamSourceDb>(
                                query, &mut *conn,
                            )
                            .await
                            .map(UpstreamSourceDb::from_db)
                            .map_err(|error| map_source_write_error("create", error))?;
                            let after = load_public_names!();
                            validate_final_state(
                                &source_creation_impact_root(&before, &after, source.id),
                                &before,
                                &after,
                            )?;
                            Ok(source)
                        }
                    )
                })
            })
            .await
    }

    pub async fn get_active_by_id_for_provider(
        database: &DatabaseRuntime,
        source_id_value: i64,
        provider_id_value: i64,
    ) -> DbResult<UpstreamSource> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = upstream_source::table
                            .filter(
                                upstream_source::dsl::id
                                    .eq(source_id_value)
                                    .and(
                                        upstream_source::dsl::provider_id.eq(provider_id_value),
                                    )
                                    .and(upstream_source::dsl::deleted_at.is_null()),
                            )
                            .select(UpstreamSourceDb::as_select());
                        diesel_async::RunQueryDsl::first::<UpstreamSourceDb>(query, &mut **conn)
                            .await
                            .map(UpstreamSourceDb::from_db)
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => PersistenceError::NotFound(Some(
                                    format!(
                                        "upstream source {source_id_value} not found for provider {provider_id_value}"
                                    ),
                                )),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to load upstream source {source_id_value}: {other}"
                                ))),
                            })
                    })
                })
            })
            .await
    }

    pub async fn update(
        database: &DatabaseRuntime,
        source_id_value: i64,
        provider_id_value: i64,
        update: &UpdateUpstreamSourceData,
    ) -> DbResult<UpstreamSource> {
        let update = update.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let query = upstream_source::table
                                .filter(
                                    upstream_source::dsl::id
                                        .eq(source_id_value)
                                        .and(
                                            upstream_source::dsl::provider_id.eq(provider_id_value),
                                        )
                                        .and(upstream_source::dsl::deleted_at.is_null()),
                                )
                                .select(UpstreamSourceDb::as_select());
                            let current = diesel_async::RunQueryDsl::first::<UpstreamSourceDb>(
                                query,
                                &mut *conn,
                            )
                            .await
                            .map(UpstreamSourceDb::from_db)
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => PersistenceError::NotFound(Some(
                                    format!(
                                        "upstream source {source_id_value} not found for provider {provider_id_value}"
                                    ),
                                )),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to load upstream source {source_id_value}: {other}"
                                ))),
                            })?;
                            let is_enabled = update.is_enabled.unwrap_or(current.is_enabled);
                            let reported_cost_profile = update
                                .reported_cost_profile
                                .unwrap_or(current.reported_cost_profile);
                            validate_reported_cost_profile(
                                current.profile_type,
                                reported_cost_profile,
                            )?;
                            if update.is_default == Some(true) && !is_enabled {
                                return Err(PersistenceError::ParamInvalid(Some(
                                    "a default upstream source must be enabled".to_string(),
                                )));
                            }
                            let is_default = if !is_enabled {
                                false
                            } else {
                                update.is_default.unwrap_or(current.is_default)
                            };
                            if is_default {
                                let query = diesel::update(
                                    upstream_source::table.filter(
                                        upstream_source::dsl::provider_id
                                            .eq(provider_id_value)
                                            .and(upstream_source::dsl::id.ne(source_id_value))
                                            .and(upstream_source::dsl::deleted_at.is_null())
                                            .and(upstream_source::dsl::is_default.eq(true)),
                                    ),
                                )
                                .set((
                                    upstream_source::dsl::is_default.eq(false),
                                    upstream_source::dsl::updated_at.eq(update.updated_at),
                                ));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        PersistenceError::DatabaseFatal(Some(format!(
                                            "failed to demote existing default source: {error}"
                                        )))
                                    })?;
                            }
                            let query = diesel::update(
                                upstream_source::table.filter(
                                    upstream_source::dsl::id
                                        .eq(source_id_value)
                                        .and(
                                            upstream_source::dsl::provider_id.eq(provider_id_value),
                                        )
                                        .and(upstream_source::dsl::deleted_at.is_null()),
                                ),
                            )
                            .set((
                                upstream_source::dsl::reported_cost_profile
                                    .eq(DbReportedCostProfile::from(reported_cost_profile)),
                                upstream_source::dsl::base_url
                                    .eq(update.base_url.unwrap_or(current.base_url)),
                                upstream_source::dsl::use_proxy
                                    .eq(update.use_proxy.unwrap_or(current.use_proxy)),
                                upstream_source::dsl::chat_completions_enabled.eq(
                                    update
                                        .chat_completions_enabled
                                        .or(current.chat_completions_enabled),
                                ),
                                upstream_source::dsl::chat_completions_path_override.eq(
                                    update
                                        .chat_completions_path_override
                                        .unwrap_or(current.chat_completions_path_override),
                                ),
                                upstream_source::dsl::embeddings_enabled.eq(
                                    update.embeddings_enabled.or(current.embeddings_enabled),
                                ),
                                upstream_source::dsl::embeddings_path_override.eq(
                                    update
                                        .embeddings_path_override
                                        .unwrap_or(current.embeddings_path_override),
                                ),
                                upstream_source::dsl::rerank_enabled
                                    .eq(update.rerank_enabled.or(current.rerank_enabled)),
                                upstream_source::dsl::rerank_path_override.eq(
                                    update
                                        .rerank_path_override
                                        .unwrap_or(current.rerank_path_override),
                                ),
                                upstream_source::dsl::is_enabled.eq(is_enabled),
                                upstream_source::dsl::is_default.eq(is_default),
                                upstream_source::dsl::updated_at.eq(update.updated_at),
                            ))
                            .returning(UpstreamSourceDb::as_returning());
                            diesel_async::RunQueryDsl::get_result::<UpstreamSourceDb>(
                                query,
                                &mut *conn,
                            )
                            .await
                            .map(UpstreamSourceDb::from_db)
                            .map_err(|error| map_source_write_error("update", error))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn delete(
        _database: &DatabaseRuntime,
        source_id_value: i64,
        _provider_id_value: i64,
    ) -> Result<UpstreamSource, SourceDeletionError> {
        Err(SourceDeletionError::PreviewRequired {
            source_id: source_id_value,
        })
    }

    pub async fn preview_delete(
        database: &DatabaseRuntime,
        source_id_value: i64,
        provider_id_value: i64,
    ) -> Result<SourceDeletionPreview, SourceDeletionError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_transaction!(
                        connection as conn,
                        load_public_names,
                        caller_models,
                        {
                            let mut before = load_public_names!();
                            let query = upstream_source::table
                                .filter(upstream_source::dsl::id.eq(source_id_value))
                                .filter(upstream_source::dsl::provider_id.eq(provider_id_value))
                                .filter(upstream_source::dsl::deleted_at.is_null())
                                .select(upstream_source::dsl::id);
                            diesel_async::RunQueryDsl::first::<i64>(query, &mut *conn)
                                .await
                                .optional()
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "failed to load upstream source {source_id_value} deletion preview: {error}"
                                    )))
                                })?
                                .ok_or_else(|| {
                                    PersistenceError::NotFound(Some(format!(
                                        "upstream source {source_id_value} not found for provider {provider_id_value}"
                                    )))
                                })?;
                            augment_source_deletion_preconditions_async!(
                                conn,
                                &mut before,
                                source_id_value,
                                provider_id_value
                            )?;
                            let public_name_impact =
                                build_source_deletion_impact(&before, source_id_value)?;
                            let state_fingerprint = public_name_impact
                                .fingerprint()
                                .map_err(LogicalPublicNameRepositoryError::from)?;
                            Ok(SourceDeletionPreview {
                                provider_id: provider_id_value,
                                source_id: source_id_value,
                                public_name_impact,
                                state_fingerprint,
                            })
                        }
                    )
                })
            })
            .await
    }

    pub async fn apply_delete(
        database: &DatabaseRuntime,
        source_id_value: i64,
        provider_id_value: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<UpstreamSource, SourceDeletionError> {
        let now = chrono::Utc::now().timestamp_millis();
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
                            let query = upstream_source::table
                                .filter(upstream_source::dsl::id.eq(source_id_value))
                                .filter(upstream_source::dsl::provider_id.eq(provider_id_value))
                                .filter(upstream_source::dsl::deleted_at.is_null())
                                .select(upstream_source::dsl::id);
                            diesel_async::RunQueryDsl::first::<i64>(query, &mut *conn)
                                .await
                                .optional()
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "failed to load upstream source {source_id_value} deletion Apply: {error}"
                                    )))
                                })?
                                .ok_or_else(|| {
                                    PersistenceError::NotFound(Some(format!(
                                        "upstream source {source_id_value} not found for provider {provider_id_value}"
                                    )))
                                })?;
                            augment_source_deletion_preconditions_async!(
                                conn,
                                &mut before,
                                source_id_value,
                                provider_id_value
                            )?;
                            let public_name_impact =
                                build_source_deletion_impact(&before, source_id_value)?;
                            verify_impact_fingerprint(state_fingerprint, &public_name_impact)?;
                            let query = diesel::update(
                                upstream_source::table.filter(
                                    upstream_source::dsl::id
                                        .eq(source_id_value)
                                        .and(
                                            upstream_source::dsl::provider_id.eq(provider_id_value),
                                        )
                                        .and(upstream_source::dsl::deleted_at.is_null()),
                                ),
                            )
                            .set((
                                upstream_source::dsl::deleted_at.eq(Some(now)),
                                upstream_source::dsl::is_enabled.eq(false),
                                upstream_source::dsl::is_default.eq(false),
                                upstream_source::dsl::updated_at.eq(now),
                            ))
                            .returning(UpstreamSourceDb::as_returning());
                            let source = diesel_async::RunQueryDsl::get_result::<UpstreamSourceDb>(
                                query,
                                &mut *conn,
                            )
                            .await
                            .map(UpstreamSourceDb::from_db)
                            .map_err(|error| match error {
                                diesel::result::Error::NotFound => PersistenceError::NotFound(Some(
                                    format!(
                                        "upstream source {source_id_value} not found for provider {provider_id_value}"
                                    ),
                                )),
                                other => PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to delete upstream source {source_id_value}: {other}"
                                ))),
                            })?;
                            let query = diesel::delete(
                                model_source_binding::table.filter(
                                    model_source_binding::dsl::source_id.eq(source_id_value),
                                ),
                            );
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "failed to remove model bindings for source {source_id_value}: {error}"
                                    )))
                                })?;
                            let query = request_patch_variant::table
                                .filter(
                                    request_patch_variant::dsl::source_id.eq(source_id_value),
                                )
                                .filter(request_patch_variant::dsl::deleted_at.is_null())
                                .select(request_patch_variant::dsl::id);
                            let variant_ids = diesel_async::RunQueryDsl::load::<i64>(
                                query,
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to load request patch Variants for source {source_id_value}: {error}"
                                )))
                            })?;
                            if !variant_ids.is_empty() {
                                let query = diesel::update(
                                    request_patch_variant::table.filter(
                                        request_patch_variant::dsl::id.eq_any(&variant_ids),
                                    ),
                                )
                                .set((
                                    request_patch_variant::dsl::deleted_at.eq(Some(now)),
                                    request_patch_variant::dsl::enabled.eq(false),
                                    request_patch_variant::dsl::expose_in_models.eq(false),
                                    request_patch_variant::dsl::updated_at.eq(now),
                                ));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        PersistenceError::DatabaseFatal(Some(format!(
                                            "failed to delete request patch Variants for source {source_id_value}: {error}"
                                        )))
                                    })?;
                                let query = diesel::update(
                                    request_patch_rule::table
                                        .filter(
                                            request_patch_rule::dsl::variant_id
                                                .eq_any(&variant_ids),
                                        )
                                        .filter(request_patch_rule::dsl::deleted_at.is_null()),
                                )
                                .set(request_patch_rule::dsl::deleted_at.eq(Some(now)));
                                diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                    .await
                                    .map_err(|error| {
                                        PersistenceError::DatabaseFatal(Some(format!(
                                            "failed to delete request patch Rules for source {source_id_value}: {error}"
                                        )))
                                    })?;
                            }
                            let after = load_public_names!();
                            validate_projected_final_state(&public_name_impact, &after)?;
                            Ok(source)
                        }
                    )
                })
            })
            .await
    }
}

fn map_source_write_error(action: &'static str, error: diesel::result::Error) -> PersistenceError {
    match error {
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ) => PersistenceError::DatabaseDup(Some(format!(
            "upstream source {action} conflicts with an existing provider Source family or default"
        ))),
        diesel::result::Error::NotFound => {
            PersistenceError::NotFound(Some("upstream source not found".to_string()))
        }
        other => PersistenceError::DatabaseFatal(Some(format!(
            "failed to {action} upstream source: {other}"
        ))),
    }
}

fn validate_reported_cost_profile(
    profile_type: UpstreamProfileType,
    reported_cost_profile: ReportedCostProfile,
) -> DbResult<()> {
    if reported_cost_profile.is_valid_for(profile_type) {
        Ok(())
    } else {
        Err(PersistenceError::ParamInvalid(Some(
            "OPENROUTER_USAGE_COST_USD requires an OPENAI_COMPATIBLE upstream Source".to_string(),
        )))
    }
}

#[cfg(any(test, feature = "test-support"))]
impl UpdateUpstreamSourceData {
    pub fn test_defaults() -> Self {
        Self {
            reported_cost_profile: None,
            base_url: None,
            use_proxy: None,
            chat_completions_enabled: None,
            chat_completions_path_override: None,
            embeddings_enabled: None,
            embeddings_path_override: None,
            rerank_enabled: None,
            rerank_path_override: None,
            is_enabled: None,
            is_default: None,
            updated_at: 1,
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
fn test_operation_defaults(
    profile_type: &UpstreamProfileType,
) -> (Option<bool>, Option<bool>, Option<bool>) {
    match profile_type {
        UpstreamProfileType::Openai | UpstreamProfileType::GeminiOpenai => {
            (Some(true), Some(true), Some(false))
        }
        UpstreamProfileType::OpenaiCompatible => (Some(true), Some(false), Some(false)),
        _ => (None, None, None),
    }
}

#[cfg(any(test, feature = "test-support"))]
impl NewUpstreamSource {
    pub fn test_defaults(profile_type: UpstreamProfileType) -> Self {
        let (chat_completions_enabled, embeddings_enabled, rerank_enabled) =
            test_operation_defaults(&profile_type);
        Self {
            id: 0,
            provider_id: 0,
            profile_type: profile_type.clone(),
            reported_cost_profile: ReportedCostProfile::None,
            base_url: "https://example.test/v1".to_string(),
            use_proxy: false,
            chat_completions_enabled,
            chat_completions_path_override: None,
            embeddings_enabled,
            embeddings_path_override: None,
            rerank_enabled,
            rerank_path_override: None,
            is_enabled: true,
            is_default: false,
            created_at: 1,
            updated_at: 1,
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl UpstreamSourceRepository {
    pub async fn replace_profile_for_test(
        database: &DatabaseRuntime,
        source_id: i64,
        profile_type: UpstreamProfileType,
        base_url: String,
        updated_at: i64,
    ) -> DbResult<()> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::update(upstream_source::table.find(source_id)).set((
                            upstream_source::dsl::profile_type
                                .eq(DbUpstreamProfileType::from(profile_type)),
                            upstream_source::dsl::reported_cost_profile
                                .eq(DbReportedCostProfile::from(ReportedCostProfile::None)),
                            upstream_source::dsl::base_url.eq(base_url),
                            upstream_source::dsl::updated_at.eq(updated_at),
                        ));
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map(|_| ())
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to replace test source profile {source_id}: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn hard_delete_for_test(database: &DatabaseRuntime, source_id: i64) -> DbResult<()> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::delete(upstream_source::table.find(source_id));
                        diesel_async::RunQueryDsl::execute(query, &mut **conn)
                            .await
                            .map(|_| ())
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "failed to hard-delete test source {source_id}: {error}"
                                )))
                            })
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::{
        NewUpstreamSource, SourceCreationError, UpdateUpstreamSourceData, UpstreamSourceRepository,
    };
    use crate::TestDatabase;
    use crate::provider::NewProvider;
    use crate::request_patch::RequestPatchVariantRepository;
    use cyder_domain::enums::{
        ProviderApiKeyMode, ReportedCostProfile, RequestPatchOperation, RequestPatchPlacement,
        UpstreamProfileType,
    };
    use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchVariantInput};
    use serde_json::json;

    fn provider(id: i64) -> NewProvider {
        NewProvider {
            id,
            provider_key: format!("source-repository-{id}"),
            name: format!("Source Repository {id}"),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        }
    }

    fn source(
        id: i64,
        provider_id: i64,
        profile_type: UpstreamProfileType,
        is_enabled: bool,
        is_default: bool,
    ) -> NewUpstreamSource {
        NewUpstreamSource {
            id,
            provider_id,
            profile_type: profile_type.clone(),
            base_url: format!("https://source-{id}.example/v1"),
            use_proxy: false,
            is_enabled,
            is_default,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(profile_type)
        }
    }

    async fn apply_source_delete(
        database: &crate::runtime::DatabaseRuntime,
        source_id: i64,
        provider_id: i64,
    ) -> cyder_domain::provider::UpstreamSource {
        let preview = UpstreamSourceRepository::preview_delete(database, source_id, provider_id)
            .await
            .expect("source deletion preview should succeed");
        UpstreamSourceRepository::apply_delete(
            database,
            source_id,
            provider_id,
            preview.public_name_impact.contract_version(),
            preview.state_fingerprint,
        )
        .await
        .expect("source deletion Apply should succeed")
    }

    #[tokio::test]
    async fn source_repository_enforces_lifecycle_family_and_ownership_contracts() {
        let database =
            TestDatabase::new_sqlite_default("upstream-source-repository-lifecycle.sqlite").await;
        (async {
            let empty =
                crate::provider::ProviderRepository::create_optional(&database, &provider(1), None)
                    .await
                    .expect("zero-source provider should create");
            assert!(empty.upstream_sources.is_empty());
            crate::provider::ProviderRepository::create_optional(&database, &provider(2), None)
                .await
                .expect("second provider should create");

            let openai = crate::provider::UpstreamSourceRepository::create(
                &database,
                &source(11, 1, UpstreamProfileType::Openai, true, true),
            )
            .await
            .expect("default OpenAI source should create");
            assert_eq!(openai.reported_cost_profile, ReportedCostProfile::None);
            let responses = crate::provider::UpstreamSourceRepository::create(
                &database,
                &source(12, 1, UpstreamProfileType::Responses, true, false),
            )
            .await
            .expect("different family source should create");

            let switched = crate::provider::UpstreamSourceRepository::update(
                &database,
                responses.id,
                1,
                &UpdateUpstreamSourceData {
                    base_url: Some("https://responses.changed.example/v1".to_string()),
                    use_proxy: Some(true),
                    is_enabled: None,
                    is_default: Some(true),
                    updated_at: 2,
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect("default switch should succeed");
            assert_eq!(switched.profile_type, UpstreamProfileType::Responses);
            assert!(switched.is_default);
            assert!(
                !crate::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
                    &database, openai.id, 1
                )
                .await
                .expect("old source should load")
                .is_default
            );

            let disabled = crate::provider::UpstreamSourceRepository::update(
                &database,
                responses.id,
                1,
                &UpdateUpstreamSourceData {
                    base_url: None,
                    use_proxy: None,
                    is_enabled: Some(false),
                    is_default: None,
                    updated_at: 3,
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect("disabling a default should clear default automatically");
            assert!(!disabled.is_enabled);
            assert!(!disabled.is_default);

            let reenabled = crate::provider::UpstreamSourceRepository::update(
                &database,
                responses.id,
                1,
                &UpdateUpstreamSourceData {
                    base_url: None,
                    use_proxy: None,
                    is_enabled: Some(true),
                    is_default: Some(true),
                    updated_at: 4,
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect("source should re-enable as default");
            assert!(reenabled.is_enabled && reenabled.is_default);

            let invalid = crate::provider::UpstreamSourceRepository::update(
                &database,
                responses.id,
                1,
                &UpdateUpstreamSourceData {
                    base_url: None,
                    use_proxy: None,
                    is_enabled: Some(false),
                    is_default: Some(true),
                    updated_at: 5,
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect_err("explicit disabled default must fail");
            assert!(matches!(
                invalid,
                crate::error::PersistenceError::ParamInvalid(_)
            ));
            let unchanged =
                crate::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
                    &database,
                    responses.id,
                    1,
                )
                .await
                .expect("failed update must preserve source");
            assert!(unchanged.is_enabled && unchanged.is_default);

            let disabled_openai = crate::provider::UpstreamSourceRepository::update(
                &database,
                openai.id,
                1,
                &UpdateUpstreamSourceData {
                    base_url: None,
                    use_proxy: None,
                    is_enabled: Some(false),
                    is_default: None,
                    updated_at: 5,
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect("non-default source should be disableable");
            assert!(!disabled_openai.is_enabled && !disabled_openai.is_default);

            let source_variant = RequestPatchVariantRepository::create(
                &database,
                &RequestPatchVariantInput {
                    source_id: openai.id,
                    model_id: None,
                    suffix: Some("fast".to_string()),
                    enabled: true,
                    expose_in_models: true,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/options/temperature".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(json!(0.2))),
                        description: None,
                    }],
                },
            )
            .await
            .expect("source Variant should be created before source delete");

            let duplicate_family = crate::provider::UpstreamSourceRepository::create(
                &database,
                &source(13, 1, UpstreamProfileType::OpenaiCompatible, true, true),
            )
            .await
            .expect_err("same wire family must fail even when existing source is disabled");
            assert!(matches!(
                duplicate_family,
                SourceCreationError::Persistence(crate::error::PersistenceError::DatabaseDup(_))
            ));
            assert!(
                crate::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
                    &database,
                    responses.id,
                    1
                )
                .await
                .expect("default source should remain after failed create")
                .is_default
            );

            let wrong_owner = crate::provider::UpstreamSourceRepository::update(
                &database,
                openai.id,
                2,
                &UpdateUpstreamSourceData {
                    base_url: Some("https://wrong-owner.example/v1".to_string()),
                    use_proxy: None,
                    is_enabled: None,
                    is_default: None,
                    updated_at: 6,
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect_err("cross-provider source mutation must be hidden");
            assert!(matches!(
                wrong_owner,
                crate::error::PersistenceError::NotFound(_)
            ));

            let deleted = apply_source_delete(&database, openai.id, 1).await;
            assert!(deleted.deleted_at.is_some());
            assert!(!deleted.is_enabled && !deleted.is_default);
            assert!(
                RequestPatchVariantRepository::list_by_source(&database, openai.id)
                    .await
                    .expect("active source Variants should load")
                    .is_empty()
            );
            let historical = RequestPatchVariantRepository::list_by_source_ids_including_deleted(
                &database,
                &[openai.id],
            )
            .await
            .expect("historical source Variants should load");
            assert_eq!(historical.len(), 1);
            assert_eq!(historical[0].variant.id, source_variant.variant.id);
            assert!(historical[0].variant.deleted_at.is_some());
            assert!(historical[0].rules.is_empty());

            let replacement = crate::provider::UpstreamSourceRepository::create(
                &database,
                &source(13, 1, UpstreamProfileType::OpenaiCompatible, true, false),
            )
            .await
            .expect("soft deletion should release the wire family");
            assert_eq!(
                replacement.profile_type,
                UpstreamProfileType::OpenaiCompatible
            );
            assert_eq!(
                crate::provider::ProviderRepository::get_by_id(&database, 1)
                    .await
                    .expect("provider should load")
                    .upstream_sources
                    .len(),
                2
            );
        })
        .await;
    }

    #[tokio::test]
    async fn reported_cost_profile_is_typed_validated_and_retained_across_source_lifecycle() {
        let database =
            TestDatabase::new_sqlite_default("upstream-source-reported-cost-profile.sqlite").await;
        (async {
            crate::provider::ProviderRepository::create_optional(&database, &provider(21), None)
                .await
                .expect("compatible provider should create");
            crate::provider::ProviderRepository::create_optional(&database, &provider(22), None)
                .await
                .expect("native provider should create");

            let mut compatible = source(211, 21, UpstreamProfileType::OpenaiCompatible, true, true);
            compatible.reported_cost_profile = ReportedCostProfile::OpenrouterUsageCostUsd;
            let created = crate::provider::UpstreamSourceRepository::create(&database, &compatible)
                .await
                .expect("OpenAI-compatible Source should accept OpenRouter reported cost");
            assert_eq!(
                created.reported_cost_profile,
                ReportedCostProfile::OpenrouterUsageCostUsd
            );
            assert_eq!(
                crate::provider::ProviderRepository::get_by_id(&database, 21)
                    .await
                    .expect("provider detail should load")
                    .upstream_sources[0]
                    .reported_cost_profile,
                ReportedCostProfile::OpenrouterUsageCostUsd
            );

            let disabled = crate::provider::UpstreamSourceRepository::update(
                &database,
                created.id,
                21,
                &UpdateUpstreamSourceData {
                    is_enabled: Some(false),
                    updated_at: 2,
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect("reported-cost Source should disable");
            assert_eq!(
                disabled.reported_cost_profile,
                ReportedCostProfile::OpenrouterUsageCostUsd
            );

            let reenabled = crate::provider::UpstreamSourceRepository::update(
                &database,
                created.id,
                21,
                &UpdateUpstreamSourceData {
                    is_enabled: Some(true),
                    is_default: Some(true),
                    updated_at: 3,
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect("reported-cost Source should re-enable");
            assert_eq!(
                reenabled.reported_cost_profile,
                ReportedCostProfile::OpenrouterUsageCostUsd
            );

            let deleted = apply_source_delete(&database, created.id, 21).await;
            assert_eq!(
                deleted.reported_cost_profile,
                ReportedCostProfile::OpenrouterUsageCostUsd
            );

            let mut native = source(221, 22, UpstreamProfileType::Openai, true, true);
            native.reported_cost_profile = ReportedCostProfile::OpenrouterUsageCostUsd;
            let create_error =
                crate::provider::UpstreamSourceRepository::create(&database, &native)
                    .await
                    .expect_err("native OpenAI Source must reject OpenRouter reported cost");
            assert!(matches!(
                create_error,
                SourceCreationError::Persistence(crate::error::PersistenceError::ParamInvalid(
                    Some(ref message)
                ))
                    if message
                        == "OPENROUTER_USAGE_COST_USD requires an OPENAI_COMPATIBLE upstream Source"
            ));

            let native = crate::provider::UpstreamSourceRepository::create(
                &database,
                &source(222, 22, UpstreamProfileType::Openai, true, true),
            )
            .await
            .expect("native OpenAI Source with NONE should create");
            let update_error = crate::provider::UpstreamSourceRepository::update(
                &database,
                native.id,
                22,
                &UpdateUpstreamSourceData {
                    reported_cost_profile: Some(ReportedCostProfile::OpenrouterUsageCostUsd),
                    updated_at: 4,
                    ..UpdateUpstreamSourceData::test_defaults()
                },
            )
            .await
            .expect_err("native OpenAI Source update must reject OpenRouter reported cost");
            assert!(matches!(
                update_error,
                crate::error::PersistenceError::ParamInvalid(Some(ref message))
                    if message
                        == "OPENROUTER_USAGE_COST_USD requires an OPENAI_COMPATIBLE upstream Source"
            ));
            assert_eq!(
                crate::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
                    &database, native.id, 22
                )
                .await
                .expect("failed update must leave Source readable")
                .reported_cost_profile,
                ReportedCostProfile::None
            );
        })
        .await;
    }
}
