use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::config::{CONFIG, CacheBackendType};
use crate::service::app_state::AppStoreError;
use crate::service::cache::CacheBackend;
use crate::service::cache::memory::MemoryCacheBackend;
use crate::service::cache::redis::RedisCacheBackend;
use crate::service::cache::repository::{CacheRepository, DynCacheRepo};
use crate::service::cache::types::{
    CacheApiKey, CacheEntry, CacheLogicalModel, CacheModel, CacheModelsCatalog,
    CachePromotionTimeline, CachePromotionTimelineEntry, CacheProvider, CacheProviderKey,
    CachePublishedVersionRef, CachePublishedVersionSnapshot, CacheRateCardTimeline,
};
use crate::service::redis::{self, RedisPool};
use cyder_database::error::PersistenceError;
use cyder_database::logical_model::{LogicalModelListFilter, LogicalModelRepository};
use cyder_database::logical_public_name::LogicalPublicNameRepository;
use cyder_database::model_source_binding::ModelSourceBindingRepository;
use cyder_database::promotion::PromotionRepository;
use cyder_database::provider::ProviderApiKeyRepository;
use cyder_database::rate_card::RateCardRepository;
use cyder_database::request_patch::RequestPatchVariantRepository;
use cyder_database::runtime::DatabaseRuntime;
use cyder_domain::api_key::ApiKey;
use cyder_domain::logical_model::{
    LogicalPublicNameDiagnostic, LogicalPublicNameEntry, LogicalPublicNameRegistry,
};
use cyder_domain::model::Model;
use cyder_domain::request_patch::CatalogRequestPatchVariant;

use super::keys::CacheKey;
use super::reload::{
    cache_backend_name, increment_failure_counter, summarize_failures, summarize_repo_names,
};

mod entity;
mod reload_runtime;
mod timeline;
mod trust;

type CacheRepo<T> = Arc<dyn DynCacheRepo<T>>;
const CATALOG_CACHE_SCHEMA_PREFIX: &str = "r53:";
const RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES: &[&str] = &["r52:", "r51:", "r315:"];
type ProviderApiKeysInvalidationHook = Arc<
    dyn Fn(i64) -> Pin<Box<dyn Future<Output = Result<(), AppStoreError>> + Send + 'static>>
        + Send
        + Sync,
>;

struct CatalogMemoryCaches {
    api_key: MemoryCacheBackend<CacheApiKey>,
    models_catalog: MemoryCacheBackend<CacheModelsCatalog>,
    provider: MemoryCacheBackend<CacheProvider>,
    model: MemoryCacheBackend<CacheModel>,
    promotion_timeline: MemoryCacheBackend<CachePromotionTimeline>,
    rate_card_timeline: MemoryCacheBackend<CacheRateCardTimeline>,
    published_rate_card_version: MemoryCacheBackend<CachePublishedVersionSnapshot>,
    provider_api_keys: MemoryCacheBackend<Vec<CacheProviderKey>>,
}

impl CatalogMemoryCaches {
    fn cleanup_expired(&self) -> usize {
        [
            self.api_key.cleanup_expired(),
            self.models_catalog.cleanup_expired(),
            self.provider.cleanup_expired(),
            self.model.cleanup_expired(),
            self.promotion_timeline.cleanup_expired(),
            self.rate_card_timeline.cleanup_expired(),
            self.published_rate_card_version.cleanup_expired(),
            self.provider_api_keys.cleanup_expired(),
        ]
        .into_iter()
        .fold(0usize, usize::saturating_add)
    }
}

struct CatalogCacheRepositories {
    api_key: CacheRepo<CacheApiKey>,
    models_catalog: CacheRepo<CacheModelsCatalog>,
    provider: CacheRepo<CacheProvider>,
    model: CacheRepo<CacheModel>,
    promotion_timeline: CacheRepo<CachePromotionTimeline>,
    rate_card_timeline: CacheRepo<CacheRateCardTimeline>,
    published_rate_card_version: CacheRepo<CachePublishedVersionSnapshot>,
    provider_api_keys: CacheRepo<Vec<CacheProviderKey>>,
    memory: Option<CatalogMemoryCaches>,
}

#[derive(Clone)]
enum ProviderApiKeyRuntimeSnapshot {
    Trusted(Arc<Vec<CacheProviderKey>>),
    FailClosed,
}

