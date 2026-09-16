use diesel::prelude::*;
use serde::Serialize;
use std::collections::HashMap;
use thiserror::Error;

use crate::error::PersistenceError;
use crate::logical_public_name::{
    LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError, validate_final_state,
    verify_impact_contract_version, verify_impact_fingerprint,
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
    LogicalPublicNameImpactRoot, LogicalPublicNameImpactRootKind, LogicalPublicNameImpactV1,
    LogicalPublicNameRegistry, LogicalPublicNameSourceState,
};
use cyder_domain::provider::{
    ProviderContractError, ProviderVersionDraft, SourceAggregate, SourceRoot, SourceVersion,
    SourceVersionDraft, UpstreamSource, wire_family,
};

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

fn map_versioned_provider_error(
    error: crate::provider::ProviderVersionedRepositoryError,
) -> PersistenceError {
    use crate::provider::ProviderVersionedRepositoryError;

    match error {
        ProviderVersionedRepositoryError::Persistence(error) => error,
        ProviderVersionedRepositoryError::Contract(ProviderContractError::DuplicateWireFamily) => {
            PersistenceError::DatabaseDup(Some(
                ProviderContractError::DuplicateWireFamily.to_string(),
            ))
        }
        ProviderVersionedRepositoryError::Contract(error) => {
            PersistenceError::ParamInvalid(Some(error.to_string()))
        }
        ProviderVersionedRepositoryError::RevisionConflict => PersistenceError::DatabaseFatal(
            Some(ProviderVersionedRepositoryError::RevisionConflict.to_string()),
        ),
        ProviderVersionedRepositoryError::InvalidPersistedEnum => {
            PersistenceError::InternalServerError(Some(
                ProviderVersionedRepositoryError::InvalidPersistedEnum.to_string(),
            ))
        }
    }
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

#[derive(Queryable)]
pub(crate) struct UpstreamSourceDb {
    id: i64,
    revision: i64,
    provider_id: i64,
    profile_type: DbUpstreamProfileType,
    reported_cost_profile: DbReportedCostProfile,
    base_url: String,
    use_proxy: bool,
    chat_completions_enabled: Option<bool>,
    chat_completions_path_override: Option<String>,
    embeddings_enabled: Option<bool>,
    embeddings_path_override: Option<String>,
    rerank_enabled: Option<bool>,
    rerank_path_override: Option<String>,
    is_enabled: bool,
    default_source_id: Option<i64>,
    deleted_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

impl UpstreamSourceDb {
    pub(crate) fn from_db(self) -> UpstreamSource {
        let is_default = self.default_source_id == Some(self.id);
        UpstreamSource {
            id: self.id,
            revision: self.revision,
            provider_id: self.provider_id,
            profile_type: self.profile_type.into(),
            reported_cost_profile: self.reported_cost_profile.into(),
            base_url: self.base_url,
            use_proxy: self.use_proxy,
            chat_completions_enabled: self.chat_completions_enabled,
            chat_completions_path_override: self.chat_completions_path_override,
            embeddings_enabled: self.embeddings_enabled,
            embeddings_path_override: self.embeddings_path_override,
            rerank_enabled: self.rerank_enabled,
            rerank_path_override: self.rerank_path_override,
            is_enabled: self.is_enabled,
            is_default,
            deleted_at: self.deleted_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

mod _postgres_model {}
mod _sqlite_model {}

macro_rules! source_projection {
    () => {
        (
            upstream_source::dsl::id,
            upstream_source::dsl::revision,
            upstream_source::dsl::provider_id,
            upstream_source::dsl::profile_type,
            upstream_source_version::dsl::reported_cost_profile,
            upstream_source_version::dsl::base_url,
            upstream_source_version::dsl::use_proxy,
            upstream_source_version::dsl::chat_completions_enabled,
            upstream_source_version::dsl::chat_completions_path_override,
            upstream_source_version::dsl::embeddings_enabled,
            upstream_source_version::dsl::embeddings_path_override,
            upstream_source_version::dsl::rerank_enabled,
            upstream_source_version::dsl::rerank_path_override,
            upstream_source_version::dsl::is_enabled,
            provider_version::dsl::default_source_id,
            upstream_source::dsl::deleted_at,
            upstream_source::dsl::created_at,
            upstream_source::dsl::updated_at,
        )
    };
}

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
                        diesel_async::RunQueryDsl::first::<Option<i64>>(
                            upstream_source::table
                                .find(source_id)
                                .select(upstream_source::dsl::deleted_at),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)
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
            let rows = diesel_async::RunQueryDsl::load::<UpstreamSourceDb>(
                upstream_source::table
                    .inner_join(
                        upstream_source_version::table.on(upstream_source_version::dsl::id
                            .eq(upstream_source::dsl::current_version_id)),
                    )
                    .inner_join(
                        provider::table.on(provider::dsl::id.eq(upstream_source::dsl::provider_id)),
                    )
                    .inner_join(
                        provider_version::table
                            .on(provider_version::dsl::id.eq(provider::dsl::current_version_id)),
                    )
                    .filter(upstream_source::dsl::provider_id.eq(provider_id_value))
                    .filter(upstream_source::dsl::deleted_at.is_null())
                    .filter(provider::dsl::deleted_at.is_null())
                    .order(upstream_source::dsl::id.asc())
                    .select(source_projection!()),
                &mut **conn,
            )
            .await
            .map_err(PersistenceError::from)?;
            Ok(rows.into_iter().map(UpstreamSourceDb::from_db).collect())
        })
    }

    pub async fn list_active_for_provider_ids(
        database: &DatabaseRuntime,
        provider_ids: &[i64],
    ) -> DbResult<HashMap<i64, Vec<UpstreamSource>>> {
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
        let mut grouped = HashMap::new();
        for source in async_db_execute!(connection as conn, {
            diesel_async::RunQueryDsl::load::<UpstreamSourceDb>(
                upstream_source::table
                    .inner_join(
                        upstream_source_version::table.on(upstream_source_version::dsl::id
                            .eq(upstream_source::dsl::current_version_id)),
                    )
                    .inner_join(
                        provider::table.on(provider::dsl::id.eq(upstream_source::dsl::provider_id)),
                    )
                    .inner_join(
                        provider_version::table
                            .on(provider_version::dsl::id.eq(provider::dsl::current_version_id)),
                    )
                    .filter(upstream_source::dsl::provider_id.eq_any(provider_ids))
                    .filter(upstream_source::dsl::deleted_at.is_null())
                    .filter(provider::dsl::deleted_at.is_null())
                    .order((
                        upstream_source::dsl::provider_id.asc(),
                        upstream_source::dsl::id.asc(),
                    ))
                    .select(source_projection!()),
                &mut **conn,
            )
            .await
            .map_err(PersistenceError::from)
        })? {
            let source = source.from_db();
            grouped
                .entry(source.provider_id)
                .or_insert_with(Vec::new)
                .push(source);
        }
        Ok(grouped)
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
        let before =
            crate::logical_public_name::LogicalPublicNameRepository::snapshot(database).await?;
        let mut after = before.clone();
        after.state.sources.push(LogicalPublicNameSourceState {
            source_id: new_source.id,
            provider_id: new_source.provider_id,
            enabled: new_source.is_enabled,
            deleted: false,
        });
        after.registry = LogicalPublicNameRegistry::build(&after.state);
        let impact_root = source_creation_impact_root(&before, &after, new_source.id);
        validate_final_state(&impact_root, &before, &after)?;
        let source = SourceAggregate {
            root: SourceRoot {
                id: new_source.id,
                provider_id: new_source.provider_id,
                current_version_id: new_source.id,
                wire_family: wire_family(new_source.profile_type),
                profile_type: new_source.profile_type,
                revision: 0,
                deleted_at: None,
                created_at: new_source.created_at,
                updated_at: new_source.updated_at,
            },
            current: SourceVersion {
                id: new_source.id,
                source_id: new_source.id,
                version_no: 1,
                is_enabled: new_source.is_enabled,
                reported_cost_profile: new_source.reported_cost_profile,
                base_url: new_source.base_url.clone(),
                use_proxy: new_source.use_proxy,
                chat_completions_enabled: new_source.chat_completions_enabled,
                chat_completions_path_override: new_source.chat_completions_path_override.clone(),
                embeddings_enabled: new_source.embeddings_enabled,
                embeddings_path_override: new_source.embeddings_path_override.clone(),
                rerank_enabled: new_source.rerank_enabled,
                rerank_path_override: new_source.rerank_path_override.clone(),
                created_at: new_source.created_at,
            },
        };
        crate::provider::ProviderVersionedRepository::create_source(database, source)
            .await
            .map_err(map_versioned_provider_error)
            .map_err(SourceCreationError::Persistence)?;
        if new_source.is_default {
            let provider =
                crate::provider::ProviderVersionedRepository::get(database, new_source.provider_id)
                    .await
                    .map_err(map_versioned_provider_error)
                    .map_err(SourceCreationError::Persistence)?;
            crate::provider::ProviderVersionedRepository::update_provider(
                database,
                provider.root.id,
                provider.root.revision,
                database.id_generator().generate_id(),
                new_source.updated_at,
                ProviderVersionDraft {
                    name: provider.current.name,
                    is_enabled: provider.current.is_enabled,
                    credential_selection_mode: provider.current.credential_selection_mode,
                    default_source_id: Some(new_source.id),
                },
                provider.root.balance_query_config,
            )
            .await
            .map_err(|error| {
                SourceCreationError::Persistence(PersistenceError::DatabaseFatal(Some(
                    error.to_string(),
                )))
            })?;
        }
        Self::get_active_by_id_for_provider(database, new_source.id, new_source.provider_id)
            .await
            .map_err(SourceCreationError::from)
    }

    pub async fn get_active_by_id_for_provider(
        database: &DatabaseRuntime,
        source_id_value: i64,
        provider_id_value: i64,
    ) -> DbResult<UpstreamSource> {
        let sources = Self::list_active_by_provider_id(database, provider_id_value).await?;
        sources
            .into_iter()
            .find(|source| source.id == source_id_value)
            .ok_or_else(|| {
                PersistenceError::NotFound(Some(format!(
                    "upstream source {source_id_value} not found for provider {provider_id_value}"
                )))
            })
    }

    pub async fn update(
        database: &DatabaseRuntime,
        source_id_value: i64,
        provider_id_value: i64,
        update: &UpdateUpstreamSourceData,
    ) -> DbResult<UpstreamSource> {
        let provider =
            crate::provider::ProviderVersionedRepository::get(database, provider_id_value)
                .await
                .map_err(map_versioned_provider_error)?;
        let current = provider
            .sources
            .iter()
            .find(|source| source.root.id == source_id_value && source.root.deleted_at.is_none())
            .cloned()
            .ok_or_else(|| {
                PersistenceError::NotFound(Some(format!(
                    "upstream source {source_id_value} not found for provider {provider_id_value}"
                )))
            })?;
        let draft = SourceVersionDraft {
            is_enabled: update.is_enabled.unwrap_or(current.current.is_enabled),
            reported_cost_profile: update
                .reported_cost_profile
                .unwrap_or(current.current.reported_cost_profile),
            base_url: update
                .base_url
                .clone()
                .unwrap_or_else(|| current.current.base_url.clone()),
            use_proxy: update.use_proxy.unwrap_or(current.current.use_proxy),
            chat_completions_enabled: update
                .chat_completions_enabled
                .or(current.current.chat_completions_enabled),
            chat_completions_path_override: update
                .chat_completions_path_override
                .clone()
                .unwrap_or_else(|| current.current.chat_completions_path_override.clone()),
            embeddings_enabled: update
                .embeddings_enabled
                .or(current.current.embeddings_enabled),
            embeddings_path_override: update
                .embeddings_path_override
                .clone()
                .unwrap_or_else(|| current.current.embeddings_path_override.clone()),
            rerank_enabled: update.rerank_enabled.or(current.current.rerank_enabled),
            rerank_path_override: update
                .rerank_path_override
                .clone()
                .unwrap_or_else(|| current.current.rerank_path_override.clone()),
        };
        if update.is_default == Some(true) && !draft.is_enabled {
            return Err(PersistenceError::ParamInvalid(Some(
                "a default upstream source must be enabled".to_string(),
            )));
        }
        validate_reported_cost_profile(current.root.profile_type, draft.reported_cost_profile)?;
        let disabling_current_default =
            !draft.is_enabled && provider.current.default_source_id == Some(source_id_value);
        if disabling_current_default {
            crate::provider::ProviderVersionedRepository::update_provider(
                database,
                provider_id_value,
                provider.root.revision,
                database.id_generator().generate_id(),
                update.updated_at,
                ProviderVersionDraft {
                    name: provider.current.name.clone(),
                    is_enabled: provider.current.is_enabled,
                    credential_selection_mode: provider.current.credential_selection_mode,
                    default_source_id: None,
                },
                provider.root.balance_query_config.clone(),
            )
            .await
            .map_err(map_versioned_provider_error)?;
        }
        crate::provider::ProviderVersionedRepository::update_source(
            database,
            provider_id_value,
            source_id_value,
            current.root.revision,
            database.id_generator().generate_id(),
            update.updated_at,
            draft,
        )
        .await
        .map_err(map_versioned_provider_error)?;
        if update.is_default.is_some() {
            let refreshed =
                crate::provider::ProviderVersionedRepository::get(database, provider_id_value)
                    .await
                    .map_err(map_versioned_provider_error)?;
            let default_source_id = if update.is_default == Some(true) {
                Some(source_id_value)
            } else if refreshed.current.default_source_id == Some(source_id_value) {
                None
            } else {
                refreshed.current.default_source_id
            };
            crate::provider::ProviderVersionedRepository::update_provider(
                database,
                provider_id_value,
                refreshed.root.revision,
                database.id_generator().generate_id(),
                update.updated_at,
                ProviderVersionDraft {
                    name: refreshed.current.name,
                    is_enabled: refreshed.current.is_enabled,
                    credential_selection_mode: refreshed.current.credential_selection_mode,
                    default_source_id,
                },
                refreshed.root.balance_query_config,
            )
            .await
            .map_err(map_versioned_provider_error)?;
        }
        Self::get_active_by_id_for_provider(database, source_id_value, provider_id_value).await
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
        Self::get_active_by_id_for_provider(database, source_id_value, provider_id_value).await?;
        let before =
            crate::logical_public_name::LogicalPublicNameRepository::snapshot(database).await?;
        let public_name_impact = build_source_deletion_impact(&before, source_id_value)?;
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

    pub async fn apply_delete(
        database: &DatabaseRuntime,
        source_id_value: i64,
        provider_id_value: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<UpstreamSource, SourceDeletionError> {
        verify_impact_contract_version(contract_version)?;
        let preview = Self::preview_delete(database, source_id_value, provider_id_value).await?;
        verify_impact_fingerprint(state_fingerprint, &preview.public_name_impact)?;
        let mut source =
            Self::get_active_by_id_for_provider(database, source_id_value, provider_id_value)
                .await?;
        let provider =
            crate::provider::ProviderVersionedRepository::get(database, provider_id_value)
                .await
                .map_err(|error| {
                    SourceDeletionError::Persistence(PersistenceError::DatabaseFatal(Some(
                        error.to_string(),
                    )))
                })?;
        let now = chrono::Utc::now().timestamp_millis();
        if provider.current.default_source_id == Some(source_id_value) {
            crate::provider::ProviderVersionedRepository::update_provider(
                database,
                provider_id_value,
                provider.root.revision,
                database.id_generator().generate_id(),
                now,
                ProviderVersionDraft {
                    name: provider.current.name,
                    is_enabled: provider.current.is_enabled,
                    credential_selection_mode: provider.current.credential_selection_mode,
                    default_source_id: None,
                },
                provider.root.balance_query_config,
            )
            .await
            .map_err(|error| {
                SourceDeletionError::Persistence(PersistenceError::DatabaseFatal(Some(
                    error.to_string(),
                )))
            })?;
        }
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    upstream_source::table
                                        .filter(upstream_source::dsl::id.eq(source_id_value))
                                        .filter(
                                            upstream_source::dsl::provider_id.eq(provider_id_value),
                                        )
                                        .filter(upstream_source::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    upstream_source::dsl::deleted_at.eq(now),
                                    upstream_source::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if affected != 1 {
                                return Err(PersistenceError::NotFound(Some(format!(
                                    "upstream source {source_id_value} not found"
                                ))));
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    request_patch_variant::table
                                        .filter(
                                            request_patch_variant::dsl::source_id
                                                .eq(source_id_value),
                                        )
                                        .filter(request_patch_variant::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    request_patch_variant::dsl::deleted_at.eq(now),
                                    request_patch_variant::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await?;
        source.deleted_at = Some(now);
        source.is_enabled = false;
        source.is_default = false;
        source.updated_at = now;
        Ok(source)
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
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let current_version_id = diesel_async::RunQueryDsl::first::<i64>(
                                upstream_source::table
                                    .find(source_id)
                                    .select(upstream_source::dsl::current_version_id),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(upstream_source::table.find(source_id)).set((
                                    upstream_source::dsl::profile_type
                                        .eq(DbUpstreamProfileType::from(profile_type)),
                                    upstream_source::dsl::updated_at.eq(updated_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    upstream_source_version::table.find(current_version_id),
                                )
                                .set((
                                    upstream_source_version::dsl::reported_cost_profile
                                        .eq(DbReportedCostProfile::from(ReportedCostProfile::None)),
                                    upstream_source_version::dsl::base_url.eq(base_url),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            Ok(())
                        })
                        .await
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
                        diesel_async::RunQueryDsl::execute(
                            diesel::delete(upstream_source::table.find(source_id)),
                            &mut **conn,
                        )
                        .await
                        .map(|_| ())
                        .map_err(PersistenceError::from)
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
            assert_eq!(historical[0].rules.len(), 1);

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
