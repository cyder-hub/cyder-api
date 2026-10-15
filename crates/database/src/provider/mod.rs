use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use chrono::Utc;
use cyder_domain::operation_audit::{OperationKind, OperationTarget};
use diesel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::DbResult;
use crate::error::PersistenceError;
use crate::request_patch::{RequestPatchVariantAggregate, RequestPatchVariantRepository};
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::schema::db_enum::{DbChannelCredentialForm, DbChannelType, DbProviderApiKeyMode};
use crate::{IncompleteStoredSecret, StoredProviderSecretEnvelope, StoredSecretEnvelope};
use cyder_domain::channel::{
    CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelCredentialForm, ChannelType,
};
use cyder_domain::enums::ProviderApiKeyMode;
use cyder_domain::provider::{
    Provider, ProviderAggregate, ProviderCatalogAggregate, ProviderCredentialSummary, ProviderRoot,
    ProviderSummaryItem, ProviderVersion, ProviderVersionDraft,
};

mod versioned_repository;

pub use credential_repository::{
    NewProviderCredential, ProviderCredentialRepository, ProviderCredentialRepositoryError,
    UpdateProviderCredentialMetadata,
};

pub use balance::{
    AvailableProviderBalanceCredential, ProviderBalanceCredentialTarget,
    ProviderBalanceQueryRepository, ProviderBalanceQueryTarget,
};

