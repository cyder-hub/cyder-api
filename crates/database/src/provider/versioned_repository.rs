use std::collections::BTreeMap;
use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use cyder_domain::enums::{ProviderApiKeyMode, ReportedCostProfile, UpstreamProfileType};
use cyder_domain::provider::balance::ProviderBalanceQueryConfig;
use cyder_domain::provider::{
    ProviderCatalogAggregate, ProviderContractError, ProviderCurrentMutationPlan,
    ProviderMutationPlan, ProviderRoot, ProviderVersion, ProviderVersionDraft, SourceAggregate,
    SourceMutationPlan, SourceRoot, SourceVersion, SourceVersionDraft, UpstreamWireFamily,
};

mod _postgres_model {}
mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum ProviderVersionedRepositoryError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Contract(#[from] ProviderContractError),
    #[error("Provider aggregate revision changed before commit")]
    RevisionConflict,
    #[error("persisted Provider aggregate contains an unknown enum value")]
    InvalidPersistedEnum,
}

impl From<diesel::result::Error> for ProviderVersionedRepositoryError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(PersistenceError::from(error))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionedWriteOutcome {
    Noop,
    Updated {
        root_id: i64,
        revision: i64,
    },
    Appended {
        root_id: i64,
        version_id: i64,
        revision: i64,
    },
}

pub struct ProviderVersionedRepository;

