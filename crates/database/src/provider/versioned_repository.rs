use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{OperationKind, OperationTarget};
use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::schema::db_enum::{DbChannelType, DbProviderApiKeyMode};
use cyder_domain::channel::ChannelConfig;
use cyder_domain::provider::balance::ProviderBalanceQueryConfig;
use cyder_domain::provider::{
    ProviderCatalogAggregate, ProviderContractError, ProviderCurrentMutationPlan, ProviderRoot,
    ProviderVersion, ProviderVersionDraft,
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

type ProviderCatalogRow = (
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
    DbProviderApiKeyMode,
    DbChannelType,
    i32,
    String,
    i64,
);

fn provider_from_row(
    row: ProviderCatalogRow,
) -> Result<ProviderCatalogAggregate, ProviderVersionedRepositoryError> {
    let channel_type = row.15.into();
    let config_structure_version =
        u32::try_from(row.16).map_err(|_| ProviderContractError::InvalidValue)?;
    // Reject unknown fields, wrong required deployment/root fields, unsupported
    // versions and unsafe URLs before exposing any persisted configuration.
    let channel_config = ChannelConfig::from_json(channel_type, config_structure_version, &row.17)
        .map_err(ProviderContractError::from)?;
    let aggregate = ProviderCatalogAggregate {
        root: ProviderRoot {
            id: row.0,
            current_version_id: row.1,
            provider_key: row.2,
            current_name: row.3,
            balance_query_config: crate::provider::deserialize_balance_query_config(row.4)?,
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
            credential_selection_mode: row.14.into(),
            channel_type,
            config_structure_version,
            channel_config,
            created_at: row.18,
        },
    };
    aggregate.validate()?;
    Ok(aggregate)
}

macro_rules! provider_catalog_projection {
    () => {
        (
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
            provider_version::dsl::channel_type,
            provider_version::dsl::config_structure_version,
            provider_version::dsl::config_json,
            provider_version::dsl::created_at,
        )
    };
}

macro_rules! load_provider_aggregate {
    ($conn:ident, $provider_id:expr) => {{
        let row = diesel_async::RunQueryDsl::first::<ProviderCatalogRow>(
            provider::table
                .inner_join(
                    provider_version::table
                        .on(provider_version::dsl::id.eq(provider::dsl::current_version_id)),
                )
                .filter(provider::dsl::id.eq($provider_id))
                .filter(provider::dsl::deleted_at.is_null())
                .select(provider_catalog_projection!()),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        provider_from_row(row)
    }};
}

macro_rules! insert_provider_root {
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

macro_rules! insert_provider_version {
    ($conn:ident, $version:expr) => {{
        let config_json = $version
            .channel_config
            .to_json()
            .map_err(ProviderContractError::from)?;
        $version
            .channel_config
            .validate_version($version.channel_type, $version.config_structure_version)
            .map_err(ProviderContractError::from)?;
        let config_structure_version = i32::try_from($version.config_structure_version)
            .map_err(|_| ProviderContractError::InvalidValue)?;
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(provider_version::table).values((
                provider_version::dsl::id.eq($version.id),
                provider_version::dsl::provider_id.eq($version.provider_id),
                provider_version::dsl::version_no.eq($version.version_no),
                provider_version::dsl::name.eq(&$version.name),
                provider_version::dsl::is_enabled.eq($version.is_enabled),
                provider_version::dsl::credential_selection_mode.eq(DbProviderApiKeyMode::from(
                    &$version.credential_selection_mode,
                )),
                provider_version::dsl::channel_type.eq(DbChannelType::from($version.channel_type)),
                provider_version::dsl::config_structure_version.eq(config_structure_version),
                provider_version::dsl::config_json.eq(config_json),
                provider_version::dsl::created_at.eq($version.created_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)
    }};
}

pub struct ProviderVersionedRepository;

impl ProviderVersionedRepository {
    /// Loads each live Provider and its owned current version with one query.
    /// APIs are code-owned; no Source or per-API rows are loaded or created.
    pub async fn list(
        database: &DatabaseRuntime,
    ) -> Result<Vec<ProviderCatalogAggregate>, ProviderVersionedRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<ProviderCatalogRow>(
                            provider::table
                                .inner_join(provider_version::table.on(
                                    provider_version::dsl::id.eq(provider::dsl::current_version_id),
                                ))
                                .filter(provider::dsl::deleted_at.is_null())
                                .order(provider::dsl::id.asc())
                                .select(provider_catalog_projection!()),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?
                        .into_iter()
                        .map(provider_from_row)
                        .collect()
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
                        load_provider_aggregate!(conn, provider_id)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn create(
        database: &DatabaseRuntime,
        aggregate: ProviderCatalogAggregate,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        Self::create_write(database, aggregate, MutationAudit::HistoricalFixture).await
    }

    pub async fn create_audited(
        database: &DatabaseRuntime,
        aggregate: ProviderCatalogAggregate,
        audit: DatabaseMutationAudit,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        Self::create_write(database, aggregate, MutationAudit::Required(audit)).await
    }

    pub(crate) async fn create_write(
        database: &DatabaseRuntime,
        aggregate: ProviderCatalogAggregate,
        audit: MutationAudit,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        aggregate.validate_for_create()?;
        audit.require(
            OperationKind::ProviderCreate,
            OperationTarget::Provider {
                id: aggregate.root.id,
            },
            Some(0),
        )?;
        let provider_id = aggregate.root.id;
        let version_id = aggregate.current.id;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            insert_provider_root!(conn, &aggregate.root)?;
                            insert_provider_version!(conn, &aggregate.current)?;
                            append_mutation_audit!(conn, audit);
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

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_provider_projection_for_test(
        database: &DatabaseRuntime,
        provider_id: i64,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ProviderVersionDraft,
        balance_query_config: Option<ProviderBalanceQueryConfig>,
    ) -> Result<
        (
            VersionedWriteOutcome,
            cyder_domain::provider::ProviderAggregate,
        ),
        ProviderVersionedRepositoryError,
    > {
        Self::update_provider_write(
            database,
            provider_id,
            expected_revision,
            new_version_id,
            now,
            draft,
            balance_query_config,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn update_provider_projection_audited(
        database: &DatabaseRuntime,
        provider_id: i64,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ProviderVersionDraft,
        balance_query_config: Option<ProviderBalanceQueryConfig>,
        audit: DatabaseMutationAudit,
    ) -> Result<
        (
            VersionedWriteOutcome,
            cyder_domain::provider::ProviderAggregate,
        ),
        ProviderVersionedRepositoryError,
    > {
        Self::update_provider_write(
            database,
            provider_id,
            expected_revision,
            new_version_id,
            now,
            draft,
            balance_query_config,
            MutationAudit::Required(audit),
        )
        .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_provider(
        database: &DatabaseRuntime,
        provider_id: i64,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ProviderVersionDraft,
        balance_query_config: Option<ProviderBalanceQueryConfig>,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        Self::update_provider_write(
            database,
            provider_id,
            expected_revision,
            new_version_id,
            now,
            draft,
            balance_query_config,
            MutationAudit::HistoricalFixture,
        )
        .await
        .map(|(outcome, _)| outcome)
    }

    pub async fn update_provider_audited(
        database: &DatabaseRuntime,
        provider_id: i64,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ProviderVersionDraft,
        balance_query_config: Option<ProviderBalanceQueryConfig>,
        audit: DatabaseMutationAudit,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        Self::update_provider_write(
            database,
            provider_id,
            expected_revision,
            new_version_id,
            now,
            draft,
            balance_query_config,
            MutationAudit::Required(audit),
        )
        .await
        .map(|(outcome, _)| outcome)
    }

    pub(crate) async fn update_provider_write(
        database: &DatabaseRuntime,
        provider_id: i64,
        expected_revision: i64,
        new_version_id: i64,
        now: i64,
        draft: ProviderVersionDraft,
        balance_query_config: Option<ProviderBalanceQueryConfig>,
        audit: MutationAudit,
    ) -> Result<
        (
            VersionedWriteOutcome,
            cyder_domain::provider::ProviderAggregate,
        ),
        ProviderVersionedRepositoryError,
    > {
        audit.require(
            OperationKind::ProviderUpdate,
            OperationTarget::Provider { id: provider_id },
            expected_revision.checked_add(1),
        )?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let aggregate = load_provider_aggregate!(conn, provider_id)?;
                            let outcome = match aggregate.plan_current_update(
                                expected_revision,
                                new_version_id,
                                now,
                                draft,
                                balance_query_config,
                            )? {
                                ProviderCurrentMutationPlan::Noop => {
                                    Ok::<_, ProviderVersionedRepositoryError>(
                                        VersionedWriteOutcome::Noop,
                                    )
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
                                    append_mutation_audit!(conn, audit);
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
                                    // Root CAS linearizes concurrent appends before
                                    // version_no uniqueness; the FK is deferred.
                                    insert_provider_version!(conn, &version)?;
                                    append_mutation_audit!(conn, audit);
                                    Ok(VersionedWriteOutcome::Appended {
                                        root_id: provider_id,
                                        version_id: version.id,
                                        revision: new_revision,
                                    })
                                }
                            }?;
                            let projection = super::aggregate_projection(load_provider_aggregate!(
                                conn,
                                provider_id
                            )?);
                            Ok((outcome, projection))
                        })
                        .await
                    })
                })
            })
            .await
    }
}