pub use versioned_repository::{
    ProviderVersionedRepository, ProviderVersionedRepositoryError, VersionedWriteOutcome,
};

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct NewProvider {
    pub id: i64,
    pub provider_key: String,
    pub name: String,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub channel_type: ChannelType,
    pub config_structure_version: u32,
    pub channel_config: ChannelConfig,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct UpdateProviderData {
    pub name: Option<String>,
    pub is_enabled: Option<bool>,
    pub credential_selection_mode: Option<ProviderApiKeyMode>,
    pub channel_config: Option<ChannelConfig>,
}

#[derive(Queryable)]
pub(crate) struct ProviderDb {
    id: i64,
    current_version_id: i64,
    revision: i64,
    provider_key: String,
    name: String,
    is_enabled: bool,
    deleted_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
    credential_selection_mode: DbProviderApiKeyMode,
    channel_type: DbChannelType,
    config_structure_version: i32,
    config_json: String,
}

impl ProviderDb {
    pub(crate) fn from_db(self) -> DbResult<Provider> {
        let channel_type = self.channel_type.into();
        let config_structure_version =
            u32::try_from(self.config_structure_version).map_err(|_| {
                PersistenceError::DatabaseFatal(Some(
                    "Persisted channel config version is invalid".into(),
                ))
            })?;
        let channel_config =
            ChannelConfig::from_json(channel_type, config_structure_version, &self.config_json)
                .map_err(|_| {
                    PersistenceError::DatabaseFatal(Some(
                        "Persisted channel configuration is invalid".into(),
                    ))
                })?;
        Ok(Provider {
            id: self.id,
            current_version_id: self.current_version_id,
            revision: self.revision,
            provider_key: self.provider_key,
            name: self.name,
            is_enabled: self.is_enabled,
            deleted_at: self.deleted_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
            credential_selection_mode: self.credential_selection_mode.into(),
            channel_type,
            config_structure_version,
            channel_config,
        })
    }
}

mod _postgres_model {}
mod _sqlite_model {}

macro_rules! provider_projection {
    () => {
        (
            provider::dsl::id,
            provider::dsl::current_version_id,
            provider::dsl::revision,
            provider::dsl::provider_key,
            diesel::dsl::sql::<diesel::sql_types::Text>("provider.name"),
            provider_version::dsl::is_enabled,
            provider::dsl::deleted_at,
            provider::dsl::created_at,
            provider::dsl::updated_at,
            provider_version::dsl::credential_selection_mode,
            provider_version::dsl::channel_type,
            provider_version::dsl::config_structure_version,
            provider_version::dsl::config_json,
        )
    };
}

#[derive(Clone)]
pub struct StoredProviderApiKey {
    pub id: i64,
    pub provider_id: i64,
    pub credential_form: ChannelCredentialForm,
    pub description: Option<String>,
    pub key_mask: String,
    pub revision: i64,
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
    pub credential_form: ChannelCredentialForm,
    pub key_mask: String,
    pub revision: i64,
    pub description: Option<String>,
    pub is_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub secret: StoredSecretEnvelope,
}

impl std::fmt::Debug for ProviderApiKeySelection {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProviderApiKeySelection")
            .field("id", &self.id)
            .field("provider_id", &self.provider_id)
            .field("key_mask", &self.key_mask)
            .field("revision", &self.revision)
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
            .field("key_mask", &self.key_mask)
            .field("revision", &self.revision)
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

pub type NewProviderApiKey = NewProviderCredential;
pub type UpdateProviderApiKeyMetadata = UpdateProviderCredentialMetadata;

type StoredProviderApiKeyTuple = (
    i64,
    i64,
    Option<String>,
    String,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
    Option<String>,
    Option<i64>,
    bool,
    i64,
    i64,
    DbChannelCredentialForm,
);

type ProviderApiKeySelectionTuple = (
    i64,
    i64,
    String,
    i64,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<String>,
    Option<String>,
    DbChannelCredentialForm,
    Option<String>,
    bool,
    i64,
    i64,
);

fn stored_provider_api_key_from_tuple(row: StoredProviderApiKeyTuple) -> StoredProviderApiKey {
    StoredProviderApiKey {
        id: row.0,
        provider_id: row.1,
        credential_form: row.14.into(),
        description: row.2,
        key_mask: row.3,
        revision: row.4,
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
            diesel::dsl::sql::<diesel::sql_types::Text>("provider_credential.key_mask"),
            diesel::dsl::sql::<diesel::sql_types::BigInt>("provider_credential.revision"),
            provider_credential::dsl::secret_ciphertext,
            provider_credential::dsl::secret_nonce,
            provider_credential::dsl::secret_format_version,
            provider_credential::dsl::secret_key_fingerprint,
            provider_credential::dsl::secret_hmac,
            provider_credential::dsl::deleted_at,
            provider_credential::dsl::is_enabled,
            provider_credential::dsl::created_at,
            provider_credential::dsl::updated_at,
            provider_credential::dsl::credential_form,
        )
    };
}

#[derive(Clone)]
pub struct BootstrapProviderInput {
    pub provider_id: i64,
    pub provider_key: String,
    pub name: String,
    pub channel_type: ChannelType,
    pub config_structure_version: u32,
    pub channel_config: ChannelConfig,
    pub credential_form: ChannelCredentialForm,
    pub credential_selection_mode: ProviderApiKeyMode,
    pub credential_id: i64,
    pub credential_description: Option<String>,
    pub key_mask: String,
    pub encrypted_secret: StoredSecretEnvelope,
    pub secret_hmac: String,
}

impl std::fmt::Debug for BootstrapProviderInput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BootstrapProviderInput")
            .field("provider_id", &self.provider_id)
            .field("channel_type", &self.channel_type)
            .field("credential_id", &self.credential_id)
            .field("credential_form", &self.credential_form)
            .field("secret_material", &"<redacted>")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Serialize)]
pub struct BootstrapProviderResult {
    pub provider: ProviderAggregate,
    pub created_credential: ProviderCredentialSummary,
}

