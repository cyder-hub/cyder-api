use chrono::Utc;
use diesel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::DbResult;
use crate::error::PersistenceError;
use crate::request_patch::{RequestPatchVariantAggregate, RequestPatchVariantRepository};
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::schema::db_enum::{
    DbBillingMode, DbModelKind, DbProviderApiKeyMode, DbReportedCostProfile, DbUpstreamProfileType,
};
use crate::{IncompleteStoredSecret, StoredProviderSecretEnvelope, StoredSecretEnvelope};
use cyder_domain::enums::{BillingMode, ModelKind, ProviderApiKeyMode};
use cyder_domain::model::{
    Model, ModelRoot, ModelVersion, VersionedModelAggregate, normalize_initial_upstream_name,
};
use cyder_domain::provider::balance::ProviderBalanceQueryConfig;
use cyder_domain::provider::{
    Provider, ProviderAggregate, ProviderCatalogAggregate, ProviderCredentialSummary, ProviderRoot,
    ProviderSummaryItem, ProviderVersion, ProviderVersionDraft, SourceAggregate, SourceRoot,
    SourceVersion, UpstreamWireFamily, wire_family,
};

pub(crate) mod source;
mod versioned_repository;

pub use balance::{
    ProviderBalanceCredentialTarget, ProviderBalanceQueryRepository, ProviderBalanceQueryTarget,
};

pub use versioned_repository::{
    ProviderVersionedRepository, ProviderVersionedRepositoryError, VersionedWriteOutcome,
};

pub use source::{
    NewUpstreamSource, SourceCreationError, SourceDeletionError, SourceDeletionPreview,
    UpdateUpstreamSourceData, UpstreamSourceRepository,
};

#[derive(Deserialize, Debug, Clone)]
pub struct NewProvider {
    pub id: i64,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub provider_api_key_mode: ProviderApiKeyMode,
}

#[derive(Deserialize, Debug, Clone)]
pub struct UpdateProviderData {
    pub provider_key: Option<String>,
    pub name: Option<String>,
    pub is_enabled: Option<bool>,
    pub provider_api_key_mode: Option<ProviderApiKeyMode>,
}

#[derive(Queryable)]
pub(crate) struct ProviderDb {
    id: i64,
    revision: i64,
    provider_key: String,
    name: String,
    balance_query_config_json: Option<String>,
    is_enabled: bool,
    deleted_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
    provider_api_key_mode: DbProviderApiKeyMode,
}

impl ProviderDb {
    pub(crate) fn from_db(self) -> DbResult<Provider> {
        Ok(Provider {
            id: self.id,
            revision: self.revision,
            provider_key: self.provider_key,
            name: self.name,
            balance_query_config: deserialize_balance_query_config(self.balance_query_config_json)?,
            is_enabled: self.is_enabled,
            deleted_at: self.deleted_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
            provider_api_key_mode: self.provider_api_key_mode.into(),
        })
    }
}

pub(crate) fn deserialize_balance_query_config(
    value: Option<String>,
) -> DbResult<Option<ProviderBalanceQueryConfig>> {
    value
        .map(|json| {
            let config =
                serde_json::from_str::<ProviderBalanceQueryConfig>(&json).map_err(|_| {
                    PersistenceError::DatabaseFatal(Some(
                        "Persisted Provider balance query config is invalid".to_string(),
                    ))
                })?;
            config.validate().map_err(|_| {
                PersistenceError::DatabaseFatal(Some(
                    "Persisted Provider balance query config is invalid".to_string(),
                ))
            })?;
            Ok(config)
        })
        .transpose()
}

pub(crate) fn serialize_balance_query_config(
    value: &Option<ProviderBalanceQueryConfig>,
) -> DbResult<Option<String>> {
    if let Some(config) = value {
        config.validate().map_err(|_| {
            PersistenceError::ParamInvalid(Some(
                "Provider balance query config is invalid".to_string(),
            ))
        })?;
    }
    value
        .as_ref()
        .map(|config| {
            serde_json::to_string(config).map_err(|_| {
                PersistenceError::InternalServerError(Some(
                    "Provider balance query config serialization failed".to_string(),
                ))
            })
        })
        .transpose()
}

mod _postgres_model {}
mod _sqlite_model {}

macro_rules! provider_projection {
    () => {
        (
            provider::dsl::id,
            provider::dsl::revision,
            provider::dsl::provider_key,
            provider_version::dsl::name,
            provider::dsl::balance_query_config_json,
            provider_version::dsl::is_enabled,
            provider::dsl::deleted_at,
            provider::dsl::created_at,
            provider::dsl::updated_at,
            provider_version::dsl::credential_selection_mode,
        )
    };
}

