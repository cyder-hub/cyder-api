use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{OperationKind, OperationTarget};
use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::db_execute as async_db_execute;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload};
use crate::schema::db_enum::{DbChannelType, DbProviderApiKeyMode};
use cyder_domain::channel::ChannelConfig;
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

pub(super) fn provider_root_write_error(error: diesel::result::Error) -> PersistenceError {
    if let diesel::result::Error::DatabaseError(
        diesel::result::DatabaseErrorKind::UniqueViolation,
        ref info,
    ) = error
    {
        let message = match (info.constraint_name(), info.message()) {
            (Some("uq_provider_live_name"), _) | (_, "UNIQUE constraint failed: provider.name") => {
                Some("Provider name already exists")
            }
            (Some("uq_provider_live_key"), _)
            | (_, "UNIQUE constraint failed: provider.provider_key") => {
                Some("Provider routing key already exists")
            }
            _ => None,
        };
        if let Some(message) = message {
            return PersistenceError::DatabaseDup(Some(message.into()));
        }
    }
    PersistenceError::from(error)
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
    i64,
    Option<i64>,
    i64,
    i64,
    i64,
    i64,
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
    let channel_type = row.12.into();
    let config_structure_version =
        u32::try_from(row.13).map_err(|_| ProviderContractError::InvalidValue)?;
    let channel_config = ChannelConfig::from_json(channel_type, config_structure_version, &row.14)
        .map_err(ProviderContractError::from)?;
    let aggregate = ProviderCatalogAggregate {
        root: ProviderRoot {
            id: row.0,
            current_version_id: row.1,
            provider_key: row.2,
            name: row.3,
            revision: row.4,
            deleted_at: row.5,
            created_at: row.6,
            updated_at: row.7,
        },
        current: ProviderVersion {
            id: row.8,
            provider_id: row.9,
            is_enabled: row.10,
            credential_selection_mode: row.11.into(),
            channel_type,
            config_structure_version,
            channel_config,
            created_at: row.15,
        },
    };
    aggregate.validate()?;
    Ok(aggregate)
}

type ProviderVersionRow = (
    i64,
    i64,
    bool,
    DbProviderApiKeyMode,
    DbChannelType,
    i32,
    String,
    i64,
);
fn version_from_row(
    row: ProviderVersionRow,
) -> Result<ProviderVersion, ProviderVersionedRepositoryError> {
    let channel_type = row.4.into();
    let config_structure_version =
        u32::try_from(row.5).map_err(|_| ProviderContractError::InvalidValue)?;
    let channel_config = ChannelConfig::from_json(channel_type, config_structure_version, &row.6)
        .map_err(ProviderContractError::from)?;
    let version = ProviderVersion {
        id: row.0,
        provider_id: row.1,
        is_enabled: row.2,
        credential_selection_mode: row.3.into(),
        channel_type,
        config_structure_version,
        channel_config,
        created_at: row.7,
    };
    version.validate()?;
    Ok(version)
}