#[derive(Debug, Serialize)]
pub struct ProviderDetail {
    pub provider: ProviderAggregate,
    pub credentials: Vec<ProviderCredentialSummary>,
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
    ($connection:ident as $conn:ident, no_models, $block:block) => {{
        match $connection {
            crate::runtime::RuntimeConnection::Postgres($conn) => {
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
            crate::runtime::RuntimeConnection::Sqlite($conn) => {
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
        }
    }};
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

mod credential_repository;

fn map_provider_versioned_error(error: ProviderVersionedRepositoryError) -> PersistenceError {
    match error {
        ProviderVersionedRepositoryError::Persistence(error) => error,
        ProviderVersionedRepositoryError::Contract(error) => {
            PersistenceError::ParamInvalid(Some(error.to_string()))
        }
        ProviderVersionedRepositoryError::RevisionConflict => {
            PersistenceError::ParamInvalid(Some("Provider revision changed before commit".into()))
        }
    }
}

pub struct ProviderRepository;

fn aggregate_projection(aggregate: ProviderCatalogAggregate) -> ProviderAggregate {
    ProviderAggregate {
        provider: Provider {
            id: aggregate.root.id,
            current_version_id: aggregate.root.current_version_id,
            revision: aggregate.root.revision,
            provider_key: aggregate.root.provider_key,
            name: aggregate.root.name,
            is_enabled: aggregate.current.is_enabled,
            deleted_at: aggregate.root.deleted_at,
            created_at: aggregate.root.created_at,
            updated_at: aggregate.root.updated_at,
            credential_selection_mode: aggregate.current.credential_selection_mode,
            channel_type: aggregate.current.channel_type,
            config_structure_version: aggregate.current.config_structure_version,
            channel_config: aggregate.current.channel_config,
        },
    }
}

impl ProviderRepository {
    pub async fn get_by_key(
        database: &DatabaseRuntime,
        provider_key_val: &str,
    ) -> DbResult<Option<ProviderAggregate>> {
        let provider_key_val = provider_key_val.to_owned();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let row = diesel_async::RunQueryDsl::first::<ProviderDb>(
                            provider::table
                                .inner_join(
                                    provider_version::table.on(provider_version::dsl::id
                                        .eq(provider::dsl::current_version_id)
                                        .and(
                                            provider_version::dsl::provider_id
                                                .eq(provider::dsl::id),
                                        )),
                                )
                                .filter(provider::dsl::provider_key.eq(&provider_key_val))
                                .filter(provider::dsl::deleted_at.is_null())
                                .select(provider_projection!()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(PersistenceError::from)?;
                        row.map(ProviderDb::from_db)
                            .transpose()
                            .map(|row| row.map(|provider| ProviderAggregate { provider }))
                    })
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
                    async_db_execute!(connection as conn, {
                        let row = diesel_async::RunQueryDsl::first::<ProviderDb>(
                            provider::table
                                .inner_join(
                                    provider_version::table.on(provider_version::dsl::id
                                        .eq(provider::dsl::current_version_id)
                                        .and(
                                            provider_version::dsl::provider_id
                                                .eq(provider::dsl::id),
                                        )),
                                )
                                .filter(provider::dsl::id.eq(target_id_value))
                                .filter(provider::dsl::deleted_at.is_null())
                                .select(provider_projection!()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| match error {
                            diesel::result::Error::NotFound => PersistenceError::ParamInvalid(
                                Some(format!("Provider with id {target_id_value} not found")),
                            ),
                            other => PersistenceError::from(other),
                        })?;
                        ProviderDb::from_db(row).map(|provider| ProviderAggregate { provider })
                    })
                })
            })
            .await
    }