impl ProviderVersionedRepository {
    /// Load the complete live Provider catalog with two bounded queries.
    ///
    /// The query count is independent of Provider and Source cardinality so a
    /// catalog reload cannot regress into per-Provider or per-Source reads.
    pub async fn list(
        database: &DatabaseRuntime,
    ) -> Result<Vec<ProviderCatalogAggregate>, ProviderVersionedRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let provider_rows = diesel_async::RunQueryDsl::load::<(
                            i64,
                            i64,
                            String,
                            String,
                            Option<String>,
                            i64,
                            Option<i64>,
                            i64,
                            i64,
                            i64,
                            i64,
                            i64,
                            String,
                            bool,
                            String,
                            Option<i64>,
                            i64,
                        )>(
                            provider::table
                                .inner_join(provider_version::table.on(
                                    provider_version::dsl::id.eq(provider::dsl::current_version_id),
                                ))
                                .filter(provider::dsl::deleted_at.is_null())
                                .order(provider::dsl::id.asc())
                                .select((
                                    provider::dsl::id,
                                    provider::dsl::current_version_id,
                                    provider::dsl::provider_key,
                                    provider::dsl::current_name,
                                    provider::dsl::balance_query_config_json,
                                    provider::dsl::revision,
                                    provider::dsl::deleted_at,
                                    provider::dsl::created_at,
                                    provider::dsl::updated_at,
                                    provider_version::dsl::id,
                                    provider_version::dsl::provider_id,
                                    provider_version::dsl::version_no,
                                    provider_version::dsl::name,
                                    provider_version::dsl::is_enabled,
                                    provider_version::dsl::credential_selection_mode,
                                    provider_version::dsl::default_source_id,
                                    provider_version::dsl::created_at,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let source_rows = diesel_async::RunQueryDsl::load::<(
                            i64,
                            i64,
                            i64,
                            String,
                            String,
                            i64,
                            Option<i64>,
                            i64,
                            i64,
                            i64,
                            i64,
                            i64,
                            bool,
                            String,
                            String,
                            bool,
                            Option<bool>,
                            Option<String>,
                            Option<bool>,
                            Option<String>,
                            Option<bool>,
                            Option<String>,
                            i64,
                        )>(
                            upstream_source::table
                                .inner_join(
                                    upstream_source_version::table
                                        .on(upstream_source_version::dsl::id
                                            .eq(upstream_source::dsl::current_version_id)),
                                )
                                .filter(upstream_source::dsl::deleted_at.is_null())
                                .order((
                                    upstream_source::dsl::provider_id.asc(),
                                    upstream_source::dsl::id.asc(),
                                ))
                                .select((
                                    upstream_source::dsl::id,
                                    upstream_source::dsl::provider_id,
                                    upstream_source::dsl::current_version_id,
                                    upstream_source::dsl::wire_family,
                                    upstream_source::dsl::profile_type,
                                    upstream_source::dsl::revision,
                                    upstream_source::dsl::deleted_at,
                                    upstream_source::dsl::created_at,
                                    upstream_source::dsl::updated_at,
                                    upstream_source_version::dsl::id,
                                    upstream_source_version::dsl::source_id,
                                    upstream_source_version::dsl::version_no,
                                    upstream_source_version::dsl::is_enabled,
                                    upstream_source_version::dsl::reported_cost_profile,
                                    upstream_source_version::dsl::base_url,
                                    upstream_source_version::dsl::use_proxy,
                                    upstream_source_version::dsl::chat_completions_enabled,
                                    upstream_source_version::dsl::chat_completions_path_override,
                                    upstream_source_version::dsl::embeddings_enabled,
                                    upstream_source_version::dsl::embeddings_path_override,
                                    upstream_source_version::dsl::rerank_enabled,
                                    upstream_source_version::dsl::rerank_path_override,
                                    upstream_source_version::dsl::created_at,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;

                        let mut sources_by_provider = BTreeMap::<i64, Vec<SourceAggregate>>::new();
                        for row in source_rows {
                            sources_by_provider
                                .entry(row.1)
                                .or_default()
                                .push(SourceAggregate {
                                    root: SourceRoot {
                                        id: row.0,
                                        provider_id: row.1,
                                        current_version_id: row.2,
                                        wire_family: parse_wire_family(&row.3)?,
                                        profile_type: parse_profile(&row.4)?,
                                        revision: row.5,
                                        deleted_at: row.6,
                                        created_at: row.7,
                                        updated_at: row.8,
                                    },
                                    current: SourceVersion {
                                        id: row.9,
                                        source_id: row.10,
                                        version_no: row.11,
                                        is_enabled: row.12,
                                        reported_cost_profile: parse_reported_cost(&row.13)?,
                                        base_url: row.14,
                                        use_proxy: row.15,
                                        chat_completions_enabled: row.16,
                                        chat_completions_path_override: row.17,
                                        embeddings_enabled: row.18,
                                        embeddings_path_override: row.19,
                                        rerank_enabled: row.20,
                                        rerank_path_override: row.21,
                                        created_at: row.22,
                                    },
                                });
                        }
                        provider_rows
                            .into_iter()
                            .map(|row| {
                                let aggregate = ProviderCatalogAggregate {
                                    root: ProviderRoot {
                                        id: row.0,
                                        current_version_id: row.1,
                                        provider_key: row.2,
                                        current_name: row.3,
                                        balance_query_config:
                                            crate::provider::deserialize_balance_query_config(
                                                row.4,
                                            )?,
                                        revision: row.5,
                                        deleted_at: row.6,
                                        created_at: row.7,
                                        updated_at: row.8,
                                    },
                                    current: ProviderVersion {
                                        id: row.9,
                                        provider_id: row.10,
                                        version_no: row.11,
                                        name: row.12,
                                        is_enabled: row.13,
                                        credential_selection_mode: parse_credential_mode(&row.14)?,
                                        default_source_id: row.15,
                                        created_at: row.16,
                                    },
                                    sources: sources_by_provider.remove(&row.0).unwrap_or_default(),
                                };
                                aggregate.validate()?;
                                Ok(aggregate)
                            })
                            .collect::<Result<Vec<_>, ProviderVersionedRepositoryError>>()
                    })
                })
            })
            .await
    }

    pub async fn get(
        database: &DatabaseRuntime,
        provider_id: i64,
    ) -> Result<ProviderCatalogAggregate, ProviderVersionedRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        crate::r99_load_provider_aggregate!(conn, provider_id)
                    })
                })
            })
            .await
    }

    pub async fn create(
        database: &DatabaseRuntime,
        aggregate: ProviderCatalogAggregate,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        aggregate.validate()?;
        let provider_id = aggregate.root.id;
        let version_id = aggregate.current.id;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            crate::r99_insert_provider_root!(conn, &aggregate.root)?;
                            for source in &aggregate.sources {
                                crate::r99_insert_source_root!(conn, &source.root)?;
                                crate::r99_insert_source_version!(conn, &source.current)?;
                            }
                            crate::r99_insert_provider_version!(conn, &aggregate.current)?;
                            Ok(VersionedWriteOutcome::Appended {
                                root_id: provider_id,
                                version_id,
                                revision: aggregate.root.revision,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn update_provider(
        database: &DatabaseRuntime,
        provider_id: i64,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ProviderVersionDraft,
        balance_query_config: Option<ProviderBalanceQueryConfig>,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let aggregate = crate::r99_load_provider_aggregate!(conn, provider_id)?;
                            match aggregate.plan_current_update(
                                expected_revision,
                                new_version_id,
                                now,
                                draft,
                                balance_query_config,
                            )? {
                                ProviderCurrentMutationPlan::Noop => {
                                    Ok(VersionedWriteOutcome::Noop)
                                }
                                ProviderCurrentMutationPlan::UpdateRoot {
                                    expected_revision,
                                    new_revision,
                                    balance_query_config,
                                } => {
                                    let balance_query_config_json =
                                        crate::provider::serialize_balance_query_config(
                                            &balance_query_config,
                                        )?;
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::update(
                                            provider::table
                                                .filter(provider::dsl::id.eq(provider_id))
                                                .filter(
                                                    provider::dsl::revision.eq(expected_revision),
                                                )
                                                .filter(provider::dsl::deleted_at.is_null()),
                                        )
                                        .set((
                                            provider::dsl::balance_query_config_json
                                                .eq(balance_query_config_json),
                                            provider::dsl::revision.eq(new_revision),
                                            provider::dsl::updated_at.eq(now),
                                        )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(PersistenceError::from)?;
                                    if affected != 1 {
                                        return Err(
                                            ProviderVersionedRepositoryError::RevisionConflict,
                                        );
                                    }
                                    Ok(VersionedWriteOutcome::Updated {
                                        root_id: provider_id,
                                        revision: new_revision,
                                    })
                                }
                                ProviderCurrentMutationPlan::AppendVersion {
                                    expected_revision,
                                    new_revision,
                                    version,
                                    balance_query_config,
                                } => {
                                    let balance_query_config_json =
                                        crate::provider::serialize_balance_query_config(
                                            &balance_query_config,
                                        )?;
                                    crate::r99_insert_provider_version!(conn, &version)?;
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::update(
                                            provider::table
                                                .filter(provider::dsl::id.eq(provider_id))
                                                .filter(
                                                    provider::dsl::revision.eq(expected_revision),
                                                )
                                                .filter(provider::dsl::deleted_at.is_null()),
                                        )
                                        .set((
                                            provider::dsl::current_version_id.eq(version.id),
                                            provider::dsl::current_name.eq(&version.name),
                                            provider::dsl::balance_query_config_json
                                                .eq(balance_query_config_json),
                                            provider::dsl::revision.eq(new_revision),
                                            provider::dsl::updated_at.eq(now),
                                        )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(PersistenceError::from)?;
                                    if affected != 1 {
                                        return Err(
                                            ProviderVersionedRepositoryError::RevisionConflict,
                                        );
                                    }
                                    Ok(VersionedWriteOutcome::Appended {
                                        root_id: provider_id,
                                        version_id: version.id,
                                        revision: new_revision,
                                    })
                                }
                            }
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn update_source(
        database: &DatabaseRuntime,
        provider_id: i64,
        source_id: i64,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: SourceVersionDraft,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        let default_clear_version_id = database.id_generator().generate_id();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let mut provider =
                                crate::r99_load_provider_aggregate!(conn, provider_id)?;
                            let source_index = provider
                                .sources
                                .iter()
                                .position(|source| source.root.id == source_id)
                                .ok_or_else(|| {
                                    ProviderVersionedRepositoryError::Persistence(
                                        PersistenceError::NotFound(Some(format!(
                                            "Source {source_id} was not found for Provider {provider_id}"
                                        ))),
                                    )
                                })?;
                            let source = provider.sources[source_index].clone();
                            let clear_default_plan = if !draft.is_enabled
                                && provider.current.default_source_id == Some(source_id)
                            {
                                Some(provider.plan_update(
                                    provider.root.revision,
                                    default_clear_version_id,
                                    now,
                                    ProviderVersionDraft {
                                        name: provider.current.name.clone(),
                                        is_enabled: provider.current.is_enabled,
                                        credential_selection_mode: provider
                                            .current
                                            .credential_selection_mode
                                            .clone(),
                                        default_source_id: None,
                                    },
                                )?)
                            } else {
                                None
                            };
                            match source.plan_update(
                                expected_revision,
                                new_version_id,
                                now,
                                draft,
                            )? {
                                SourceMutationPlan::Noop => Ok(VersionedWriteOutcome::Noop),
                                SourceMutationPlan::AppendVersion {
                                    expected_revision,
                                    new_revision,
                                    version,
                                } => {
                                    provider.sources[source_index].root.current_version_id =
                                        version.id;
                                    provider.sources[source_index].root.revision = new_revision;
                                    provider.sources[source_index].root.updated_at = now;
                                    provider.sources[source_index].current = version.clone();
                                    let provider_version = match clear_default_plan {
                                        Some(ProviderMutationPlan::AppendVersion {
                                            expected_revision,
                                            new_revision,
                                            version,
                                        }) => {
                                            provider.root.current_version_id = version.id;
                                            provider.root.current_name = version.name.clone();
                                            provider.root.revision = new_revision;
                                            provider.root.updated_at = now;
                                            provider.current = version.clone();
                                            Some((expected_revision, version))
                                        }
                                        Some(ProviderMutationPlan::Noop) | None => None,
                                    };
                                    provider.validate()?;
                                    if let Some((provider_expected_revision, provider_version)) =
                                        provider_version
                                    {
                                        crate::r99_insert_provider_version!(conn, &provider_version)?;
                                        let affected = diesel_async::RunQueryDsl::execute(
                                            diesel::update(
                                                provider::table
                                                    .filter(provider::dsl::id.eq(provider_id))
                                                    .filter(
                                                        provider::dsl::revision
                                                            .eq(provider_expected_revision),
                                                    )
                                                    .filter(provider::dsl::deleted_at.is_null()),
                                            )
                                            .set((
                                                provider::dsl::current_version_id
                                                    .eq(provider_version.id),
                                                provider::dsl::current_name
                                                    .eq(&provider_version.name),
                                                provider::dsl::revision.eq(provider.root.revision),
                                                provider::dsl::updated_at.eq(now),
                                            )),
                                            &mut *conn,
                                        )
                                        .await
                                        .map_err(PersistenceError::from)?;
                                        if affected != 1 {
                                            return Err(
                                                ProviderVersionedRepositoryError::RevisionConflict,
                                            );
                                        }
                                    }
                                    crate::r99_insert_source_version!(conn, &version)?;
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::update(
                                            upstream_source::table
                                                .filter(upstream_source::dsl::id.eq(source_id))
                                                .filter(
                                                    upstream_source::dsl::provider_id
                                                        .eq(provider_id),
                                                )
                                                .filter(
                                                    upstream_source::dsl::revision
                                                        .eq(expected_revision),
                                                )
                                                .filter(upstream_source::dsl::deleted_at.is_null()),
                                        )
                                        .set((
                                            upstream_source::dsl::current_version_id.eq(version.id),
                                            upstream_source::dsl::revision.eq(new_revision),
                                            upstream_source::dsl::updated_at.eq(now),
                                        )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(PersistenceError::from)?;
                                    if affected != 1 {
                                        return Err(
                                            ProviderVersionedRepositoryError::RevisionConflict,
                                        );
                                    }
                                    Ok(VersionedWriteOutcome::Appended {
                                        root_id: source_id,
                                        version_id: version.id,
                                        revision: new_revision,
                                    })
                                }
                            }
                        })
                        .await
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn append_source_version_unchecked_for_test(
        database: &DatabaseRuntime,
        provider_id: i64,
        source_id: i64,
        new_version_id: i64,
        now: i64,
        draft: SourceVersionDraft,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let provider = crate::r99_load_provider_aggregate!(conn, provider_id)?;
                            let source = provider
                                .sources
                                .iter()
                                .find(|source| {
                                    source.root.id == source_id
                                        && source.root.deleted_at.is_none()
                                })
                                .ok_or_else(|| {
                                    ProviderVersionedRepositoryError::Persistence(
                                        PersistenceError::NotFound(Some(format!(
                                            "Source {source_id} was not found for Provider {provider_id}"
                                        ))),
                                    )
                                })?;
                            let new_revision = source
                                .root
                                .revision
                                .checked_add(1)
                                .ok_or(ProviderContractError::Overflow)?;
                            let version = SourceVersion {
                                id: new_version_id,
                                source_id,
                                version_no: source
                                    .current
                                    .version_no
                                    .checked_add(1)
                                    .ok_or(ProviderContractError::Overflow)?,
                                is_enabled: draft.is_enabled,
                                reported_cost_profile: draft.reported_cost_profile,
                                base_url: draft.base_url,
                                use_proxy: draft.use_proxy,
                                chat_completions_enabled: draft.chat_completions_enabled,
                                chat_completions_path_override: draft
                                    .chat_completions_path_override,
                                embeddings_enabled: draft.embeddings_enabled,
                                embeddings_path_override: draft.embeddings_path_override,
                                rerank_enabled: draft.rerank_enabled,
                                rerank_path_override: draft.rerank_path_override,
                                created_at: now,
                            };
                            crate::r99_insert_source_version!(conn, &version)?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    upstream_source::table
                                        .filter(upstream_source::dsl::id.eq(source_id))
                                        .filter(upstream_source::dsl::provider_id.eq(provider_id))
                                        .filter(
                                            upstream_source::dsl::revision
                                                .eq(source.root.revision),
                                        )
                                        .filter(upstream_source::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    upstream_source::dsl::current_version_id.eq(version.id),
                                    upstream_source::dsl::revision.eq(new_revision),
                                    upstream_source::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if affected != 1 {
                                return Err(ProviderVersionedRepositoryError::RevisionConflict);
                            }
                            Ok(VersionedWriteOutcome::Appended {
                                root_id: source_id,
                                version_id: version.id,
                                revision: new_revision,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn create_source(
        database: &DatabaseRuntime,
        source: SourceAggregate,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        source.validate()?;
        let provider_id = source.root.provider_id;
        let source_id = source.root.id;
        let version_id = source.current.id;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let mut provider =
                                crate::r99_load_provider_aggregate!(conn, provider_id)?;
                            provider.sources.push(source.clone());
                            provider.validate()?;
                            crate::r99_insert_source_root!(conn, &source.root)?;
                            crate::r99_insert_source_version!(conn, &source.current)?;
                            Ok(VersionedWriteOutcome::Appended {
                                root_id: source_id,
                                version_id,
                                revision: source.root.revision,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}

#[macro_export]
macro_rules! r99_load_provider_aggregate {
    ($conn:ident, $provider_id:expr) => {{
        let root = diesel_async::RunQueryDsl::first::<(
            i64,
            i64,
            String,
            String,
            Option<String>,
            i64,
            Option<i64>,
            i64,
            i64,
        )>(
            provider::table
                .filter(provider::dsl::id.eq($provider_id))
                .filter(provider::dsl::deleted_at.is_null())
                .select((
                    provider::dsl::id,
                    provider::dsl::current_version_id,
                    provider::dsl::provider_key,
                    provider::dsl::current_name,
                    provider::dsl::balance_query_config_json,
                    provider::dsl::revision,
                    provider::dsl::deleted_at,
                    provider::dsl::created_at,
                    provider::dsl::updated_at,
                )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        let current = $crate::r99_load_provider_version!($conn, root.0, root.1)?;
        let source_roots = diesel_async::RunQueryDsl::load::<(
            i64,
            i64,
            i64,
            String,
            String,
            i64,
            Option<i64>,
            i64,
            i64,
        )>(
            upstream_source::table
                .filter(upstream_source::dsl::provider_id.eq(root.0))
                .filter(upstream_source::dsl::deleted_at.is_null())
                .order(upstream_source::dsl::id.asc())
                .select((
                    upstream_source::dsl::id,
                    upstream_source::dsl::provider_id,
                    upstream_source::dsl::current_version_id,
                    upstream_source::dsl::wire_family,
                    upstream_source::dsl::profile_type,
                    upstream_source::dsl::revision,
                    upstream_source::dsl::deleted_at,
                    upstream_source::dsl::created_at,
                    upstream_source::dsl::updated_at,
                )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        let mut sources = Vec::with_capacity(source_roots.len());
        for row in source_roots {
            let version = $crate::r99_load_source_version!($conn, row.0, row.2)?;
            sources.push(SourceAggregate {
                root: SourceRoot {
                    id: row.0,
                    provider_id: row.1,
                    current_version_id: row.2,
                    wire_family: parse_wire_family(&row.3)?,
                    profile_type: parse_profile(&row.4)?,
                    revision: row.5,
                    deleted_at: row.6,
                    created_at: row.7,
                    updated_at: row.8,
                },
                current: version,
            });
        }
        let aggregate = ProviderCatalogAggregate {
            root: ProviderRoot {
                id: root.0,
                current_version_id: root.1,
                provider_key: root.2,
                current_name: root.3,
                balance_query_config: $crate::provider::deserialize_balance_query_config(root.4)?,
                revision: root.5,
                deleted_at: root.6,
                created_at: root.7,
                updated_at: root.8,
            },
            current,
            sources,
        };
        aggregate.validate()?;
        Ok::<_, ProviderVersionedRepositoryError>(aggregate)
    }};
}

#[macro_export]
macro_rules! r99_load_provider_version {
    ($conn:ident, $provider_id:expr, $version_id:expr) => {{
        let row = diesel_async::RunQueryDsl::first::<(
            i64,
            i64,
            i64,
            String,
            bool,
            String,
            Option<i64>,
            i64,
        )>(
            provider_version::table
                .filter(provider_version::dsl::id.eq($version_id))
                .filter(provider_version::dsl::provider_id.eq($provider_id))
                .select((
                    provider_version::dsl::id,
                    provider_version::dsl::provider_id,
                    provider_version::dsl::version_no,
                    provider_version::dsl::name,
                    provider_version::dsl::is_enabled,
                    provider_version::dsl::credential_selection_mode,
                    provider_version::dsl::default_source_id,
                    provider_version::dsl::created_at,
                )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        Ok::<_, ProviderVersionedRepositoryError>(ProviderVersion {
            id: row.0,
            provider_id: row.1,
            version_no: row.2,
            name: row.3,
            is_enabled: row.4,
            credential_selection_mode: parse_credential_mode(&row.5)?,
            default_source_id: row.6,
            created_at: row.7,
        })
    }};
}

#[macro_export]
macro_rules! r99_load_source_aggregate {
    ($conn:ident, $provider_id:expr, $source_id:expr) => {{
        let row = diesel_async::RunQueryDsl::first::<(
            i64,
            i64,
            i64,
            String,
            String,
            i64,
            Option<i64>,
            i64,
            i64,
        )>(
            upstream_source::table
                .filter(upstream_source::dsl::id.eq($source_id))
                .filter(upstream_source::dsl::provider_id.eq($provider_id))
                .filter(upstream_source::dsl::deleted_at.is_null())
                .select((
                    upstream_source::dsl::id,
                    upstream_source::dsl::provider_id,
                    upstream_source::dsl::current_version_id,
                    upstream_source::dsl::wire_family,
                    upstream_source::dsl::profile_type,
                    upstream_source::dsl::revision,
                    upstream_source::dsl::deleted_at,
                    upstream_source::dsl::created_at,
                    upstream_source::dsl::updated_at,
                )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        let aggregate = SourceAggregate {
            root: SourceRoot {
                id: row.0,
                provider_id: row.1,
                current_version_id: row.2,
                wire_family: parse_wire_family(&row.3)?,
                profile_type: parse_profile(&row.4)?,
                revision: row.5,
                deleted_at: row.6,
                created_at: row.7,
                updated_at: row.8,
            },
            current: $crate::r99_load_source_version!($conn, row.0, row.2)?,
        };
        aggregate.validate()?;
        Ok::<_, ProviderVersionedRepositoryError>(aggregate)
    }};
}

#[macro_export]
macro_rules! r99_load_source_version {
    ($conn:ident, $source_id:expr, $version_id:expr) => {{
        let row = diesel_async::RunQueryDsl::first::<(
            i64,
            i64,
            i64,
            bool,
            String,
            String,
            bool,
            Option<bool>,
            Option<String>,
            Option<bool>,
            Option<String>,
            Option<bool>,
            Option<String>,
            i64,
        )>(
            upstream_source_version::table
                .filter(upstream_source_version::dsl::id.eq($version_id))
                .filter(upstream_source_version::dsl::source_id.eq($source_id))
                .select((
                    upstream_source_version::dsl::id,
                    upstream_source_version::dsl::source_id,
                    upstream_source_version::dsl::version_no,
                    upstream_source_version::dsl::is_enabled,
                    upstream_source_version::dsl::reported_cost_profile,
                    upstream_source_version::dsl::base_url,
                    upstream_source_version::dsl::use_proxy,
                    upstream_source_version::dsl::chat_completions_enabled,
                    upstream_source_version::dsl::chat_completions_path_override,
                    upstream_source_version::dsl::embeddings_enabled,
                    upstream_source_version::dsl::embeddings_path_override,
                    upstream_source_version::dsl::rerank_enabled,
                    upstream_source_version::dsl::rerank_path_override,
                    upstream_source_version::dsl::created_at,
                )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        Ok::<_, ProviderVersionedRepositoryError>(SourceVersion {
            id: row.0,
            source_id: row.1,
            version_no: row.2,
            is_enabled: row.3,
            reported_cost_profile: parse_reported_cost(&row.4)?,
            base_url: row.5,
            use_proxy: row.6,
            chat_completions_enabled: row.7,
            chat_completions_path_override: row.8,
            embeddings_enabled: row.9,
            embeddings_path_override: row.10,
            rerank_enabled: row.11,
            rerank_path_override: row.12,
            created_at: row.13,
        })
    }};
}

#[macro_export]
macro_rules! r99_insert_provider_root {
    ($conn:ident, $root:expr) => {{
        let balance_query_config_json =
            $crate::provider::serialize_balance_query_config(&$root.balance_query_config)?;
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(provider::table).values((
                provider::dsl::id.eq($root.id),
                provider::dsl::current_version_id.eq($root.current_version_id),
                provider::dsl::provider_key.eq(&$root.provider_key),
                provider::dsl::current_name.eq(&$root.current_name),
                provider::dsl::balance_query_config_json.eq(balance_query_config_json),
                provider::dsl::revision.eq($root.revision),
                provider::dsl::deleted_at.eq($root.deleted_at),
                provider::dsl::created_at.eq($root.created_at),
                provider::dsl::updated_at.eq($root.updated_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)
    }};
}

#[macro_export]
macro_rules! r99_insert_provider_version {
    ($conn:ident, $version:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(provider_version::table).values((
                provider_version::dsl::id.eq($version.id),
                provider_version::dsl::provider_id.eq($version.provider_id),
                provider_version::dsl::version_no.eq($version.version_no),
                provider_version::dsl::name.eq(&$version.name),
                provider_version::dsl::is_enabled.eq($version.is_enabled),
                provider_version::dsl::credential_selection_mode
                    .eq(credential_mode_name(&$version.credential_selection_mode)),
                provider_version::dsl::default_source_id.eq($version.default_source_id),
                provider_version::dsl::created_at.eq($version.created_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)
    }};
}

#[macro_export]
macro_rules! r99_insert_source_root {
    ($conn:ident, $root:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(upstream_source::table).values((
                upstream_source::dsl::id.eq($root.id),
                upstream_source::dsl::provider_id.eq($root.provider_id),
                upstream_source::dsl::current_version_id.eq($root.current_version_id),
                upstream_source::dsl::wire_family.eq(wire_family_name($root.wire_family)),
                upstream_source::dsl::profile_type.eq(profile_name($root.profile_type)),
                upstream_source::dsl::revision.eq($root.revision),
                upstream_source::dsl::deleted_at.eq($root.deleted_at),
                upstream_source::dsl::created_at.eq($root.created_at),
                upstream_source::dsl::updated_at.eq($root.updated_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)
    }};
}

#[macro_export]
macro_rules! r99_insert_source_version {
    ($conn:ident, $version:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(upstream_source_version::table).values((
                upstream_source_version::dsl::id.eq($version.id),
                upstream_source_version::dsl::source_id.eq($version.source_id),
                upstream_source_version::dsl::version_no.eq($version.version_no),
                upstream_source_version::dsl::is_enabled.eq($version.is_enabled),
                upstream_source_version::dsl::reported_cost_profile
                    .eq(reported_cost_name(&$version.reported_cost_profile)),
                upstream_source_version::dsl::base_url.eq(&$version.base_url),
                upstream_source_version::dsl::use_proxy.eq($version.use_proxy),
                upstream_source_version::dsl::chat_completions_enabled
                    .eq($version.chat_completions_enabled),
                upstream_source_version::dsl::chat_completions_path_override
                    .eq(&$version.chat_completions_path_override),
                upstream_source_version::dsl::embeddings_enabled.eq($version.embeddings_enabled),
                upstream_source_version::dsl::embeddings_path_override
                    .eq(&$version.embeddings_path_override),
                upstream_source_version::dsl::rerank_enabled.eq($version.rerank_enabled),
                upstream_source_version::dsl::rerank_path_override
                    .eq(&$version.rerank_path_override),
                upstream_source_version::dsl::created_at.eq($version.created_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)
    }};
}

fn parse_credential_mode(
    value: &str,
) -> Result<ProviderApiKeyMode, ProviderVersionedRepositoryError> {
    match value {
        "QUEUE" => Ok(ProviderApiKeyMode::Queue),
        "RANDOM" => Ok(ProviderApiKeyMode::Random),
        _ => Err(ProviderVersionedRepositoryError::InvalidPersistedEnum),
    }
}

fn credential_mode_name(value: &ProviderApiKeyMode) -> &'static str {
    match value {
        ProviderApiKeyMode::Queue => "QUEUE",
        ProviderApiKeyMode::Random => "RANDOM",
    }
}

fn parse_profile(value: &str) -> Result<UpstreamProfileType, ProviderVersionedRepositoryError> {
    match value {
        "OPENAI" => Ok(UpstreamProfileType::Openai),
        "OPENAI_COMPATIBLE" => Ok(UpstreamProfileType::OpenaiCompatible),
        "RESPONSES" => Ok(UpstreamProfileType::Responses),
        "ANTHROPIC" => Ok(UpstreamProfileType::Anthropic),
        "GEMINI" => Ok(UpstreamProfileType::Gemini),
        "VERTEX" => Ok(UpstreamProfileType::Vertex),
        "GEMINI_OPENAI" => Ok(UpstreamProfileType::GeminiOpenai),
        _ => Err(ProviderVersionedRepositoryError::InvalidPersistedEnum),
    }
}

const fn profile_name(value: UpstreamProfileType) -> &'static str {
    match value {
        UpstreamProfileType::Openai => "OPENAI",
        UpstreamProfileType::OpenaiCompatible => "OPENAI_COMPATIBLE",
        UpstreamProfileType::Responses => "RESPONSES",
        UpstreamProfileType::Anthropic => "ANTHROPIC",
        UpstreamProfileType::Gemini => "GEMINI",
        UpstreamProfileType::Vertex => "VERTEX",
        UpstreamProfileType::GeminiOpenai => "GEMINI_OPENAI",
    }
}

fn parse_wire_family(value: &str) -> Result<UpstreamWireFamily, ProviderVersionedRepositoryError> {
    match value {
        "OPENAI" => Ok(UpstreamWireFamily::Openai),
        "RESPONSES" => Ok(UpstreamWireFamily::Responses),
        "ANTHROPIC" => Ok(UpstreamWireFamily::Anthropic),
        "GEMINI" => Ok(UpstreamWireFamily::Gemini),
        _ => Err(ProviderVersionedRepositoryError::InvalidPersistedEnum),
    }
}

const fn wire_family_name(value: UpstreamWireFamily) -> &'static str {
    match value {
        UpstreamWireFamily::Openai => "OPENAI",
        UpstreamWireFamily::Responses => "RESPONSES",
        UpstreamWireFamily::Anthropic => "ANTHROPIC",
        UpstreamWireFamily::Gemini => "GEMINI",
    }
}

fn parse_reported_cost(
    value: &str,
) -> Result<ReportedCostProfile, ProviderVersionedRepositoryError> {
    match value {
        "NONE" => Ok(ReportedCostProfile::None),
        "OPENROUTER_USAGE_COST_USD" => Ok(ReportedCostProfile::OpenrouterUsageCostUsd),
        _ => Err(ProviderVersionedRepositoryError::InvalidPersistedEnum),
    }
}

fn reported_cost_name(value: &ReportedCostProfile) -> &'static str {
    match value {
        ReportedCostProfile::None => "NONE",
        ReportedCostProfile::OpenrouterUsageCostUsd => "OPENROUTER_USAGE_COST_USD",
    }
}
