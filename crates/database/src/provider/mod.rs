use chrono::Utc;
use diesel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::DbResult;
use crate::error::PersistenceError;
use crate::model::NewModel;
use crate::request_patch::{RequestPatchVariantAggregate, RequestPatchVariantRepository};
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::{IncompleteStoredSecret, StoredProviderSecretEnvelope, StoredSecretEnvelope};
use cyder_domain::enums::{BillingMode, ModelKind, ProviderApiKeyMode};
use cyder_domain::model::Model;
use cyder_domain::provider::{
    Provider, ProviderAggregate, ProviderApiKeySummary, ProviderSummaryItem,
};

pub(crate) mod source;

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

macro_rules! provider_models {
    ($module:ident, $schema:ident) => {
        pub(crate) mod $module {
            use super::*;
            use crate::$schema::provider;

            #[derive(Queryable, Selectable, Identifiable, AsChangeset)]
            #[diesel(table_name = provider)]
            pub(crate) struct ProviderDb {
                id: i64,
                provider_key: String,
                name: String,
                is_enabled: bool,
                deleted_at: Option<i64>,
                created_at: i64,
                updated_at: i64,
                #[diesel(deserialize_as = crate::schema::db_enum::DbProviderApiKeyMode)]
                #[diesel(serialize_as = crate::schema::db_enum::DbProviderApiKeyMode)]
                provider_api_key_mode: ProviderApiKeyMode,
            }

            #[derive(Insertable)]
            #[diesel(table_name = provider)]
            pub(crate) struct NewProviderDb {
                id: i64,
                provider_key: String,
                name: String,
                is_enabled: bool,
                created_at: i64,
                updated_at: i64,
                #[diesel(serialize_as = crate::schema::db_enum::DbProviderApiKeyMode)]
                provider_api_key_mode: ProviderApiKeyMode,
            }

            #[derive(AsChangeset)]
            #[diesel(table_name = provider)]
            pub(crate) struct UpdateProviderDataDb {
                provider_key: Option<String>,
                name: Option<String>,
                is_enabled: Option<bool>,
                #[diesel(serialize_as = crate::schema::db_enum::DbProviderApiKeyMode)]
                provider_api_key_mode: Option<ProviderApiKeyMode>,
            }

            impl ProviderDb {
                pub(crate) fn from_db(self) -> Provider {
                    Provider {
                        id: self.id,
                        provider_key: self.provider_key,
                        name: self.name,
                        is_enabled: self.is_enabled,
                        deleted_at: self.deleted_at,
                        created_at: self.created_at,
                        updated_at: self.updated_at,
                        provider_api_key_mode: self.provider_api_key_mode,
                    }
                }
            }

            impl NewProviderDb {
                pub(crate) fn to_db(value: &NewProvider) -> Self {
                    Self {
                        id: value.id,
                        provider_key: value.provider_key.clone(),
                        name: value.name.clone(),
                        is_enabled: value.is_enabled,
                        created_at: value.created_at,
                        updated_at: value.updated_at,
                        provider_api_key_mode: value.provider_api_key_mode.clone(),
                    }
                }
            }

            impl UpdateProviderDataDb {
                pub(crate) fn to_db(value: &UpdateProviderData) -> Self {
                    Self {
                        provider_key: value.provider_key.clone(),
                        name: value.name.clone(),
                        is_enabled: value.is_enabled,
                        provider_api_key_mode: value.provider_api_key_mode.clone(),
                    }
                }
            }
        }
    };
}

provider_models!(_postgres_model, _postgres_schema);
provider_models!(_sqlite_model, _sqlite_schema);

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