    pub async fn list_all(database: &DatabaseRuntime) -> DbResult<Vec<ProviderAggregate>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<ProviderDb>(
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
                                .order(provider::dsl::created_at.desc())
                                .select(provider_projection!()),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?
                        .into_iter()
                        .map(|row| row.from_db().map(|provider| ProviderAggregate { provider }))
                        .collect()
                    })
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
                channel_type: aggregate.channel_type,
                balance_query_available: balance_available.contains(&aggregate.id),
            })
            .collect())
    }

    pub async fn get_detail_by_id(
        database: &DatabaseRuntime,
        provider_id_val: i64,
    ) -> DbResult<ProviderDetail> {
        let provider = Self::get_by_id(database, provider_id_val).await?;
        let credentials =
            ProviderApiKeyRepository::list_summaries_by_provider_id(database, provider_id_val)
                .await?;
        let request_patch_variants =
            RequestPatchVariantRepository::list_by_provider_ids(database, &[provider_id_val])
                .await?;
        Ok(ProviderDetail {
            provider,
            credentials,
            request_patch_variants,
        })
    }

    /// Creates one channel instance and its immutable initial configuration.
    #[cfg(any(test, feature = "test-support"))]
    pub async fn create(
        database: &DatabaseRuntime,
        input: &NewProvider,
    ) -> DbResult<ProviderAggregate> {
        Self::create_write(database, input, MutationAudit::HistoricalFixture).await
    }

    pub async fn create_audited(
        database: &DatabaseRuntime,
        input: &NewProvider,
        audit: DatabaseMutationAudit,
    ) -> DbResult<ProviderAggregate> {
        Self::create_write(database, input, MutationAudit::Required(audit)).await
    }

    pub(crate) async fn create_write(
        database: &DatabaseRuntime,
        input: &NewProvider,
        audit: MutationAudit,
    ) -> DbResult<ProviderAggregate> {
        let aggregate = ProviderCatalogAggregate {
            root: ProviderRoot {
                id: input.id,
                current_version_id: input.id,
                provider_key: input.provider_key.clone(),
                name: input.name.clone(),
                revision: 0,
                deleted_at: None,
                created_at: input.created_at,
                updated_at: input.updated_at,
            },
            current: ProviderVersion {
                id: input.id,
                provider_id: input.id,
                is_enabled: input.is_enabled,
                credential_selection_mode: input.credential_selection_mode.clone(),
                channel_type: input.channel_type,
                config_structure_version: input.config_structure_version,
                channel_config: input.channel_config.clone(),
                created_at: input.created_at,
            },
        };
        let committed_projection = aggregate_projection(aggregate.clone());
        ProviderVersionedRepository::create_write(database, aggregate, audit)
            .await
            .map_err(map_provider_versioned_error)?;
        Ok(committed_projection)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn update(
        database: &DatabaseRuntime,
        id_value: i64,
        update_data: &UpdateProviderData,
    ) -> DbResult<ProviderAggregate> {
        let current_time = Utc::now().timestamp_millis();
        let current = ProviderVersionedRepository::get(database, id_value)
            .await
            .map_err(map_provider_versioned_error)?;
        let channel_config = update_data
            .channel_config
            .clone()
            .unwrap_or_else(|| current.current.channel_config.clone());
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
                    .unwrap_or_else(|| current.root.name.clone()),
                is_enabled: update_data.is_enabled.unwrap_or(current.current.is_enabled),
                credential_selection_mode: update_data
                    .credential_selection_mode
                    .clone()
                    .unwrap_or(current.current.credential_selection_mode),
                channel_type: channel_config.channel_type(),
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config,
            },
        )
        .await
        .map_err(map_provider_versioned_error)?;
        Self::get_by_id(database, id_value).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn bootstrap(
        database: &DatabaseRuntime,
        input: &BootstrapProviderInput,
    ) -> DbResult<BootstrapProviderResult> {
        Self::bootstrap_write(database, input, MutationAudit::HistoricalFixture).await
    }

    pub async fn bootstrap_audited(
        database: &DatabaseRuntime,
        input: &BootstrapProviderInput,
        audit: DatabaseMutationAudit,
    ) -> DbResult<BootstrapProviderResult> {
        Self::bootstrap_write(database, input, MutationAudit::Required(audit)).await
    }

    pub(crate) async fn bootstrap_write(
        database: &DatabaseRuntime,
        input: &BootstrapProviderInput,
        audit: MutationAudit,
    ) -> DbResult<BootstrapProviderResult> {
        audit.require(
            OperationKind::ProviderBootstrap,
            OperationTarget::Provider {
                id: input.provider_id,
            },
            Some(0),
        )?;
        let current_time = Utc::now().timestamp_millis();
        input
            .channel_type
            .definition()
            .validate_credential(input.credential_form)
            .map_err(|_| {
                PersistenceError::ParamInvalid(Some(
                    "Bootstrap Credential form is incompatible with its channel".into(),
                ))
            })?;
        if input.credential_id <= 0
            || input.key_mask.is_empty()
            || input.key_mask.chars().count() > 128
            || input
                .credential_description
                .as_ref()
                .is_some_and(|description| {
                    description.chars().count() > 500 || description.chars().any(char::is_control)
                })
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "Provider bootstrap Credential is invalid".to_string(),
            )));
        }

        let provider_aggregate = ProviderCatalogAggregate {
            root: ProviderRoot {
                id: input.provider_id,
                current_version_id: input.provider_id,
                provider_key: input.provider_key.clone(),
                name: input.name.clone(),
                revision: 0,
                deleted_at: None,
                created_at: current_time,
                updated_at: current_time,
            },
            current: ProviderVersion {
                id: input.provider_id,
                provider_id: input.provider_id,
                is_enabled: true,
                credential_selection_mode: input.credential_selection_mode.clone(),
                channel_type: input.channel_type,
                config_structure_version: input.config_structure_version,
                channel_config: input.channel_config.clone(),
                created_at: current_time,
            },
        };
        provider_aggregate.validate_for_create().map_err(|error| {
            PersistenceError::ParamInvalid(Some(format!(
                "Provider bootstrap aggregate is invalid: {error}"
            )))
        })?;

        let config_json = provider_aggregate
            .current
            .channel_config
            .to_json()
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let config_structure_version =
            i32::try_from(provider_aggregate.current.config_structure_version).map_err(|_| {
                PersistenceError::ParamInvalid(Some("Channel config version is invalid".into()))
            })?;
        let input = input.clone();
        let committed_projection = BootstrapProviderResult {
            provider: aggregate_projection(provider_aggregate.clone()),
            created_credential: ProviderCredentialSummary {
                id: input.credential_id,
                provider_id: input.provider_id,
                credential_form: input.credential_form,
                description: input.credential_description.clone(),
                key_mask: input.key_mask.clone(),
                revision: 1,
                is_enabled: true,
                created_at: current_time,
                updated_at: current_time,
            },
        };
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        versioned_repository::insert_provider_root!(conn, &provider_aggregate.root)?;
                        versioned_repository::insert_provider_version!(conn, &provider_aggregate.current)?;
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO provider_credential(id,credential_form,provider_id,description,key_mask,revision,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,deleted_at,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)")
.bind::<diesel::sql_types::BigInt,_>(input.credential_id)
.bind::<diesel::sql_types::Text,_>(DbChannelCredentialForm::from(input.credential_form))
.bind::<diesel::sql_types::BigInt,_>(input.provider_id)
.bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>,_>(&input.credential_description)
.bind::<diesel::sql_types::Text,_>(&input.key_mask)
.bind::<diesel::sql_types::BigInt,_>(1_i64)
.bind::<diesel::sql_types::Nullable<diesel::sql_types::Binary>,_>(input.encrypted_secret.ciphertext())
.bind::<diesel::sql_types::Nullable<diesel::sql_types::Binary>,_>(input.encrypted_secret.nonce())
.bind::<diesel::sql_types::Nullable<diesel::sql_types::Integer>,_>(input.encrypted_secret.format_version())
.bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>,_>(input.encrypted_secret.key_fingerprint())
.bind::<diesel::sql_types::Nullable<diesel::sql_types::Text>,_>(&input.secret_hmac)
.bind::<diesel::sql_types::Bool,_>(true)
.bind::<diesel::sql_types::Nullable<diesel::sql_types::BigInt>,_>(None::<i64>)
.bind::<diesel::sql_types::BigInt,_>(current_time)
.bind::<diesel::sql_types::BigInt,_>(current_time),
                            &mut *conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        append_mutation_audit!(conn, audit);
                        Ok::<(), PersistenceError>(())
                    })
                })
            })
            .await?;

        Ok(committed_projection)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn delete_with_dependents(
        database: &DatabaseRuntime,
        target_id_value: i64,
    ) -> Result<ProviderDeleteResult, ProviderDeleteError> {
        Self::delete_with_dependents_write(
            database,
            target_id_value,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn delete_with_dependents_audited(
        database: &DatabaseRuntime,
        target_id_value: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<ProviderDeleteResult, ProviderDeleteError> {
        Self::delete_with_dependents_write(
            database,
            target_id_value,
            MutationAudit::Required(audit),
        )
        .await
    }

    pub(crate) async fn delete_with_dependents_write(
        database: &DatabaseRuntime,
        target_id_value: i64,
        audit: MutationAudit,
    ) -> Result<ProviderDeleteResult, ProviderDeleteError> {
        audit.require(
            OperationKind::ProviderDelete,
            OperationTarget::Provider {
                id: target_id_value,
            },
            None,
        )?;
        let now = Utc::now().timestamp_millis();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        let owner = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("UPDATE provider SET revision=revision WHERE id=$1 AND deleted_at IS NULL")
                                .bind::<diesel::sql_types::BigInt,_>(target_id_value), &mut *conn,
                        ).await.map_err(PersistenceError::from)?;
                        if owner != 1 { return Ok(ProviderDeleteResult { updated: 0, affected_models: Vec::new(), affected_rate_card_ids: Vec::new() }); }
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
                                model_billing_profile::table
                                    .inner_join(
                                        model_billing_profile_version::table
                                            .on(model_billing_profile_version::dsl::id.eq(
                                                model_billing_profile::dsl::current_version_id,
                                            )),
                                    )
                                    .filter(model_billing_profile::dsl::model_id.eq_any(&model_ids))
                                    .select(model_billing_profile_version::dsl::rate_card_id),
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
                        // Lock the live set before reading business revisions. Credential insertion
                        // holds the Provider owner lock, so this set cannot grow during deletion.
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("UPDATE provider_credential SET revision=revision WHERE provider_id=$1 AND deleted_at IS NULL")
                                .bind::<diesel::sql_types::BigInt,_>(target_id_value), &mut *conn,
                        ).await.map_err(PersistenceError::from)?;
                        let credentials = diesel_async::RunQueryDsl::load::<(i64,i64,i64)>(
                            provider_credential::table
                                .filter(provider_credential::dsl::provider_id.eq(target_id_value))
                                .filter(provider_credential::dsl::deleted_at.is_null())
                                .select((provider_credential::dsl::id, diesel::dsl::sql::<diesel::sql_types::BigInt>("provider_credential.revision"), provider_credential::dsl::updated_at))
                                .order(provider_credential::dsl::id.asc()), &mut *conn,
                        ).await.map_err(PersistenceError::from)?;
                        for (credential_id, revision, updated_at) in credentials {
                            let next_revision = revision.checked_add(1).ok_or_else(|| PersistenceError::ParamInvalid(Some("Provider credential revision overflow".into())))?;
                            if now < updated_at { return Err(PersistenceError::ParamInvalid(Some("Provider credential time moved backwards".into())).into()); }
                            let next_time = now.max(updated_at.checked_add(1).ok_or_else(|| PersistenceError::ParamInvalid(Some("Provider credential time overflow".into())))?);
                            let changed = diesel_async::RunQueryDsl::execute(
                                diesel::sql_query("UPDATE provider_credential SET revision=$1,updated_at=$2,deleted_at=$2,is_enabled=FALSE,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL WHERE id=$3 AND provider_id=$4 AND revision=$5 AND deleted_at IS NULL")
                                    .bind::<diesel::sql_types::BigInt,_>(next_revision).bind::<diesel::sql_types::BigInt,_>(next_time)
                                    .bind::<diesel::sql_types::BigInt,_>(credential_id).bind::<diesel::sql_types::BigInt,_>(target_id_value)
                                    .bind::<diesel::sql_types::BigInt,_>(revision), &mut *conn,
                            ).await.map_err(PersistenceError::from)?;
                            if changed != 1 { return Err(PersistenceError::InternalServerError(Some("Provider credential changed after deletion lock".into())).into()); }
                        }
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                request_patch_variant::table
                                    .filter(
                                        request_patch_variant::dsl::provider_id.eq(target_id_value),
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
                        append_mutation_audit!(conn, audit);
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
    #[cfg(any(test, feature = "test-support"))]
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
        credential_form: row.9.into(),
        key_mask: row.2,
        revision: row.3,
        description: row.10,
        is_enabled: row.11,
        created_at: row.12,
        updated_at: row.13,
        secret: stored.into_parts().0,
    })
}

pub struct ProviderApiKeyRepository;

mod api_key;
mod balance;

#[cfg(test)]
mod tests;