#[derive(Clone)]
pub struct StoredProviderApiKey {
    pub id: i64,
    pub provider_id: i64,
    pub description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub secret_ciphertext: Option<Vec<u8>>,
    pub secret_nonce: Option<Vec<u8>>,
    pub secret_format_version: Option<i32>,
    pub secret_key_fingerprint: Option<String>,
    pub secret_hmac: Option<String>,
    pub deleted_at: Option<i64>,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone)]
pub struct ProviderApiKeySelection {
    pub id: i64,
    pub provider_id: i64,
    pub key_prefix: String,
    pub key_last4: String,
    pub secret: StoredSecretEnvelope,
}

impl std::fmt::Debug for ProviderApiKeySelection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderApiKeySelection")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("key_prefix", &self.key_prefix)
            .field("key_last4", &self.key_last4)
            .field("secret_material", &"<redacted>")
            .finish()
    }
}

impl std::fmt::Debug for StoredProviderApiKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StoredProviderApiKey")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("description", &self.description)
            .field("key_prefix", &self.key_prefix)
            .field("key_last4", &self.key_last4)
            .field("secret_material", &"<redacted>")
            .field("deleted_at", &self.deleted_at)
            .field("is_enabled", &self.is_enabled)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

impl StoredProviderApiKey {
    pub fn stored_secret(&self) -> Result<StoredProviderSecretEnvelope, IncompleteStoredSecret> {
        StoredProviderSecretEnvelope::try_from_optional_parts(
            self.secret_ciphertext.clone(),
            self.secret_nonce.clone(),
            self.secret_format_version,
            self.secret_key_fingerprint.clone(),
            self.secret_hmac.clone(),
        )?
        .ok_or(IncompleteStoredSecret)
    }
}

#[derive(Clone)]
pub struct NewProviderApiKey {
    pub id: i64,
    pub provider_id: i64,
    pub description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub encrypted_secret: StoredSecretEnvelope,
    pub secret_hmac: String,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone)]
pub struct UpdateProviderApiKeyMetadata {
    pub description: Option<String>,
    pub is_enabled: bool,
}

type StoredProviderApiKeyTuple = (
    i64,
    i64,
    Option<String>,
    String,
    String,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
    Option<String>,
    Option<i64>,
    bool,
    i64,
    i64,
);

type ProviderApiKeySummaryTuple = (i64, i64, Option<String>, String, String, bool, i64, i64);
type ProviderApiKeySelectionTuple = (
    i64,
    i64,
    String,
    String,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
    Option<String>,
);

fn provider_api_key_summary_from_tuple(
    row: ProviderApiKeySummaryTuple,
) -> ProviderCredentialSummary {
    ProviderCredentialSummary {
        id: row.0,
        provider_id: row.1,
        description: row.2,
        key_prefix: row.3,
        key_last4: row.4,
        is_enabled: row.5,
        created_at: row.6,
        updated_at: row.7,
    }
}

fn stored_provider_api_key_from_tuple(row: StoredProviderApiKeyTuple) -> StoredProviderApiKey {
    StoredProviderApiKey {
        id: row.0,
        provider_id: row.1,
        description: row.2,
        key_prefix: row.3,
        key_last4: row.4,
        secret_ciphertext: row.5,
        secret_nonce: row.6,
        secret_format_version: row.7,
        secret_key_fingerprint: row.8,
        secret_hmac: row.9,
        deleted_at: row.10,
        is_enabled: row.11,
        created_at: row.12,
        updated_at: row.13,
    }
}

fn map_provider_api_key_write_error(
    action: &'static str,
    error: diesel::result::Error,
) -> PersistenceError {
    match error {
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ) => PersistenceError::DatabaseDup(Some(
            "provider API key already exists for this provider".to_string(),
        )),
        other => PersistenceError::DatabaseFatal(Some(format!(
            "Failed to {action} provider API key: {other}"
        ))),
    }
}

macro_rules! stored_provider_key_columns {
    () => {
        (
            provider_credential::dsl::id,
            provider_credential::dsl::provider_id,
            provider_credential::dsl::description,
            provider_credential::dsl::key_prefix,
            provider_credential::dsl::key_last4,
            provider_credential::dsl::secret_ciphertext,
            provider_credential::dsl::secret_nonce,
            provider_credential::dsl::secret_format_version,
            provider_credential::dsl::secret_key_fingerprint,
            provider_credential::dsl::secret_hmac,
            provider_credential::dsl::deleted_at,
            provider_credential::dsl::is_enabled,
            provider_credential::dsl::created_at,
            provider_credential::dsl::updated_at,
        )
    };
}

#[derive(Clone, Debug)]
pub struct BootstrapProviderInput {
    pub provider_id: i64,
    pub provider_key: String,
    pub name: String,
    pub source: NewUpstreamSource,
    pub provider_api_key_mode: ProviderApiKeyMode,
    pub provider_api_key_id: i64,
    pub api_key_description: Option<String>,
    pub key_prefix: String,
    pub key_last4: String,
    pub encrypted_secret: StoredSecretEnvelope,
    pub secret_hmac: String,
    pub model_name: String,
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
}