fn provider_api_key_summary_from_tuple(row: ProviderApiKeySummaryTuple) -> ProviderApiKeySummary {
    ProviderApiKeySummary {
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
            provider_api_key::dsl::id,
            provider_api_key::dsl::provider_id,
            provider_api_key::dsl::description,
            provider_api_key::dsl::key_prefix,
            provider_api_key::dsl::key_last4,
            provider_api_key::dsl::secret_ciphertext,
            provider_api_key::dsl::secret_nonce,
            provider_api_key::dsl::secret_format_version,
            provider_api_key::dsl::secret_key_fingerprint,
            provider_api_key::dsl::secret_hmac,
            provider_api_key::dsl::deleted_at,
            provider_api_key::dsl::is_enabled,
            provider_api_key::dsl::created_at,
            provider_api_key::dsl::updated_at,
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
    pub created_key: ProviderApiKeySummary,
    pub created_model: Model,
}

#[derive(Debug, Serialize)]
pub struct ProviderDetail {
    pub provider: ProviderAggregate,
    pub api_keys: Vec<ProviderApiKeySummary>,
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
                #[allow(unused_imports)]
                use self::_postgres_model::*;
                use crate::_postgres_schema::*;
                #[allow(unused_imports)]
                use crate::model::_postgres_model::{
                    ModelDb as BootstrapModelDb, NewModelDb as BootstrapNewModelDb,
                };
                #[allow(unused_imports)]
                use crate::provider::source::_postgres_model::{
                    NewUpstreamSourceDb as AggregateNewSourceDb,
                    UpstreamSourceDb as AggregateSourceDb,
                };
                use diesel::prelude::*;
                use diesel_async::AsyncConnection;
                $conn.transaction(async move |$conn| $block).await
            }
            crate::runtime::RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use self::_sqlite_model::*;
                use crate::_sqlite_schema::*;
                #[allow(unused_imports)]
                use crate::model::_sqlite_model::{
                    ModelDb as BootstrapModelDb, NewModelDb as BootstrapNewModelDb,
                };
                #[allow(unused_imports)]
                use crate::provider::source::_sqlite_model::{
                    NewUpstreamSourceDb as AggregateNewSourceDb,
                    UpstreamSourceDb as AggregateSourceDb,
                };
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
                            .filter(
                                provider::dsl::provider_key
                                    .eq(&provider_key_val)
                                    .and(provider::dsl::deleted_at.is_null()),
                            )
                            .select(ProviderDb::as_select());
                        let result: Result<ProviderDb, diesel::result::Error> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        result
                            .optional()
                            .map(|row| row.map(ProviderDb::from_db))
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Error fetching provider by key '{}': {}",
                                    provider_key_val, error
                                )))
                            })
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
                            .filter(
                                provider::dsl::id
                                    .eq(target_id_value)
                                    .and(provider::dsl::deleted_at.is_null()),
                            )
                            .select(ProviderDb::as_select());
                        let result: Result<ProviderDb, diesel::result::Error> =
                            diesel_async::RunQueryDsl::first(query, &mut **conn).await;
                        result.map(ProviderDb::from_db).map_err(|error| {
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
                        })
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
                            .filter(provider::dsl::deleted_at.is_null())
                            .order(provider::dsl::created_at.desc())
                            .select(ProviderDb::as_select());
                        let result: Result<Vec<ProviderDb>, diesel::result::Error> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn).await;
                        result
                            .map(|rows| {
                                rows.into_iter()
                                    .map(ProviderDb::from_db)
                                    .collect::<Vec<_>>()
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to list providers: {}",
                                    error
                                )))
                            })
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
        let new_provider_data = new_provider_data.clone();
        let new_source_data = new_source_data.cloned();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        let query = diesel::insert_into(provider::table)
                            .values(NewProviderDb::to_db(&new_provider_data))
                            .returning(ProviderDb::as_returning());
                        let provider =
                            diesel_async::RunQueryDsl::get_result::<ProviderDb>(query, &mut *conn)
                                .await
                                .map(ProviderDb::from_db)
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to insert provider aggregate: {error}"
                                    )))
                                })?;
                        let upstream_sources = match new_source_data {
                            Some(new_source) => {
                                if new_source.provider_id != provider.id {
                                    return Err(PersistenceError::ParamInvalid(Some(
                                        "upstream source must belong to its provider".to_string(),
                                    )));
                                }
                                let query = diesel::insert_into(upstream_source::table)
                                    .values(AggregateNewSourceDb::to_db(&new_source))
                                    .returning(AggregateSourceDb::as_returning());
                                let source = diesel_async::RunQueryDsl::get_result::<
                                    AggregateSourceDb,
                                >(query, &mut *conn)
                                .await
                                .map(AggregateSourceDb::from_db)
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to insert provider upstream source: {error}"
                                    )))
                                })?;
                                vec![source]
                            }
                            None => Vec::new(),
                        };
                        Ok(ProviderAggregate {
                            provider,
                            upstream_sources,
                        })
                    })
                })
            })
            .await
    }

    pub async fn update(
        database: &DatabaseRuntime,
        id_value: i64,
        update_data: &UpdateProviderData,
    ) -> DbResult<ProviderAggregate> {
        let current_time = Utc::now().timestamp_millis();
        let mut update_data = update_data.clone();
        update_data.provider_key = None;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        let query = diesel::update(
                            provider::table.filter(
                                provider::dsl::id
                                    .eq(id_value)
                                    .and(provider::dsl::deleted_at.is_null()),
                            ),
                        )
                        .set((
                            UpdateProviderDataDb::to_db(&update_data),
                            provider::dsl::updated_at.eq(current_time),
                        ))
                        .returning(ProviderDb::as_returning());
                        let provider =
                            diesel_async::RunQueryDsl::get_result::<ProviderDb>(query, &mut *conn)
                                .await
                                .map(ProviderDb::from_db)
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to update provider {}: {error}",
                                        id_value
                                    )))
                                })?;
                        let query = upstream_source::table
                            .filter(
                                upstream_source::dsl::provider_id
                                    .eq(id_value)
                                    .and(upstream_source::dsl::deleted_at.is_null()),
                            )
                            .order(upstream_source::dsl::id.asc())
                            .select(AggregateSourceDb::as_select());
                        let upstream_sources =
                            diesel_async::RunQueryDsl::load::<AggregateSourceDb>(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to load upstream source for provider {}: {error}",
                                        id_value
                                    )))
                                })?
                                .into_iter()
                                .map(AggregateSourceDb::from_db)
                                .collect();
                        Ok(ProviderAggregate {
                            provider,
                            upstream_sources,
                        })
                    })
                })
            })
            .await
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
        let input = input.clone();
        let current_time = Utc::now().timestamp_millis();
        let id_generator = std::sync::Arc::clone(database.id_generator());
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        let new_provider = NewProvider {
                            id: input.provider_id,
                            provider_key: input.provider_key.clone(),
                            name: input.name.clone(),
                            is_enabled: true,
                            created_at: current_time,
                            updated_at: current_time,
                            provider_api_key_mode: input.provider_api_key_mode,
                        };
                        let query = diesel::insert_into(provider::table)
                            .values(NewProviderDb::to_db(&new_provider))
                            .returning(ProviderDb::as_returning());
                        let provider =
                            diesel_async::RunQueryDsl::get_result::<ProviderDb>(query, &mut *conn)
                                .await
                                .map(ProviderDb::from_db)
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to insert bootstrap provider: {}",
                                        error
                                    )))
                                })?;
                        let query = diesel::insert_into(upstream_source::table)
                            .values(AggregateNewSourceDb::to_db(&input.source))
                            .returning(AggregateSourceDb::as_returning());
                        let upstream_source = diesel_async::RunQueryDsl::get_result::<
                            AggregateSourceDb,
                        >(query, &mut *conn)
                        .await
                        .map(AggregateSourceDb::from_db)
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to insert bootstrap upstream source: {}",
                                error
                            )))
                        })?;
                        let new_key = NewProviderApiKey {
                            id: input.provider_api_key_id,
                            provider_id: provider.id,
                            description: input.api_key_description,
                            key_prefix: input.key_prefix,
                            key_last4: input.key_last4,
                            encrypted_secret: input.encrypted_secret,
                            secret_hmac: input.secret_hmac,
                            is_enabled: true,
                            created_at: current_time,
                            updated_at: current_time,
                        };
                        let query = diesel::insert_into(provider_api_key::table)
                            .values((
                                provider_api_key::dsl::id.eq(new_key.id),
                                provider_api_key::dsl::provider_id.eq(new_key.provider_id),
                                provider_api_key::dsl::description.eq(new_key.description),
                                provider_api_key::dsl::key_prefix.eq(new_key.key_prefix),
                                provider_api_key::dsl::key_last4.eq(new_key.key_last4),
                                provider_api_key::dsl::secret_ciphertext
                                    .eq(Some(new_key.encrypted_secret.ciphertext().to_vec())),
                                provider_api_key::dsl::secret_nonce
                                    .eq(Some(new_key.encrypted_secret.nonce().to_vec())),
                                provider_api_key::dsl::secret_format_version
                                    .eq(Some(new_key.encrypted_secret.format_version())),
                                provider_api_key::dsl::secret_key_fingerprint.eq(Some(
                                    new_key.encrypted_secret.key_fingerprint().to_string(),
                                )),
                                provider_api_key::dsl::secret_hmac.eq(Some(new_key.secret_hmac)),
                                provider_api_key::dsl::is_enabled.eq(true),
                                provider_api_key::dsl::created_at.eq(current_time),
                                provider_api_key::dsl::updated_at.eq(current_time),
                            ))
                            .returning((
                                provider_api_key::dsl::id,
                                provider_api_key::dsl::provider_id,
                                provider_api_key::dsl::description,
                                provider_api_key::dsl::key_prefix,
                                provider_api_key::dsl::key_last4,
                                provider_api_key::dsl::is_enabled,
                                provider_api_key::dsl::created_at,
                                provider_api_key::dsl::updated_at,
                            ));
                        let created_key = diesel_async::RunQueryDsl::get_result::<
                            ProviderApiKeySummaryTuple,
                        >(query, &mut *conn)
                        .await
                        .map(provider_api_key_summary_from_tuple)
                        .map_err(|error| map_provider_api_key_write_error("insert", error))?;
                        let new_model = NewModel {
                            id: id_generator.generate_id(),
                            provider_id: provider.id,
                            model_name: input.model_name,
                            real_model_name: input.real_model_name,
                            model_kind: input.model_kind,
                            source_selection_mode: "INHERIT_ALL".to_string(),
                            billing_mode: input.billing_mode,
                            is_enabled: true,
                            is_direct_access_enabled: true,
                            created_at: current_time,
                            updated_at: current_time,
                        };
                        let query = diesel::insert_into(model::table)
                            .values(BootstrapNewModelDb::to_db(&new_model))
                            .returning(BootstrapModelDb::as_returning());
                        let created_model =
                            diesel_async::RunQueryDsl::get_result::<BootstrapModelDb>(
                                query, &mut *conn,
                            )
                            .await
                            .map(BootstrapModelDb::from_db)
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to insert bootstrap model: {}",
                                    error
                                )))
                            })?;
                        Ok(BootstrapProviderResult {
                            provider: ProviderAggregate {
                                provider,
                                upstream_sources: vec![upstream_source],
                            },
                            created_key,
                            created_model,
                        })
                    })
                })
            })
            .await
    }

    pub async fn delete_with_dependents(
        database: &DatabaseRuntime,
        target_id_value: i64,
    ) -> Result<ProviderDeleteResult, ProviderDeleteError> {
        let current_time = Utc::now().timestamp_millis();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    provider_async_transaction!(connection as conn, {
                        let query = diesel::update(provider::table.find(target_id_value)).set((
                            provider::dsl::deleted_at.eq(current_time),
                            provider::dsl::is_enabled.eq(false),
                            provider::dsl::updated_at.eq(current_time),
                        ));
                        let updated = diesel_async::RunQueryDsl::execute(query, &mut *conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to delete provider {}: {}",
                                    target_id_value, error
                                )))
                            })?;
                        if updated == 0 {
                            return Ok(ProviderDeleteResult {
                                updated,
                                affected_models: Vec::new(),
                                affected_rate_card_ids: Vec::new(),
                            });
                        }
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                model::table
                                    .filter(model::dsl::provider_id.eq(target_id_value)),
                            )
                            .set(model::dsl::id.eq(model::dsl::id)),
                            &mut *conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to lock Models for deleted provider {}: {}",
                                target_id_value, error
                            )))
                        })?;
                        let affected_models = diesel_async::RunQueryDsl::load::<(i64, String)>(
                            model::table
                                .filter(model::dsl::provider_id.eq(target_id_value))
                                .select((model::dsl::id, model::dsl::model_name))
                                .order(model::dsl::id.asc()),
                            &mut *conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load Models for deleted provider {}: {}",
                                target_id_value, error
                            )))
                        })?;
                        let affected_model_ids = affected_models
                            .iter()
                            .map(|(id, _)| *id)
                            .collect::<Vec<_>>();
                        if !affected_model_ids.is_empty() {
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    model::table.filter(
                                        model::dsl::id.eq_any(&affected_model_ids),
                                    ),
                                )
                                .set(model::dsl::is_direct_access_enabled.eq(false)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to close direct access for Models owned by deleted provider {}: {}",
                                    target_id_value, error
                                )))
                            })?;
                        }
                        let references = if affected_model_ids.is_empty() {
                            Vec::new()
                        } else {
                            diesel_async::RunQueryDsl::load::<(i64, i64)>(
                                logical_model::table
                                    .filter(
                                        logical_model::dsl::target_model_id
                                            .eq_any(&affected_model_ids),
                                    )
                                    .filter(logical_model::dsl::deleted_at.is_null())
                                    .select((
                                        logical_model::dsl::id,
                                        logical_model::dsl::target_model_id,
                                    ))
                                    .order((
                                        logical_model::dsl::id.asc(),
                                        logical_model::dsl::target_model_id.asc(),
                                    )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load active Logical Model references for Provider {}: {}",
                                    target_id_value, error
                                )))
                            })?
                            .into_iter()
                            .map(|(logical_model_id, target_model_id)| {
                                LogicalModelTargetReference {
                                    logical_model_id,
                                    target_model_id,
                                }
                            })
                            .collect::<Vec<_>>()
                        };
                        if !references.is_empty() {
                            return Err(ProviderDeleteError::LogicalModelReferences {
                                provider_id: target_id_value,
                                references,
                            });
                        }
                        let mut affected_rate_card_ids = if affected_model_ids.is_empty() {
                            Vec::new()
                        } else {
                            diesel_async::RunQueryDsl::load::<i64>(
                                model_rate_card_binding::table
                                    .filter(
                                        model_rate_card_binding::dsl::model_id
                                            .eq_any(&affected_model_ids),
                                    )
                                    .select(model_rate_card_binding::dsl::rate_card_id)
                                    .order(model_rate_card_binding::dsl::rate_card_id.asc()),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load Rate Card bindings for deleted provider {}: {}",
                                    target_id_value, error
                                )))
                            })?
                        };
                        affected_rate_card_ids.dedup();
                        if !affected_model_ids.is_empty() {
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(model_rate_card_binding::table.filter(
                                    model_rate_card_binding::dsl::model_id
                                        .eq_any(&affected_model_ids),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to delete Rate Card bindings for provider {}: {}",
                                    target_id_value, error
                                )))
                            })?;
                        }
                        let query = diesel::update(
                            upstream_source::table.filter(
                                upstream_source::dsl::provider_id
                                    .eq(target_id_value)
                                    .and(upstream_source::dsl::deleted_at.is_null()),
                            ),
                        )
                        .set((
                            upstream_source::dsl::deleted_at.eq(current_time),
                            upstream_source::dsl::is_enabled.eq(false),
                            upstream_source::dsl::is_default.eq(false),
                            upstream_source::dsl::updated_at.eq(current_time),
                        ));
                        diesel_async::RunQueryDsl::execute(query, &mut *conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to delete upstream source for provider {}: {}",
                                    target_id_value, error
                                )))
                            })?;
                        let query = diesel::update(
                            provider_api_key::table.filter(
                                provider_api_key::dsl::provider_id
                                    .eq(target_id_value)
                                    .and(provider_api_key::dsl::deleted_at.is_null()),
                            ),
                        )
                        .set((
                            provider_api_key::dsl::deleted_at.eq(current_time),
                            provider_api_key::dsl::is_enabled.eq(false),
                            provider_api_key::dsl::secret_ciphertext.eq(Option::<Vec<u8>>::None),
                            provider_api_key::dsl::secret_nonce.eq(Option::<Vec<u8>>::None),
                            provider_api_key::dsl::secret_format_version.eq(Option::<i32>::None),
                            provider_api_key::dsl::secret_key_fingerprint
                                .eq(Option::<String>::None),
                            provider_api_key::dsl::secret_hmac.eq(Option::<String>::None),
                            provider_api_key::dsl::updated_at.eq(current_time),
                        ));
                        diesel_async::RunQueryDsl::execute(query, &mut *conn)
                            .await
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to delete provider API keys for provider {}: {}",
                                    target_id_value, error
                                )))
                            })?;
                        let query = upstream_source::table
                            .filter(upstream_source::dsl::provider_id.eq(target_id_value))
                            .select(upstream_source::dsl::id);
                        let source_ids =
                            diesel_async::RunQueryDsl::load::<i64>(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to load provider Sources for {}: {}",
                                        target_id_value, error
                                    )))
                                })?;
                        let variant_ids = if source_ids.is_empty() {
                            Vec::new()
                        } else {
                            let query = request_patch_variant::table
                                .filter(
                                    request_patch_variant::dsl::source_id.eq_any(&source_ids),
                                )
                                .filter(request_patch_variant::dsl::deleted_at.is_null())
                                .select(request_patch_variant::dsl::id);
                            diesel_async::RunQueryDsl::load::<i64>(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to load provider request patch Variants for {}: {}",
                                        target_id_value, error
                                    )))
                                })?
                        };
                        if !variant_ids.is_empty() {
                            let query = diesel::update(
                                request_patch_variant::table.filter(
                                    request_patch_variant::dsl::id.eq_any(&variant_ids),
                                ),
                            )
                            .set((
                                request_patch_variant::dsl::deleted_at.eq(current_time),
                                request_patch_variant::dsl::enabled.eq(false),
                                request_patch_variant::dsl::expose_in_models.eq(false),
                                request_patch_variant::dsl::updated_at.eq(current_time),
                            ));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to delete provider request patch Variants for {}: {}",
                                        target_id_value, error
                                    )))
                                })?;
                            let query = diesel::update(
                                request_patch_rule::table
                                    .filter(
                                        request_patch_rule::dsl::variant_id.eq_any(&variant_ids),
                                    )
                                    .filter(request_patch_rule::dsl::deleted_at.is_null()),
                            )
                            .set(request_patch_rule::dsl::deleted_at.eq(current_time));
                            diesel_async::RunQueryDsl::execute(query, &mut *conn)
                                .await
                                .map_err(|error| {
                                    PersistenceError::DatabaseFatal(Some(format!(
                                        "Failed to delete provider request patch Rules for {}: {}",
                                        target_id_value, error
                                    )))
                                })?;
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

#[cfg(test)]
mod tests;