macro_rules! provider_catalog_projection {
    () => {
        (
            provider::dsl::id,
            provider::dsl::current_version_id,
            provider::dsl::provider_key,
            diesel::dsl::sql::<diesel::sql_types::Text>("provider.name"),
            provider::dsl::revision,
            provider::dsl::deleted_at,
            provider::dsl::created_at,
            provider::dsl::updated_at,
            provider_version::dsl::id,
            provider_version::dsl::provider_id,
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
                    provider_version::table.on(provider_version::dsl::id
                        .eq(provider::dsl::current_version_id)
                        .and(provider_version::dsl::provider_id.eq(provider::dsl::id))),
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
        diesel_async::RunQueryDsl::execute(
            diesel::sql_query("INSERT INTO provider(id,current_version_id,provider_key,name,revision,deleted_at,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                .bind::<diesel::sql_types::BigInt,_>($root.id).bind::<diesel::sql_types::BigInt,_>($root.current_version_id)
                .bind::<diesel::sql_types::Text,_>(&$root.provider_key).bind::<diesel::sql_types::Text,_>(&$root.name)
                .bind::<diesel::sql_types::BigInt,_>($root.revision).bind::<diesel::sql_types::Nullable<diesel::sql_types::BigInt>,_>($root.deleted_at)
                .bind::<diesel::sql_types::BigInt,_>($root.created_at).bind::<diesel::sql_types::BigInt,_>($root.updated_at), &mut *$conn,
        ).await.map_err($crate::provider::versioned_repository::provider_root_write_error)
    }};
}

macro_rules! insert_provider_version {
    ($conn:ident, $version:expr) => {{
        let config_json = $version
            .channel_config
            .to_json()
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        $version
            .channel_config
            .validate_version($version.channel_type, $version.config_structure_version)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let structure = i32::try_from($version.config_structure_version).map_err(|_| {
            PersistenceError::ParamInvalid(Some("invalid Provider config structure version".into()))
        })?;
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(provider_version::table).values((
                provider_version::dsl::id.eq($version.id),
                provider_version::dsl::provider_id.eq($version.provider_id),
                provider_version::dsl::is_enabled.eq($version.is_enabled),
                provider_version::dsl::credential_selection_mode.eq(DbProviderApiKeyMode::from(
                    &$version.credential_selection_mode,
                )),
                provider_version::dsl::channel_type.eq(DbChannelType::from($version.channel_type)),
                provider_version::dsl::config_structure_version.eq(structure),
                provider_version::dsl::config_json.eq(config_json),
                provider_version::dsl::created_at.eq($version.created_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)
    }};
}

pub(super) use {insert_provider_root, insert_provider_version};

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
                                .inner_join(
                                    provider_version::table.on(provider_version::dsl::id
                                        .eq(provider::dsl::current_version_id)
                                        .and(
                                            provider_version::dsl::provider_id
                                                .eq(provider::dsl::id),
                                        )),
                                )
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

    /// Historical configurations keep their actual IDs, including after root deletion.
    pub async fn list_versions(
        database: &DatabaseRuntime,
        provider_id: i64,
    ) -> Result<Vec<ProviderVersion>, ProviderVersionedRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let rows = diesel_async::RunQueryDsl::load::<ProviderVersionRow>(
                            provider_version::table
                                .filter(provider_version::dsl::provider_id.eq(provider_id))
                                .select((
                                    provider_version::dsl::id,
                                    provider_version::dsl::provider_id,
                                    provider_version::dsl::is_enabled,
                                    provider_version::dsl::credential_selection_mode,
                                    provider_version::dsl::channel_type,
                                    provider_version::dsl::config_structure_version,
                                    provider_version::dsl::config_json,
                                    provider_version::dsl::created_at,
                                ))
                                .order((
                                    provider_version::dsl::created_at.desc(),
                                    provider_version::dsl::id.desc(),
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        rows.into_iter().map(version_from_row).collect()
                    })
                })
            })
            .await
    }

    pub async fn get_version(
        database: &DatabaseRuntime,
        provider_id: i64,
        version_id: i64,
    ) -> Result<ProviderVersion, ProviderVersionedRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let row = diesel_async::RunQueryDsl::get_result::<ProviderVersionRow>(
                            provider_version::table
                                .filter(provider_version::dsl::provider_id.eq(provider_id))
                                .filter(provider_version::dsl::id.eq(version_id))
                                .select((
                                    provider_version::dsl::id,
                                    provider_version::dsl::provider_id,
                                    provider_version::dsl::is_enabled,
                                    provider_version::dsl::credential_selection_mode,
                                    provider_version::dsl::channel_type,
                                    provider_version::dsl::config_structure_version,
                                    provider_version::dsl::config_json,
                                    provider_version::dsl::created_at,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        version_from_row(row)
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
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        Self::update_provider_write(
            database,
            provider_id,
            expected_revision,
            new_version_id,
            now,
            draft,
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
        audit: DatabaseMutationAudit,
    ) -> Result<VersionedWriteOutcome, ProviderVersionedRepositoryError> {
        Self::update_provider_write(
            database,
            provider_id,
            expected_revision,
            new_version_id,
            now,
            draft,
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
        audit: MutationAudit,
    ) -> Result<
        (
            VersionedWriteOutcome,
            cyder_domain::provider::ProviderAggregate,
        ),
        ProviderVersionedRepositoryError,
    > {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            // Serialize no-op reads and writes at the expected root revision.
                            let locked = diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("UPDATE provider SET revision=revision WHERE id=$1 AND revision=$2 AND deleted_at IS NULL")
                                    .bind::<diesel::sql_types::BigInt,_>(provider_id)
                                    .bind::<diesel::sql_types::BigInt,_>(expected_revision), &mut *conn,
                            ).await.map_err(PersistenceError::from)?;
                            if locked != 1 { return Err(ProviderVersionedRepositoryError::RevisionConflict); }
                            let aggregate = load_provider_aggregate!(conn, provider_id)?;
                            let name_changed = aggregate.root.name != draft.name;
                            let is_enabled = draft.is_enabled;
                            let channel = draft.channel_type;
                            let plan = aggregate.plan_current_update(expected_revision, new_version_id, now, draft)?;
                            let revision = match &plan {
                                ProviderCurrentMutationPlan::Noop => expected_revision,
                                ProviderCurrentMutationPlan::UpdateRoot { new_revision, .. }
                                | ProviderCurrentMutationPlan::AppendVersion { new_revision, .. } => *new_revision,
                            };
                            audit.require(OperationKind::ProviderUpdate, OperationTarget::Provider { id: provider_id }, Some(revision))?;
                            audit.require_summary(&cyder_domain::operation_audit::AuditSummary::ProviderConfig {
                                is_enabled: Some(is_enabled), channel: Some(channel), credential_changed: false,
                                name_changed, config_changed: matches!(plan,ProviderCurrentMutationPlan::AppendVersion { .. }),
                            })?;
                            let outcome = match plan {
                                ProviderCurrentMutationPlan::Noop => VersionedWriteOutcome::Noop,
                                ProviderCurrentMutationPlan::UpdateRoot { expected_revision, new_revision, name } => {
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query("UPDATE provider SET name=$1,revision=$2,updated_at=$3 WHERE id=$4 AND revision=$5 AND deleted_at IS NULL AND updated_at<=$3")
                                            .bind::<diesel::sql_types::Text,_>(name).bind::<diesel::sql_types::BigInt,_>(new_revision)
                                            .bind::<diesel::sql_types::BigInt,_>(now).bind::<diesel::sql_types::BigInt,_>(provider_id)
                                            .bind::<diesel::sql_types::BigInt,_>(expected_revision), &mut *conn,
                                    ).await.map_err(provider_root_write_error)?;
                                    if affected != 1 { return Err(ProviderVersionedRepositoryError::RevisionConflict); }
                                    append_mutation_audit!(conn, audit);
                                    VersionedWriteOutcome::Updated { root_id: provider_id, revision: new_revision }
                                }
                                ProviderCurrentMutationPlan::AppendVersion { expected_revision, new_revision, name, version } => {
                                    let affected = diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query("UPDATE provider SET current_version_id=$1,name=$2,revision=$3,updated_at=$4 WHERE id=$5 AND revision=$6 AND deleted_at IS NULL AND updated_at<=$4")
                                            .bind::<diesel::sql_types::BigInt,_>(version.id).bind::<diesel::sql_types::Text,_>(name)
                                            .bind::<diesel::sql_types::BigInt,_>(new_revision).bind::<diesel::sql_types::BigInt,_>(now)
                                            .bind::<diesel::sql_types::BigInt,_>(provider_id).bind::<diesel::sql_types::BigInt,_>(expected_revision), &mut *conn,
                                    ).await.map_err(provider_root_write_error)?;
                                    if affected != 1 { return Err(ProviderVersionedRepositoryError::RevisionConflict); }
                                    insert_provider_version!(conn, &version)?;
                                    append_mutation_audit!(conn, audit);
                                    VersionedWriteOutcome::Appended { root_id: provider_id, version_id: version.id, revision: new_revision }
                                }
                            };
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