#[derive(Debug, Serialize)]
pub struct BootstrapProviderResult {
    pub provider: ProviderAggregate,
    pub created_key: ProviderCredentialSummary,
    pub created_model: Model,
}

#[derive(Debug, Serialize)]
pub struct ProviderDetail {
    pub provider: ProviderAggregate,
    pub api_keys: Vec<ProviderCredentialSummary>,
    pub request_patch_variants: Vec<RequestPatchVariantAggregate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedProviderModel {
    pub id: i64,
    pub model_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDeleteResult {
    pub updated: usize,
    pub affected_models: Vec<DeletedProviderModel>,
    pub affected_rate_card_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogicalModelTargetReference {
    pub logical_model_id: i64,
    pub target_model_id: i64,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderDeleteError {
    #[error("Provider {provider_id} owns Models referenced by active Logical Models")]
    LogicalModelReferences {
        provider_id: i64,
        references: Vec<LogicalModelTargetReference>,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for ProviderDeleteError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(error.into())
    }
}

macro_rules! provider_async_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            crate::runtime::RuntimeConnection::Postgres($conn) => {
                use crate::_postgres_schema::*;
                use diesel::prelude::*;
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
            crate::runtime::RuntimeConnection::Sqlite($conn) => {
                use crate::_sqlite_schema::*;
                use diesel::prelude::*;
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
        }
    }};
}

pub struct ProviderRepository;

impl ProviderRepository {
    pub async fn get_by_key(
        database: &DatabaseRuntime,
        provider_key_val: &str,
    ) -> DbResult<Option<ProviderAggregate>> {
        let provider_key_val = provider_key_val.to_string();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let provider = async_db_execute!(connection as conn, {
                        let query = provider::table
                            .inner_join(provider_version::table.on(
                                provider_version::dsl::id.eq(provider::dsl::current_version_id),
                            ))
                            .filter(
                                provider::dsl::provider_key
                                    .eq(&provider_key_val)
                                    .and(provider::dsl::deleted_at.is_null()),
                            )
                            .select(provider_projection!());
                        let result: Result<ProviderDb, diesel::result::Error> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        let row = result.optional().map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Error fetching provider by key '{}': {}",
                                    provider_key_val, error
                                )))
                            })?;
                        row.map(ProviderDb::from_db).transpose()
                    })?;
                    match provider {
                        Some(provider) => {
                            let upstream_sources =
                                crate::provider::UpstreamSourceRepository::list_active_by_provider_id_with_connection(
                                    connection,
                                    provider.id,
                                )
                                .await?;
                            Ok(Some(ProviderAggregate {
                                provider,
                                upstream_sources,
                            }))
                        }
                        None => Ok(None),
                    }
                })
            })
            .await
    }

    pub async fn get_by_id(
        database: &DatabaseRuntime,
        target_id_value: i64,
    ) -> DbResult<ProviderAggregate> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let provider = async_db_execute!(connection as conn, {
                        let query = provider::table
                            .inner_join(provider_version::table.on(
                                provider_version::dsl::id.eq(provider::dsl::current_version_id),
                            ))
                            .filter(
                                provider::dsl::id
                                    .eq(target_id_value)
                                    .and(provider::dsl::deleted_at.is_null()),
                            )
                            .select(provider_projection!());
                        let result: Result<ProviderDb, diesel::result::Error> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        let row = result.map_err(|error| {
                            if matches!(error, diesel::result::Error::NotFound) {
                                PersistenceError::ParamInvalid(Some(format!(
                                    "Provider with id {} not found",
                                    target_id_value
                                )))
                            } else {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Error fetching provider {}: {}",
                                    target_id_value, error
                                )))
                            }
                        })?;
                        ProviderDb::from_db(row)
                    })?;
                    let upstream_sources =
                        crate::provider::UpstreamSourceRepository::list_active_by_provider_id_with_connection(
                            connection,
                            provider.id,
                        )
                        .await?;
                    Ok(ProviderAggregate {
                        provider,
                        upstream_sources,
                    })
                })
            })
            .await
    }

    pub async fn list_all(database: &DatabaseRuntime) -> DbResult<Vec<ProviderAggregate>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let providers = async_db_execute!(connection as conn, {
                        let query = provider::table
                            .inner_join(provider_version::table.on(
                                provider_version::dsl::id.eq(provider::dsl::current_version_id),
                            ))
                            .filter(provider::dsl::deleted_at.is_null())
                            .order(provider::dsl::created_at.desc())
                            .select(provider_projection!());
                        let result: Result<Vec<ProviderDb>, diesel::result::Error> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn).await;
                        let rows = result.map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to list providers: {}",
                                    error
                                )))
                            })?;
                        rows.into_iter()
                            .map(ProviderDb::from_db)
                            .collect::<DbResult<Vec<_>>>()
                    })?;
                    let provider_ids = providers
                        .iter()
                        .map(|provider| provider.id)
                        .collect::<Vec<_>>();
                    let mut sources = crate::provider::UpstreamSourceRepository::list_active_for_provider_ids_with_connection(
                        connection,
                        provider_ids,
                    )
                    .await?;
                    Ok(providers
                        .into_iter()
                        .map(|provider| {
                            let upstream_sources = sources.remove(&provider.id).unwrap_or_default();
                            ProviderAggregate {
                                provider,
                                upstream_sources,
                            }
                        })
                        .collect())
                })
            })
            .await
    }

    pub async fn list_summary(database: &DatabaseRuntime) -> DbResult<Vec<ProviderSummaryItem>> {
        let mut providers = Self::list_all(database).await?;
        let balance_available =
            ProviderBalanceQueryRepository::list_available_provider_ids(database)
                .await?
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>();
        providers.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(providers
            .into_iter()
            .map(|aggregate| ProviderSummaryItem {
                id: aggregate.id,
                provider_key: aggregate.provider_key.clone(),
                name: aggregate.name.clone(),
                is_enabled: aggregate.is_enabled,
                source_count: aggregate.upstream_sources.len() as i64,
                enabled_source_count: aggregate
                    .upstream_sources
                    .iter()
                    .filter(|source| source.is_enabled)
                    .count() as i64,
                default_source_id: aggregate
                    .upstream_sources
                    .iter()
                    .find(|source| source.is_default)
                    .map(|source| source.id),
                default_source_profile_type: aggregate
                    .upstream_sources
                    .iter()
                    .find(|source| source.is_default)
                    .map(|source| source.profile_type),
                balance_query_available: balance_available.contains(&aggregate.id),
            })
            .collect())
    }

    pub async fn get_detail_by_id(
        database: &DatabaseRuntime,
        provider_id_val: i64,
    ) -> DbResult<ProviderDetail> {
        let provider = Self::get_by_id(database, provider_id_val).await?;
        let api_keys =
            ProviderApiKeyRepository::list_summaries_by_provider_id(database, provider_id_val)
                .await?;
        let source_ids = provider
            .upstream_sources
            .iter()
            .map(|source| source.id)
            .collect::<Vec<_>>();
        let request_patch_variants =
            RequestPatchVariantRepository::list_by_source_ids(database, &source_ids).await?;
        Ok(ProviderDetail {
            provider,
            api_keys,
            request_patch_variants,
        })
    }

    pub async fn create_optional(
        database: &DatabaseRuntime,
        new_provider_data: &NewProvider,
        new_source_data: Option<&NewUpstreamSource>,
    ) -> DbResult<ProviderAggregate> {
        let sources = new_source_data
            .map(|source| {
                if source.provider_id != new_provider_data.id {
                    return Err(PersistenceError::ParamInvalid(Some(
                        "upstream source must belong to its provider".to_string(),
                    )));
                }
                Ok(SourceAggregate {
                    root: SourceRoot {
                        id: source.id,
                        provider_id: source.provider_id,
                        current_version_id: source.id,
                        wire_family: wire_family(source.profile_type),
                        profile_type: source.profile_type,
                        revision: 0,
                        deleted_at: None,
                        created_at: source.created_at,
                        updated_at: source.updated_at,
                    },
                    current: SourceVersion {
                        id: source.id,
                        source_id: source.id,
                        version_no: 1,
                        is_enabled: source.is_enabled,
                        reported_cost_profile: source.reported_cost_profile,
                        base_url: source.base_url.clone(),
                        use_proxy: source.use_proxy,
                        chat_completions_enabled: source.chat_completions_enabled,
                        chat_completions_path_override: source
                            .chat_completions_path_override
                            .clone(),
                        embeddings_enabled: source.embeddings_enabled,
                        embeddings_path_override: source.embeddings_path_override.clone(),
                        rerank_enabled: source.rerank_enabled,
                        rerank_path_override: source.rerank_path_override.clone(),
                        created_at: source.created_at,
                    },
                })
            })
            .transpose()?;
        let aggregate = ProviderCatalogAggregate {
            root: ProviderRoot {
                id: new_provider_data.id,
                current_version_id: new_provider_data.id,
                provider_key: new_provider_data.provider_key.clone(),
                current_name: new_provider_data.name.clone(),
                balance_query_config: None,
                revision: 0,
                deleted_at: None,
                created_at: new_provider_data.created_at,
                updated_at: new_provider_data.updated_at,
            },
            current: ProviderVersion {
                id: new_provider_data.id,
                provider_id: new_provider_data.id,
                version_no: 1,
                name: new_provider_data.name.clone(),
                is_enabled: new_provider_data.is_enabled,
                credential_selection_mode: new_provider_data.provider_api_key_mode.clone(),
                default_source_id: sources
                    .as_ref()
                    .filter(|_| new_source_data.is_some_and(|source| source.is_default))
                    .map(|source| source.root.id),
                created_at: new_provider_data.created_at,
            },
            sources: sources.into_iter().collect(),
        };
        ProviderVersionedRepository::create(database, aggregate)
            .await
            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
        Self::get_by_id(database, new_provider_data.id).await
    }

    pub async fn update(
        database: &DatabaseRuntime,
        id_value: i64,
        update_data: &UpdateProviderData,
    ) -> DbResult<ProviderAggregate> {
        let current_time = Utc::now().timestamp_millis();
        let current = ProviderVersionedRepository::get(database, id_value)
            .await
            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
        ProviderVersionedRepository::update_provider(
            database,
            id_value,
            current.root.revision,
            database.id_generator().generate_id(),
            current_time,
            ProviderVersionDraft {
                name: update_data
                    .name
                    .clone()
                    .unwrap_or_else(|| current.current.name.clone()),
                is_enabled: update_data.is_enabled.unwrap_or(current.current.is_enabled),
                credential_selection_mode: update_data
                    .provider_api_key_mode
                    .clone()
                    .unwrap_or(current.current.credential_selection_mode),
                default_source_id: current.current.default_source_id,
            },
            current.root.balance_query_config.clone(),
        )
        .await
        .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
        Self::get_by_id(database, id_value).await
    }

    /// Atomically inserts a logical provider with an initial Source.
    pub async fn create(
        database: &DatabaseRuntime,
        new_provider_data: &NewProvider,
        new_source_data: &NewUpstreamSource,
    ) -> DbResult<ProviderAggregate> {
        Self::create_optional(database, new_provider_data, Some(new_source_data)).await
    }

    pub async fn bootstrap(
        database: &DatabaseRuntime,
        input: &BootstrapProviderInput,
    ) -> DbResult<BootstrapProviderResult> {
        let current_time = Utc::now().timestamp_millis();
        if input.source.provider_id != input.provider_id
            || (input.source.is_default && !input.source.is_enabled)
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "Provider bootstrap Source ownership or default state is invalid".to_string(),
            )));
        }
        if input.provider_api_key_id <= 0
            || input.key_prefix.is_empty()
            || input.key_prefix.chars().count() > 64
            || input.key_last4.is_empty()
            || input.key_last4.chars().count() > 4
            || input
                .api_key_description
                .as_ref()
                .is_some_and(|description| {
                    description.chars().count() > 500 || description.chars().any(char::is_control)
                })
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "Provider bootstrap Credential is invalid".to_string(),
            )));
        }

        let source = SourceAggregate {
            root: SourceRoot {
                id: input.source.id,
                provider_id: input.provider_id,
                current_version_id: input.source.id,
                wire_family: wire_family(input.source.profile_type),
                profile_type: input.source.profile_type,
                revision: 0,
                deleted_at: None,
                created_at: input.source.created_at,
                updated_at: input.source.updated_at,
            },
            current: SourceVersion {
                id: input.source.id,
                source_id: input.source.id,
                version_no: 1,
                is_enabled: input.source.is_enabled,
                reported_cost_profile: input.source.reported_cost_profile,
                base_url: input.source.base_url.clone(),
                use_proxy: input.source.use_proxy,
                chat_completions_enabled: input.source.chat_completions_enabled,
                chat_completions_path_override: input.source.chat_completions_path_override.clone(),
                embeddings_enabled: input.source.embeddings_enabled,
                embeddings_path_override: input.source.embeddings_path_override.clone(),
                rerank_enabled: input.source.rerank_enabled,
                rerank_path_override: input.source.rerank_path_override.clone(),
                created_at: input.source.created_at,
            },
        };
        let provider_aggregate = ProviderCatalogAggregate {
            root: ProviderRoot {
                id: input.provider_id,
                current_version_id: input.provider_id,
                provider_key: input.provider_key.clone(),
                current_name: input.name.clone(),
                balance_query_config: None,
                revision: 0,
                deleted_at: None,
                created_at: current_time,
                updated_at: current_time,
            },
            current: ProviderVersion {
                id: input.provider_id,
                provider_id: input.provider_id,
                version_no: 1,
                name: input.name.clone(),
                is_enabled: true,
                credential_selection_mode: input.provider_api_key_mode.clone(),
                default_source_id: input.source.is_default.then_some(input.source.id),
                created_at: current_time,
            },
            sources: vec![source],
        };
        provider_aggregate.validate().map_err(|error| {
            PersistenceError::ParamInvalid(Some(format!(
                "Provider bootstrap aggregate is invalid: {error}"
            )))
        })?;

        let model_id = database.id_generator().generate_id();
        let upstream_model_name =
            normalize_initial_upstream_name(&input.model_name, input.real_model_name.as_deref())
                .map_err(|error| {
                    PersistenceError::ParamInvalid(Some(format!(
                        "Provider bootstrap Model is invalid: {error}"
                    )))
                })?;
        let model_aggregate = VersionedModelAggregate {
            root: ModelRoot {
                id: model_id,
                provider_id: input.provider_id,
                current_version_id: model_id,
                current_public_name: input.model_name.clone(),
                model_kind: input.model_kind,
                billing_mode: input.billing_mode,
                current_rate_card_id: None,
                revision: 0,
                deleted_at: None,
                created_at: current_time,
                updated_at: current_time,
            },
            current: ModelVersion {
                id: model_id,
                model_id,
                provider_id: input.provider_id,
                version_no: 1,
                public_name: input.model_name.clone(),
                upstream_model_name,
                source_selection_mode: "INHERIT_ALL".to_string(),
                is_enabled: true,
                direct_access_enabled: true,
                created_at: current_time,
            },
            bindings: Vec::new(),
        };
        model_aggregate.validate(&[]).map_err(|error| {
            PersistenceError::ParamInvalid(Some(format!(
                "Provider bootstrap Model is invalid: {error}"
            )))
        })?;

        let input = input.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        let provider_root = &provider_aggregate.root;
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(provider::table).values((
                                provider::dsl::id.eq(provider_root.id),
                                provider::dsl::current_version_id
                                    .eq(provider_root.current_version_id),
                                provider::dsl::provider_key.eq(&provider_root.provider_key),
                                provider::dsl::current_name.eq(&provider_root.current_name),
                                provider::dsl::balance_query_config_json.eq(None::<String>),
                                provider::dsl::revision.eq(provider_root.revision),
                                provider::dsl::deleted_at.eq(provider_root.deleted_at),
                                provider::dsl::created_at.eq(provider_root.created_at),
                                provider::dsl::updated_at.eq(provider_root.updated_at),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let source = &provider_aggregate.sources[0];
                        let wire_family = match source.root.wire_family {
                            UpstreamWireFamily::Openai => "OPENAI",
                            UpstreamWireFamily::Responses => "RESPONSES",
                            UpstreamWireFamily::Anthropic => "ANTHROPIC",
                            UpstreamWireFamily::Gemini => "GEMINI",
                        };
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(upstream_source::table).values((
                                upstream_source::dsl::id.eq(source.root.id),
                                upstream_source::dsl::provider_id.eq(source.root.provider_id),
                                upstream_source::dsl::current_version_id
                                    .eq(source.root.current_version_id),
                                upstream_source::dsl::wire_family.eq(wire_family),
                                upstream_source::dsl::profile_type
                                    .eq(DbUpstreamProfileType::from(source.root.profile_type)),
                                upstream_source::dsl::revision.eq(source.root.revision),
                                upstream_source::dsl::deleted_at.eq(source.root.deleted_at),
                                upstream_source::dsl::created_at.eq(source.root.created_at),
                                upstream_source::dsl::updated_at.eq(source.root.updated_at),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(upstream_source_version::table).values((
                                upstream_source_version::dsl::id.eq(source.current.id),
                                upstream_source_version::dsl::source_id
                                    .eq(source.current.source_id),
                                upstream_source_version::dsl::version_no
                                    .eq(source.current.version_no),
                                upstream_source_version::dsl::is_enabled
                                    .eq(source.current.is_enabled),
                                upstream_source_version::dsl::reported_cost_profile.eq(
                                    DbReportedCostProfile::from(
                                        source.current.reported_cost_profile,
                                    ),
                                ),
                                upstream_source_version::dsl::base_url.eq(&source.current.base_url),
                                upstream_source_version::dsl::use_proxy
                                    .eq(source.current.use_proxy),
                                upstream_source_version::dsl::chat_completions_enabled
                                    .eq(source.current.chat_completions_enabled),
                                upstream_source_version::dsl::chat_completions_path_override
                                    .eq(&source.current.chat_completions_path_override),
                                upstream_source_version::dsl::embeddings_enabled
                                    .eq(source.current.embeddings_enabled),
                                upstream_source_version::dsl::embeddings_path_override
                                    .eq(&source.current.embeddings_path_override),
                                upstream_source_version::dsl::rerank_enabled
                                    .eq(source.current.rerank_enabled),
                                upstream_source_version::dsl::rerank_path_override
                                    .eq(&source.current.rerank_path_override),
                                upstream_source_version::dsl::created_at
                                    .eq(source.current.created_at),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let provider_version = &provider_aggregate.current;
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(provider_version::table).values((
                                provider_version::dsl::id.eq(provider_version.id),
                                provider_version::dsl::provider_id.eq(provider_version.provider_id),
                                provider_version::dsl::version_no.eq(provider_version.version_no),
                                provider_version::dsl::name.eq(&provider_version.name),
                                provider_version::dsl::is_enabled.eq(provider_version.is_enabled),
                                provider_version::dsl::credential_selection_mode.eq(
                                    DbProviderApiKeyMode::from(
                                        provider_version.credential_selection_mode.clone(),
                                    ),
                                ),
                                provider_version::dsl::default_source_id
                                    .eq(provider_version.default_source_id),
                                provider_version::dsl::created_at.eq(provider_version.created_at),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(provider_credential::table).values((
                                provider_credential::dsl::id.eq(input.provider_api_key_id),
                                provider_credential::dsl::provider_id.eq(input.provider_id),
                                provider_credential::dsl::description
                                    .eq(&input.api_key_description),
                                provider_credential::dsl::key_prefix.eq(&input.key_prefix),
                                provider_credential::dsl::key_last4.eq(&input.key_last4),
                                provider_credential::dsl::secret_ciphertext
                                    .eq(input.encrypted_secret.ciphertext()),
                                provider_credential::dsl::secret_nonce
                                    .eq(input.encrypted_secret.nonce()),
                                provider_credential::dsl::secret_format_version
                                    .eq(input.encrypted_secret.format_version()),
                                provider_credential::dsl::secret_key_fingerprint
                                    .eq(input.encrypted_secret.key_fingerprint()),
                                provider_credential::dsl::secret_hmac.eq(&input.secret_hmac),
                                provider_credential::dsl::is_enabled.eq(true),
                                provider_credential::dsl::deleted_at.eq(None::<i64>),
                                provider_credential::dsl::created_at.eq(current_time),
                                provider_credential::dsl::updated_at.eq(current_time),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let model_root = &model_aggregate.root;
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(model::table).values((
                                model::dsl::id.eq(model_root.id),
                                model::dsl::provider_id.eq(model_root.provider_id),
                                model::dsl::current_version_id.eq(model_root.current_version_id),
                                model::dsl::current_public_name.eq(&model_root.current_public_name),
                                model::dsl::model_kind.eq(DbModelKind::from(model_root.model_kind)),
                                model::dsl::billing_mode
                                    .eq(DbBillingMode::from(model_root.billing_mode)),
                                model::dsl::current_rate_card_id.eq(None::<i64>),
                                model::dsl::revision.eq(model_root.revision),
                                model::dsl::deleted_at.eq(None::<i64>),
                                model::dsl::created_at.eq(model_root.created_at),
                                model::dsl::updated_at.eq(model_root.updated_at),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let model_version = &model_aggregate.current;
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(model_version::table).values((
                                model_version::dsl::id.eq(model_version.id),
                                model_version::dsl::model_id.eq(model_version.model_id),
                                model_version::dsl::provider_id.eq(model_version.provider_id),
                                model_version::dsl::version_no.eq(model_version.version_no),
                                model_version::dsl::public_name.eq(&model_version.public_name),
                                model_version::dsl::upstream_model_name
                                    .eq(&model_version.upstream_model_name),
                                model_version::dsl::source_selection_mode
                                    .eq(&model_version.source_selection_mode),
                                model_version::dsl::is_enabled.eq(model_version.is_enabled),
                                model_version::dsl::direct_access_enabled
                                    .eq(model_version.direct_access_enabled),
                                model_version::dsl::created_at.eq(model_version.created_at),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        Ok::<(), PersistenceError>(())
                    })
                })
            })
            .await?;

        let provider = Self::get_by_id(database, input.provider_id).await?;
        let created_key =
            ProviderApiKeyRepository::list_summaries_by_provider_id(database, input.provider_id)
                .await?
                .into_iter()
                .find(|credential| credential.id == input.provider_api_key_id)
                .ok_or_else(|| {
                    PersistenceError::InternalServerError(Some(
                        "Provider bootstrap Credential projection is missing".to_string(),
                    ))
                })?;
        let created_model = crate::model::ModelRepository::get_by_id(database, model_id).await?;
        Ok(BootstrapProviderResult {
            provider,
            created_key,
            created_model,
        })
    }

    pub async fn delete_with_dependents(
        database: &DatabaseRuntime,
        target_id_value: i64,
    ) -> Result<ProviderDeleteResult, ProviderDeleteError> {
        let now = Utc::now().timestamp_millis();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        let affected_models =
                            diesel_async::RunQueryDsl::load::<(i64, String)>(
                                model::table
                                    .inner_join(model_version::table.on(
                                        model_version::dsl::id.eq(model::dsl::current_version_id),
                                    ))
                                    .filter(model::dsl::provider_id.eq(target_id_value))
                                    .filter(model::dsl::deleted_at.is_null())
                                    .select((model::dsl::id, model_version::dsl::public_name))
                                    .order(model::dsl::id.asc()),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                        let model_ids = affected_models
                            .iter()
                            .map(|(id, _)| *id)
                            .collect::<Vec<_>>();
                        let references = if model_ids.is_empty() {
                            Vec::new()
                        } else {
                            diesel_async::RunQueryDsl::load::<(i64, i64)>(
                                logical_model::table
                                    .inner_join(
                                        logical_model_version::table
                                            .on(logical_model_version::dsl::id
                                                .eq(logical_model::dsl::current_version_id)),
                                    )
                                    .filter(
                                        logical_model_version::dsl::target_model_id
                                            .eq_any(&model_ids),
                                    )
                                    .filter(logical_model::dsl::deleted_at.is_null())
                                    .select((
                                        logical_model::dsl::id,
                                        logical_model_version::dsl::target_model_id,
                                    ))
                                    .order(logical_model::dsl::id.asc()),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?
                            .into_iter()
                            .map(|(logical_model_id, target_model_id)| {
                                LogicalModelTargetReference {
                                    logical_model_id,
                                    target_model_id,
                                }
                            })
                            .collect()
                        };
                        if !references.is_empty() {
                            return Err(ProviderDeleteError::LogicalModelReferences {
                                provider_id: target_id_value,
                                references,
                            });
                        }
                        let mut affected_rate_card_ids = if model_ids.is_empty() {
                            Vec::new()
                        } else {
                            diesel_async::RunQueryDsl::load::<Option<i64>>(
                                model::table
                                    .filter(model::dsl::id.eq_any(&model_ids))
                                    .select(model::dsl::current_rate_card_id),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>()
                        };
                        affected_rate_card_ids.sort_unstable();
                        affected_rate_card_ids.dedup();

                        let updated = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                provider::table
                                    .filter(provider::dsl::id.eq(target_id_value))
                                    .filter(provider::dsl::deleted_at.is_null()),
                            )
                            .set((
                                provider::dsl::deleted_at.eq(now),
                                provider::dsl::updated_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if updated == 0 {
                            return Ok(ProviderDeleteResult {
                                updated,
                                affected_models: Vec::new(),
                                affected_rate_card_ids: Vec::new(),
                            });
                        }
                        if !model_ids.is_empty() {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    model::table.filter(model::dsl::id.eq_any(&model_ids)),
                                )
                                .set((
                                    model::dsl::deleted_at.eq(now),
                                    model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                        }
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                upstream_source::table
                                    .filter(upstream_source::dsl::provider_id.eq(target_id_value))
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
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                provider_credential::table
                                    .filter(
                                        provider_credential::dsl::provider_id.eq(target_id_value),
                                    )
                                    .filter(provider_credential::dsl::deleted_at.is_null()),
                            )
                            .set((
                                provider_credential::dsl::deleted_at.eq(now),
                                provider_credential::dsl::is_enabled.eq(false),
                                provider_credential::dsl::secret_ciphertext.eq(None::<Vec<u8>>),
                                provider_credential::dsl::secret_nonce.eq(None::<Vec<u8>>),
                                provider_credential::dsl::secret_format_version.eq(None::<i32>),
                                provider_credential::dsl::secret_key_fingerprint.eq(None::<String>),
                                provider_credential::dsl::secret_hmac.eq(None::<String>),
                                provider_credential::dsl::updated_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        let source_ids = diesel_async::RunQueryDsl::load::<i64>(
                            upstream_source::table
                                .filter(upstream_source::dsl::provider_id.eq(target_id_value))
                                .select(upstream_source::dsl::id),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if !source_ids.is_empty() {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    request_patch_variant::table
                                        .filter(
                                            request_patch_variant::dsl::source_id
                                                .eq_any(source_ids),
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
                        }
                        Ok(ProviderDeleteResult {
                            updated,
                            affected_models: affected_models
                                .into_iter()
                                .map(|(id, model_name)| DeletedProviderModel { id, model_name })
                                .collect(),
                            affected_rate_card_ids,
                        })
                    })
                })
            })
            .await
    }

    /// Soft deletes a provider record by setting `deleted_at` to the current time and `is_enabled` to false.
    pub async fn delete(
        database: &DatabaseRuntime,
        target_id_value: i64,
    ) -> Result<usize, ProviderDeleteError> {
        Ok(Self::delete_with_dependents(database, target_id_value)
            .await?
            .updated)
    }
}

fn provider_api_key_selection_from_row(
    row: ProviderApiKeySelectionTuple,
) -> DbResult<ProviderApiKeySelection> {
    let stored =
        StoredProviderSecretEnvelope::try_from_optional_parts(row.4, row.5, row.6, row.7, row.8)
            .map_err(|_| {
                PersistenceError::DatabaseFatal(Some(
                    "Provider API key secret contract is incomplete".to_string(),
                ))
            })?
            .ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some(
                    "Provider API key secret contract is incomplete".to_string(),
                ))
            })?;
    Ok(ProviderApiKeySelection {
        id: row.0,
        provider_id: row.1,
        key_prefix: row.2,
        key_last4: row.3,
        secret: stored.into_parts().0,
    })
}

pub struct ProviderApiKeyRepository;

mod api_key;
mod balance;

#[cfg(test)]
mod tests;