#[derive(Clone, Debug)]
enum ModelsCatalogRuntimeState {
    Trusted(Arc<CacheModelsCatalog>),
    Mutating,
    Stale {
        committed_resource: Option<ModelsCatalogCommittedResource>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModelsCatalogCommittedResource {
    pub resource_kind: &'static str,
    pub resource_id: i64,
    pub revision: Option<i64>,
}

impl ModelsCatalogCommittedResource {
    pub(crate) const fn new(
        resource_kind: &'static str,
        resource_id: i64,
        revision: Option<i64>,
    ) -> Self {
        Self {
            resource_kind,
            resource_id,
            revision,
        }
    }
}

#[derive(Clone, Debug)]
enum ApiKeyAclRuntimeState {
    Mutating {
        api_key_id: i64,
    },
    Stale {
        api_key_id: i64,
        committed_updated_at: Option<i64>,
    },
}

#[derive(Clone, Debug)]
enum AvailabilityApiKeyCatalogRuntimeState {
    Trusted(Arc<HashMap<i64, Arc<CacheApiKey>>>),
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CatalogSyncStage {
    Invalidate,
    Load,
    Publish,
}

impl CatalogSyncStage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Invalidate => "invalidate",
            Self::Load => "load",
            Self::Publish => "publish",
        }
    }
}

#[derive(Debug, Error)]
#[error("Catalog runtime sync failed during {stage:?}: {source}")]
pub struct CatalogSyncError {
    pub stage: CatalogSyncStage,
    pub committed: bool,
    #[source]
    pub source: AppStoreError,
}

pub(crate) struct ModelsCatalogMutationFence {
    previous_state: ModelsCatalogRuntimeState,
    guard: tokio::sync::OwnedMutexGuard<()>,
}

pub(crate) struct PreparedModelsCatalogCommit {
    snapshot: Option<Arc<CacheModelsCatalog>>,
    committed_resource: ModelsCatalogCommittedResource,
    error: Option<CatalogSyncError>,
}

pub(crate) struct ApiKeyAclMutationFence {
    api_key_id: i64,
    api_key_hash: String,
    previous_state: Option<ApiKeyAclRuntimeState>,
    guard: tokio::sync::OwnedMutexGuard<()>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ApiKeyAclMutationTarget {
    pub api_key_id: i64,
    pub api_key_hash: String,
}

pub(crate) struct ApiKeyAclMutationFenceSet {
    fences: Vec<ApiKeyAclMutationFence>,
}

#[derive(Debug)]
pub(crate) struct ApiKeyAclSyncFailure {
    pub api_key_id: i64,
    pub error: CatalogSyncError,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CatalogCacheBackendStatus {
    pub configured_backend: CacheBackendType,
    pub effective_backend: CacheBackendType,
    pub fallback_reason: Option<String>,
}

impl CatalogCacheBackendStatus {
    pub(crate) fn memory_cache_cleanup_enabled(&self) -> bool {
        self.effective_backend == CacheBackendType::Memory
    }
}

#[derive(Debug, Error)]
pub enum CatalogRateCardResolutionError {
    #[error(transparent)]
    Store(#[from] AppStoreError),
    #[error(transparent)]
    Resolution(#[from] cyder_domain::cost::rate_card::PublishedVersionResolutionError),
    #[error("published Rate Card version {version_id} disappeared from persistence")]
    SnapshotMissing { version_id: i64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CatalogPromotionWinnerScope {
    Provider,
    Model,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogPromotionResolution {
    pub provider_candidate: Option<cyder_domain::cost::promotion::PromotionSnapshot>,
    pub model_candidate: Option<cyder_domain::cost::promotion::PromotionSnapshot>,
    pub winner_scope: Option<CatalogPromotionWinnerScope>,
    pub winner: Option<cyder_domain::cost::promotion::PromotionSnapshot>,
    pub next_change_at: Option<i64>,
}

pub struct CatalogService {
    database: Arc<DatabaseRuntime>,
    api_key_cache: CacheRepo<CacheApiKey>,
    models_catalog_cache: CacheRepo<CacheModelsCatalog>,
    provider_cache: CacheRepo<CacheProvider>,
    model_cache: CacheRepo<CacheModel>,
    promotion_timeline_cache: CacheRepo<CachePromotionTimeline>,
    rate_card_timeline_cache: CacheRepo<CacheRateCardTimeline>,
    published_rate_card_version_cache: CacheRepo<CachePublishedVersionSnapshot>,
    provider_api_keys_cache: CacheRepo<Vec<CacheProviderKey>>,
    memory_caches: Option<CatalogMemoryCaches>,
    backend_status: CatalogCacheBackendStatus,
    negative_cache_ttl: Duration,
    provider_api_keys_invalidation_hook:
        tokio::sync::RwLock<Option<ProviderApiKeysInvalidationHook>>,
    provider_api_key_runtime_snapshots:
        tokio::sync::RwLock<HashMap<i64, ProviderApiKeyRuntimeSnapshot>>,
    provider_api_key_refresh_lock: tokio::sync::Mutex<()>,
    models_catalog_runtime_state: tokio::sync::RwLock<ModelsCatalogRuntimeState>,
    models_catalog_refresh_lock: Arc<tokio::sync::Mutex<()>>,
    lifecycle_acl_coordination_lock: Arc<tokio::sync::Mutex<()>>,
    api_key_acl_runtime_states: tokio::sync::RwLock<HashMap<String, ApiKeyAclRuntimeState>>,
    api_key_acl_refresh_locks: tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    availability_api_key_catalog_runtime_state:
        tokio::sync::RwLock<AvailabilityApiKeyCatalogRuntimeState>,
    #[cfg(test)]
    api_key_acl_fence_order: std::sync::Mutex<Vec<i64>>,
}

impl CatalogService {
    pub async fn new(database: Arc<DatabaseRuntime>, force_memory_cache: bool) -> Self {
        let negative_cache_ttl = CONFIG.cache.catalog_negative_ttl();
        let ttl = Some(CONFIG.cache.catalog_ttl());
        let redis_pool = if force_memory_cache {
            None
        } else {
            redis::get_pool().await
        };
        let configured_backend = CONFIG.cache.catalog_backend();
        let backend_status = select_catalog_cache_backend_status(
            configured_backend.clone(),
            force_memory_cache,
            CONFIG.redis.is_some(),
            redis_pool.is_some(),
        );
        let use_redis = backend_status.effective_backend == CacheBackendType::Redis;

        crate::info_event!(
            "cache.catalog.backend_selected",
            configured_backend = cache_backend_name(backend_status.configured_backend.clone()),
            effective_backend = cache_backend_name(backend_status.effective_backend.clone()),
            backend_degradation_reason = &backend_status.fallback_reason,
        );

        let pool = if use_redis { redis_pool.as_ref() } else { None };

        if let Some(pool) = pool {
            for schema_prefix in RETIRED_CATALOG_CACHE_SCHEMA_PREFIXES {
                if let Err(_error) =
                    Self::clear_retired_catalog_cache_namespace(pool, schema_prefix).await
                {
                    crate::warn_event!(
                        "cache.catalog.retired_namespace_cleanup_failed",
                        schema_prefix = schema_prefix,
                    );
                } else {
                    crate::info_event!(
                        "cache.catalog.retired_namespace_removed",
                        schema_prefix = schema_prefix,
                    );
                }
            }
        }

        let repositories = match pool {
            Some(pool) => CatalogCacheRepositories {
                api_key: Self::create_redis_repo(ttl, pool),
                models_catalog: Self::create_redis_repo(ttl, pool),
                provider: Self::create_redis_repo(ttl, pool),
                model: Self::create_redis_repo(ttl, pool),
                promotion_timeline: Self::create_redis_repo(ttl, pool),
                rate_card_timeline: Self::create_redis_repo(ttl, pool),
                published_rate_card_version: Self::create_redis_repo(ttl, pool),
                provider_api_keys: Self::create_redis_repo(ttl, pool),
                memory: None,
            },
            None => {
                let (api_key, api_key_memory) = Self::create_memory_repo(ttl);
                let (models_catalog, models_catalog_memory) = Self::create_memory_repo(ttl);
                let (provider, provider_memory) = Self::create_memory_repo(ttl);
                let (model, model_memory) = Self::create_memory_repo(ttl);
                let (promotion_timeline, promotion_timeline_memory) = Self::create_memory_repo(ttl);
                let (rate_card_timeline, rate_card_timeline_memory) = Self::create_memory_repo(ttl);
                let (published_rate_card_version, published_rate_card_version_memory) =
                    Self::create_memory_repo(ttl);
                let (provider_api_keys, provider_api_keys_memory) = Self::create_memory_repo(ttl);
                CatalogCacheRepositories {
                    api_key,
                    models_catalog,
                    provider,
                    model,
                    promotion_timeline,
                    rate_card_timeline,
                    published_rate_card_version,
                    provider_api_keys,
                    memory: Some(CatalogMemoryCaches {
                        api_key: api_key_memory,
                        models_catalog: models_catalog_memory,
                        provider: provider_memory,
                        model: model_memory,
                        promotion_timeline: promotion_timeline_memory,
                        rate_card_timeline: rate_card_timeline_memory,
                        published_rate_card_version: published_rate_card_version_memory,
                        provider_api_keys: provider_api_keys_memory,
                    }),
                }
            }
        };

        Self {
            database,
            api_key_cache: repositories.api_key,
            models_catalog_cache: repositories.models_catalog,
            provider_cache: repositories.provider,
            model_cache: repositories.model,
            promotion_timeline_cache: repositories.promotion_timeline,
            rate_card_timeline_cache: repositories.rate_card_timeline,
            published_rate_card_version_cache: repositories.published_rate_card_version,
            provider_api_keys_cache: repositories.provider_api_keys,
            memory_caches: repositories.memory,
            backend_status,
            negative_cache_ttl,
            provider_api_keys_invalidation_hook: tokio::sync::RwLock::new(None),
            provider_api_key_runtime_snapshots: tokio::sync::RwLock::new(HashMap::new()),
            provider_api_key_refresh_lock: tokio::sync::Mutex::new(()),
            models_catalog_runtime_state: tokio::sync::RwLock::new(
                ModelsCatalogRuntimeState::Stale {
                    committed_resource: None,
                },
            ),
            models_catalog_refresh_lock: Arc::new(tokio::sync::Mutex::new(())),
            lifecycle_acl_coordination_lock: Arc::new(tokio::sync::Mutex::new(())),
            api_key_acl_runtime_states: tokio::sync::RwLock::new(HashMap::new()),
            api_key_acl_refresh_locks: tokio::sync::Mutex::new(HashMap::new()),
            availability_api_key_catalog_runtime_state: tokio::sync::RwLock::new(
                AvailabilityApiKeyCatalogRuntimeState::Stale,
            ),
            #[cfg(test)]
            api_key_acl_fence_order: std::sync::Mutex::new(Vec::new()),
        }
    }

    pub fn backend_status(&self) -> CatalogCacheBackendStatus {
        self.backend_status.clone()
    }

    pub(crate) fn memory_cache_cleanup_enabled(&self) -> bool {
        let enabled = self.backend_status.memory_cache_cleanup_enabled();
        debug_assert_eq!(enabled, self.memory_caches.is_some());
        enabled
    }

    pub(crate) fn cleanup_expired_memory_cache_entries(&self) -> usize {
        self.memory_caches
            .as_ref()
            .map_or(0, CatalogMemoryCaches::cleanup_expired)
    }

    pub(crate) fn database(&self) -> Arc<DatabaseRuntime> {
        Arc::clone(&self.database)
    }

    #[cfg(test)]
    pub(crate) fn set_rate_card_timeline_cache_for_test(
        &mut self,
        cache: Arc<dyn DynCacheRepo<CacheRateCardTimeline>>,
    ) {
        self.rate_card_timeline_cache = cache;
    }

    #[cfg(test)]
    pub(crate) fn set_promotion_timeline_cache_for_test(
        &mut self,
        cache: Arc<dyn DynCacheRepo<CachePromotionTimeline>>,
    ) {
        self.promotion_timeline_cache = cache;
    }

    #[cfg(test)]
    pub(crate) fn set_models_catalog_cache_for_test(
        &mut self,
        cache: Arc<dyn DynCacheRepo<CacheModelsCatalog>>,
    ) {
        self.models_catalog_cache = cache;
    }

    #[cfg(test)]
    pub(crate) fn set_api_key_cache_for_test(&mut self, cache: Arc<dyn DynCacheRepo<CacheApiKey>>) {
        self.api_key_cache = cache;
    }

    #[cfg(test)]
    pub(crate) async fn set_published_rate_card_version_for_test(
        &self,
        version_id: i64,
        snapshot: &CachePublishedVersionSnapshot,
    ) {
        self.published_rate_card_version_cache
            .set_positive(
                &CacheKey::PublishedRateCardVersion(version_id).to_compact_string(),
                snapshot,
            )
            .await
            .expect("test published Rate Card cache injection should succeed");
    }

    pub(crate) async fn set_provider_api_keys_invalidation_hook(
        &self,
        hook: ProviderApiKeysInvalidationHook,
    ) {
        *self.provider_api_keys_invalidation_hook.write().await = Some(hook);
    }

    fn create_memory_repo<T>(ttl: Option<Duration>) -> (CacheRepo<T>, MemoryCacheBackend<T>)
    where
        T: Serialize + DeserializeOwned + Send + Sync + Clone + 'static,
    {
        let backend = MemoryCacheBackend::new();
        (
            Arc::new(CacheRepository::new(backend.clone(), ttl)),
            backend,
        )
    }

    fn create_redis_repo<T>(ttl: Option<Duration>, pool: &RedisPool) -> CacheRepo<T>
    where
        T: Serialize
            + DeserializeOwned
            + Send
            + Sync
            + Clone
            + 'static
            + bincode::Encode
            + bincode::Decode<()>,
    {
        let redis_config = CONFIG
            .redis
            .as_ref()
            .expect("Redis config should exist if pool exists");
        let key_prefix = format!(
            "{}{}{}",
            redis_config.key_prefix,
            CONFIG.cache.catalog_redis_key_prefix(),
            CATALOG_CACHE_SCHEMA_PREFIX,
        );
        let backend = RedisCacheBackend::new(pool.clone(), key_prefix);
        Arc::new(CacheRepository::new(backend, ttl))
    }

    async fn clear_retired_catalog_cache_namespace(
        pool: &RedisPool,
        schema_prefix: &str,
    ) -> Result<(), String> {
        let redis_config = CONFIG
            .redis
            .as_ref()
            .ok_or_else(|| "redis config is missing".to_string())?;
        let key_prefix = format!(
            "{}{}{}",
            redis_config.key_prefix,
            CONFIG.cache.catalog_redis_key_prefix(),
            schema_prefix,
        );
        let retired_backend =
            RedisCacheBackend::<CacheModelsCatalog>::new(pool.clone(), key_prefix);
        retired_backend
            .clear()
            .await
            .map_err(|error| error.to_string())
    }

    fn hash_api_key(key: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(key.as_bytes());
        format!("{:x}", hasher.finalize())
    }

    async fn load_cache_api_key(&self, row: ApiKey) -> Result<CacheApiKey, AppStoreError> {
        let acl_rules =
            cyder_database::api_key::ApiKeyRepository::load_acl_rules(&self.database, row.id)
                .await
                .map_err(|err| {
                    AppStoreError::DatabaseError(format!(
                        "failed to load api key ACL rules for {}: {:?}",
                        row.id, err
                    ))
                })?;

        Ok(CacheApiKey::from_db(row, acl_rules))
    }

    async fn load_cache_model(&self, row: Model) -> Result<CacheModel, AppStoreError> {
        let source_bindings =
            ModelSourceBindingRepository::list_visible_by_model_id(&self.database, row.id)
                .await
                .map_err(|error| {
                    AppStoreError::DatabaseError(format!(
                        "failed to load model source bindings: {error:?}"
                    ))
                })?;
        let rate_card_binding =
            RateCardRepository::load_bindings_for_models(&self.database, &[row.id])
                .await
                .map_err(|error| {
                    AppStoreError::DatabaseError(format!(
                        "failed to load model Rate Card binding: {error:?}"
                    ))
                })?
                .remove(&row.id);
        Ok(CacheModel::from_db_with_bindings_and_rate_card(
            row,
            source_bindings,
            rate_card_binding,
        ))
    }
}

fn select_catalog_cache_backend_status(
    configured_backend: CacheBackendType,
    force_memory_cache: bool,
    redis_configured: bool,
    redis_available: bool,
) -> CatalogCacheBackendStatus {
    if force_memory_cache {
        return CatalogCacheBackendStatus {
            configured_backend,
            effective_backend: CacheBackendType::Memory,
            fallback_reason: Some("test_isolation".to_string()),
        };
    }

    match configured_backend {
        CacheBackendType::Memory => CatalogCacheBackendStatus {
            configured_backend,
            effective_backend: CacheBackendType::Memory,
            fallback_reason: None,
        },
        CacheBackendType::Redis if redis_available => CatalogCacheBackendStatus {
            configured_backend,
            effective_backend: CacheBackendType::Redis,
            fallback_reason: None,
        },
        CacheBackendType::Redis if !redis_configured => CatalogCacheBackendStatus {
            configured_backend,
            effective_backend: CacheBackendType::Memory,
            fallback_reason: Some("redis_config_missing".to_string()),
        },
        CacheBackendType::Redis => CatalogCacheBackendStatus {
            configured_backend,
            effective_backend: CacheBackendType::Memory,
            fallback_reason: Some("redis_unavailable".to_string()),
        },
    }
}

#[cfg(test)]
mod tests;
