use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::config::{CONFIG, CacheBackendType};
use crate::controller::BaseError;
use crate::database::api_key::ApiKey;
use crate::database::model::Model;
use crate::database::model_source_binding::list_visible_by_model_id;
use crate::database::promotion::PromotionRepository;
use crate::database::provider::{Provider, ProviderApiKeyRepository};
use crate::database::rate_card::RateCardRepository;
use crate::database::request_patch::RequestPatchVariantRepository;
use crate::database::runtime::DatabaseRuntime;
use crate::service::app_state::AppStoreError;
use crate::service::cache::CacheBackend;
use crate::service::cache::memory::MemoryCacheBackend;
use crate::service::cache::redis::RedisCacheBackend;
use crate::service::cache::repository::{CacheRepository, DynCacheRepo};
use crate::service::cache::types::{
    CacheApiKey, CacheEntry, CacheModel, CacheModelsCatalog, CachePromotionTimeline,
    CachePromotionTimelineEntry, CacheProvider, CacheProviderKey, CachePublishedVersionRef,
    CachePublishedVersionSnapshot, CacheRateCardTimeline, CacheRequestPatchVariant,
};
use crate::service::redis::{self, RedisPool};

use super::keys::CacheKey;
use super::reload::{
    cache_backend_name, increment_failure_counter, summarize_failures, summarize_repo_names,
};

type CacheRepo<T> = Arc<dyn DynCacheRepo<T>>;
const CATALOG_CACHE_SCHEMA_PREFIX: &str = "r315:";
const RETIRED_CATALOG_CACHE_SCHEMA_PREFIX: &str = "r314:";
type ProviderApiKeysInvalidationHook = Arc<
    dyn Fn(i64) -> Pin<Box<dyn Future<Output = Result<(), AppStoreError>> + Send + 'static>>
        + Send
        + Sync,
>;

#[derive(Clone)]
enum ProviderApiKeyRuntimeSnapshot {
    Trusted(Arc<Vec<CacheProviderKey>>),
    FailClosed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CatalogCacheBackendStatus {
    pub configured_backend: CacheBackendType,
    pub effective_backend: CacheBackendType,
    pub fallback_reason: Option<String>,
}

#[derive(Debug, Error)]
pub enum CatalogRateCardResolutionError {
    #[error(transparent)]
    Store(#[from] AppStoreError),
    #[error(transparent)]
    Resolution(#[from] crate::cost::rate_card::PublishedVersionResolutionError),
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
    pub provider_candidate: Option<crate::cost::promotion::PromotionSnapshot>,
    pub model_candidate: Option<crate::cost::promotion::PromotionSnapshot>,
    pub winner_scope: Option<CatalogPromotionWinnerScope>,
    pub winner: Option<crate::cost::promotion::PromotionSnapshot>,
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
    backend_status: CatalogCacheBackendStatus,
    negative_cache_ttl: Duration,
    provider_api_keys_invalidation_hook:
        tokio::sync::RwLock<Option<ProviderApiKeysInvalidationHook>>,
    provider_api_key_runtime_snapshots:
        tokio::sync::RwLock<HashMap<i64, ProviderApiKeyRuntimeSnapshot>>,
    provider_api_key_refresh_lock: tokio::sync::Mutex<()>,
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
            fallback_reason = &backend_status.fallback_reason,
        );

        let pool = if use_redis { redis_pool.as_ref() } else { None };

        if let Some(pool) = pool {
            if let Err(error) = Self::clear_retired_catalog_cache_namespace(pool).await {
                crate::warn_event!(
                    "cache.catalog.retired_namespace_cleanup_failed",
                    schema_prefix = RETIRED_CATALOG_CACHE_SCHEMA_PREFIX,
                    error = &error,
                );
            } else {
                crate::info_event!(
                    "cache.catalog.retired_namespace_removed",
                    schema_prefix = RETIRED_CATALOG_CACHE_SCHEMA_PREFIX,
                );
            }
        }

        Self {
            database,
            api_key_cache: Self::create_repo(ttl, pool),
            models_catalog_cache: Self::create_repo(ttl, pool),
            provider_cache: Self::create_repo(ttl, pool),
            model_cache: Self::create_repo(ttl, pool),
            promotion_timeline_cache: Self::create_repo(ttl, pool),
            rate_card_timeline_cache: Self::create_repo(ttl, pool),
            published_rate_card_version_cache: Self::create_repo(ttl, pool),
            provider_api_keys_cache: Self::create_repo(ttl, pool),
            backend_status,
            negative_cache_ttl,
            provider_api_keys_invalidation_hook: tokio::sync::RwLock::new(None),
            provider_api_key_runtime_snapshots: tokio::sync::RwLock::new(HashMap::new()),
            provider_api_key_refresh_lock: tokio::sync::Mutex::new(()),
        }
    }

    pub fn backend_status(&self) -> CatalogCacheBackendStatus {
        self.backend_status.clone()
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

    fn create_repo<T>(ttl: Option<Duration>, pool: Option<&RedisPool>) -> CacheRepo<T>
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
        if let Some(pool) = pool {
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
        } else {
            Arc::new(CacheRepository::new(MemoryCacheBackend::new(), ttl))
        }
    }

    async fn clear_retired_catalog_cache_namespace(pool: &RedisPool) -> Result<(), String> {
        let redis_config = CONFIG
            .redis
            .as_ref()
            .ok_or_else(|| "redis config is missing".to_string())?;
        let key_prefix = format!(
            "{}{}{}",
            redis_config.key_prefix,
            CONFIG.cache.catalog_redis_key_prefix(),
            RETIRED_CATALOG_CACHE_SCHEMA_PREFIX,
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
        let acl_rules = ApiKey::load_acl_rules(&self.database, row.id)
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
        let source_bindings = list_visible_by_model_id(&self.database, row.id)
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

    pub async fn reload(&self) {
        crate::info_event!("cache.reload_started");
        let mut failure_counts: HashMap<&'static str, usize> = HashMap::new();
        let mut catalog_providers = Vec::new();
        let mut catalog_models = Vec::new();
        let mut catalog_request_patch_variants = Vec::new();
        let mut api_key_count = 0usize;
        let mut provider_count = 0usize;
        let mut model_count = 0usize;
        let mut provider_api_key_count = 0usize;
        let mut provider_api_key_group_count = 0usize;
        let mut request_patch_variant_count = 0usize;

        match ApiKey::list_all_active(&self.database).await {
            Ok(keys) => {
                api_key_count = keys.len();
                let now = chrono::Utc::now().timestamp_millis();
                for key in keys {
                    match self.load_cache_api_key(key).await {
                        Ok(cache_item) if cache_item.is_active_at(now) => {
                            let api_key_cache_key =
                                CacheKey::ApiKeyHash(&cache_item.api_key_hash).to_compact_string();
                            let _ = self
                                .api_key_cache
                                .set_positive(&api_key_cache_key, &cache_item)
                                .await;
                        }
                        Ok(_) => {}
                        Err(_) => {
                            increment_failure_counter(&mut failure_counts, "api_key_snapshot");
                        }
                    }
                }
            }
            Err(_) => {
                increment_failure_counter(&mut failure_counts, "api_key_list");
            }
        }

        let mut provider_id_to_key: HashMap<i64, String> = HashMap::new();
        match Provider::list_all(&self.database).await {
            Ok(providers) => {
                provider_count = providers.len();
                for provider in providers {
                    provider_id_to_key.insert(provider.id, provider.provider_key.clone());
                    let cache_item = CacheProvider::from(provider);
                    catalog_providers.push(cache_item.clone());
                    let _ = self
                        .provider_cache
                        .set_positive(
                            &CacheKey::ProviderById(cache_item.id).to_compact_string(),
                            &cache_item,
                        )
                        .await;
                    let _ = self
                        .provider_cache
                        .set_positive(
                            &CacheKey::ProviderByKey(&cache_item.provider_key).to_compact_string(),
                            &cache_item,
                        )
                        .await;
                }
            }
            Err(_) => {
                increment_failure_counter(&mut failure_counts, "provider_list");
            }
        }

        match Model::list_all(&self.database).await {
            Ok(models) => {
                model_count = models.len();
                for model in models {
                    let Ok(cache_item) = self.load_cache_model(model).await else {
                        increment_failure_counter(
                            &mut failure_counts,
                            "model_source_binding_snapshot",
                        );
                        continue;
                    };
                    catalog_models.push(cache_item.clone());
                    let _ = self
                        .model_cache
                        .set_positive(
                            &CacheKey::ModelById(cache_item.id).to_compact_string(),
                            &cache_item,
                        )
                        .await;
                    if let Some(provider_key) = provider_id_to_key.get(&cache_item.provider_id) {
                        let _ = self
                            .model_cache
                            .set_positive(
                                &CacheKey::ModelByName(provider_key, &cache_item.model_name)
                                    .to_compact_string(),
                                &cache_item,
                            )
                            .await;
                    }
                }
            }
            Err(_) => {
                increment_failure_counter(&mut failure_counts, "model_list");
            }
        }

        let source_ids = catalog_providers
            .iter()
            .flat_map(|provider| provider.upstream_sources.iter().map(|source| source.id))
            .collect::<Vec<_>>();
        let model_ids = catalog_models
            .iter()
            .map(|model| model.id)
            .collect::<Vec<_>>();
        let request_patch_variants = async {
            let source_variants =
                RequestPatchVariantRepository::list_by_source_ids(&self.database, &source_ids)
                    .await?;
            let model_variants =
                RequestPatchVariantRepository::list_by_model_ids(&self.database, &model_ids)
                    .await?;
            Ok::<_, BaseError>(
                source_variants
                    .into_iter()
                    .chain(model_variants)
                    .map(CacheRequestPatchVariant::from)
                    .collect::<Vec<_>>(),
            )
        }
        .await;
        match request_patch_variants {
            Ok(variants) => {
                request_patch_variant_count = variants.len();
                catalog_request_patch_variants = variants;
            }
            Err(_) => {
                increment_failure_counter(&mut failure_counts, "request_patch_variant_list");
            }
        }

        let models_catalog = CacheModelsCatalog {
            providers: catalog_providers.clone(),
            models: catalog_models.clone(),
            request_patch_variants: catalog_request_patch_variants.clone(),
        };
        let _ = self
            .models_catalog_cache
            .set_positive(
                &CacheKey::ModelsCatalog.to_compact_string(),
                &models_catalog,
            )
            .await;

        match ProviderApiKeyRepository::list_all_selections(&self.database).await {
            Ok(keys) => {
                provider_api_key_count = keys.len();
                let mut by_provider: HashMap<i64, Vec<CacheProviderKey>> = HashMap::new();
                for key in keys {
                    by_provider
                        .entry(key.provider_id)
                        .or_default()
                        .push(CacheProviderKey::from(key));
                }
                provider_api_key_group_count = by_provider.len();
                let mut snapshots = provider_id_to_key
                    .keys()
                    .map(|provider_id| {
                        (
                            *provider_id,
                            ProviderApiKeyRuntimeSnapshot::Trusted(Arc::new(Vec::new())),
                        )
                    })
                    .collect::<HashMap<_, _>>();
                for (provider_id, provider_keys) in by_provider {
                    snapshots.insert(
                        provider_id,
                        ProviderApiKeyRuntimeSnapshot::Trusted(Arc::new(provider_keys.clone())),
                    );
                    let _ = self
                        .provider_api_keys_cache
                        .set_positive(
                            &CacheKey::ProviderApiKeys(provider_id).to_compact_string(),
                            &provider_keys,
                        )
                        .await;
                }
                *self.provider_api_key_runtime_snapshots.write().await = snapshots;
            }
            Err(_) => {
                increment_failure_counter(&mut failure_counts, "provider_api_key_list");
                *self.provider_api_key_runtime_snapshots.write().await = provider_id_to_key
                    .keys()
                    .map(|provider_id| (*provider_id, ProviderApiKeyRuntimeSnapshot::FailClosed))
                    .collect();
            }
        }

        let failure_summary = summarize_failures(&failure_counts);
        if failure_counts.is_empty() {
            crate::info_event!(
                "cache.reload_finished",
                status = "success",
                api_key_count = api_key_count,
                provider_count = provider_count,
                model_count = model_count,
                provider_api_key_count = provider_api_key_count,
                provider_api_key_group_count = provider_api_key_group_count,
                request_patch_variant_count = request_patch_variant_count,
                failed_group_count = 0usize,
            );
        } else {
            crate::warn_event!(
                "cache.reload_finished",
                status = "partial_failure",
                api_key_count = api_key_count,
                provider_count = provider_count,
                model_count = model_count,
                provider_api_key_count = provider_api_key_count,
                provider_api_key_group_count = provider_api_key_group_count,
                request_patch_variant_count = request_patch_variant_count,
                failed_group_count = failure_counts.len(),
                failed_groups = failure_summary.as_deref(),
            );
        }
    }

    pub async fn clear_cache(&self) {
        crate::info_event!("cache.clear_started");

        self.provider_api_key_runtime_snapshots
            .write()
            .await
            .clear();

        let mut failed_repos = Vec::new();

        if self.api_key_cache.clear().await.is_err() {
            failed_repos.push("api_key_cache");
        }
        if self.models_catalog_cache.clear().await.is_err() {
            failed_repos.push("models_catalog_cache");
        }
        if self.provider_cache.clear().await.is_err() {
            failed_repos.push("provider_cache");
        }
        if self.model_cache.clear().await.is_err() {
            failed_repos.push("model_cache");
        }
        if self.promotion_timeline_cache.clear().await.is_err() {
            failed_repos.push("promotion_timeline_cache");
        }
        if self.rate_card_timeline_cache.clear().await.is_err() {
            failed_repos.push("rate_card_timeline_cache");
        }
        if self
            .published_rate_card_version_cache
            .clear()
            .await
            .is_err()
        {
            failed_repos.push("published_rate_card_version_cache");
        }
        if self.provider_api_keys_cache.clear().await.is_err() {
            failed_repos.push("provider_api_keys_cache");
        }
        let total_repo_count = 8usize;
        let failed_repo_count = failed_repos.len();
        let failed_repo_summary = summarize_repo_names(&failed_repos);

        if failed_repo_count == 0 {
            crate::info_event!(
                "cache.clear_finished",
                status = "success",
                repo_count = total_repo_count,
                failed_repo_count = failed_repo_count,
            );
        } else if failed_repo_count < total_repo_count {
            crate::warn_event!(
                "cache.clear_finished",
                status = "partial_failure",
                repo_count = total_repo_count,
                failed_repo_count = failed_repo_count,
                failed_repos = failed_repo_summary.as_deref(),
            );
        } else {
            crate::error_event!(
                "cache.clear_finished",
                status = "failed",
                repo_count = total_repo_count,
                failed_repo_count = failed_repo_count,
                failed_repos = failed_repo_summary.as_deref(),
            );
        }
    }

    async fn get_or_load<T, F, Fut>(
        &self,
        cache: &CacheRepo<T>,
        key: &str,
        loader: F,
    ) -> Result<Option<Arc<T>>, AppStoreError>
    where
        T: Serialize + DeserializeOwned + Send + Sync + Clone + 'static,
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<Option<T>, AppStoreError>>,
    {
        if let Some(entry) = cache.get_entry(key).await? {
            return match &*entry {
                CacheEntry::Positive(value) => Ok(Some(value.clone())),
                CacheEntry::Negative => Ok(None),
            };
        }

        match loader().await {
            Ok(Some(item)) => {
                let arc_item = Arc::new(item);
                cache.set_positive(key, &*arc_item).await?;
                Ok(Some(arc_item))
            }
            Ok(None) => {
                cache.set_negative(key, self.negative_cache_ttl).await?;
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    async fn get_or_load_catalog_timeline<T, F, Fut>(
        &self,
        cache: &CacheRepo<T>,
        key: &str,
        cache_name: &'static str,
        loader: F,
    ) -> Result<Option<Arc<T>>, AppStoreError>
    where
        T: Serialize + DeserializeOwned + Send + Sync + Clone + 'static,
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<Option<T>, AppStoreError>>,
    {
        match cache.get_entry(key).await {
            Ok(Some(entry)) => {
                return match &*entry {
                    CacheEntry::Positive(value) => Ok(Some(value.clone())),
                    CacheEntry::Negative => Ok(None),
                };
            }
            Ok(None) => {}
            Err(error) => {
                crate::warn_event!(
                    "cache.catalog.timeline_read_failed",
                    cache = cache_name,
                    error = &error.to_string(),
                );
            }
        }

        let loaded = loader().await?;
        match loaded {
            Some(item) => {
                if let Err(error) = cache.set_positive(key, &item).await {
                    crate::warn_event!(
                        "cache.catalog.timeline_write_failed",
                        cache = cache_name,
                        error = &error.to_string(),
                    );
                }
                Ok(Some(Arc::new(item)))
            }
            None => {
                if let Err(error) = cache.set_negative(key, self.negative_cache_ttl).await {
                    crate::warn_event!(
                        "cache.catalog.timeline_negative_write_failed",
                        cache = cache_name,
                        error = &error.to_string(),
                    );
                }
                Ok(None)
            }
        }
    }

    pub async fn get_rate_card_timeline(
        &self,
        rate_card_id: i64,
    ) -> Result<Option<Arc<CacheRateCardTimeline>>, AppStoreError> {
        let cache_key = CacheKey::RateCardTimeline(rate_card_id).to_compact_string();
        self.get_or_load_catalog_timeline(
            &self.rate_card_timeline_cache,
            &cache_key,
            "timeline",
            || async {
                let Some(aggregate) = RateCardRepository::load(&self.database, rate_card_id)
                    .await
                    .map_err(|error| {
                        AppStoreError::DatabaseError(format!(
                            "failed to load Rate Card {rate_card_id} timeline: {error:?}"
                        ))
                    })?
                else {
                    return Ok(None);
                };
                let mut versions = aggregate
                    .versions
                    .iter()
                    .filter(|version| {
                        version.state == crate::cost::rate_card::VersionState::Published
                    })
                    .map(|version| {
                        Ok(CachePublishedVersionRef {
                            version_id: version.id,
                            version_number: version.version_number.get(),
                            revision: version.revision.get(),
                            effective_from: version.effective_from.ok_or_else(|| {
                                AppStoreError::DatabaseError(format!(
                                    "published Rate Card version {} has no effective time",
                                    version.id
                                ))
                            })?,
                        })
                    })
                    .collect::<Result<Vec<_>, AppStoreError>>()?;
                versions.sort_by_key(|version| (version.effective_from, version.version_id));
                Ok(Some(CacheRateCardTimeline {
                    rate_card_id,
                    state: match aggregate.card.state {
                        crate::cost::rate_card::CardState::Active => "ACTIVE",
                        crate::cost::rate_card::CardState::Archived => "ARCHIVED",
                    }
                    .to_string(),
                    model_kind: aggregate.card.model_kind,
                    currency_code: aggregate.card.currency.as_str().to_string(),
                    versions,
                }))
            },
        )
        .await
    }

    pub async fn get_promotion_timeline(
        &self,
        target: crate::cost::promotion::PromotionTarget,
    ) -> Result<Option<Arc<CachePromotionTimeline>>, AppStoreError> {
        let (scope, target_id) = match target {
            crate::cost::promotion::PromotionTarget::Provider { provider_id } => {
                ("PROVIDER", provider_id)
            }
            crate::cost::promotion::PromotionTarget::Model { model_id } => ("MODEL", model_id),
        };
        let cache_key = CacheKey::PromotionTimeline(scope, target_id).to_compact_string();
        self.get_or_load_catalog_timeline(
            &self.promotion_timeline_cache,
            &cache_key,
            "promotion_timeline",
            || async {
                let rows = PromotionRepository::load_timeline(&self.database, target)
                    .await
                    .map_err(|error| {
                        AppStoreError::DatabaseError(format!(
                            "failed to load {scope} Promotion timeline for {target_id}: {error}"
                        ))
                    })?;
                if rows.is_empty() {
                    return Ok(None);
                }
                Ok(Some(CachePromotionTimeline {
                    scope: scope.to_string(),
                    target_id,
                    entries: rows
                        .into_iter()
                        .map(|row| CachePromotionTimelineEntry {
                            promotion_id: row.id,
                            revision: row.revision,
                            multiplier_ppm: row.multiplier.ppm(),
                            starts_at: row.starts_at,
                            ends_at: row.ends_at,
                        })
                        .collect(),
                }))
            },
        )
        .await
    }

    pub async fn resolve_effective_promotion(
        &self,
        provider_id: i64,
        model_id: i64,
        pricing_at: i64,
    ) -> Result<CatalogPromotionResolution, AppStoreError> {
        let provider_target = crate::cost::promotion::PromotionTarget::provider(provider_id)
            .map_err(|error| AppStoreError::DatabaseError(error.to_string()))?;
        let model_target = crate::cost::promotion::PromotionTarget::model(model_id)
            .map_err(|error| AppStoreError::DatabaseError(error.to_string()))?;
        let (provider_timeline, model_timeline) = tokio::try_join!(
            self.get_promotion_timeline(provider_target),
            self.get_promotion_timeline(model_target),
        )?;
        let provider_candidate = provider_timeline
            .as_ref()
            .map(|timeline| timeline.resolve(pricing_at))
            .transpose()
            .map_err(AppStoreError::DatabaseError)?
            .flatten()
            .map(|entry| entry.try_into_snapshot(provider_target))
            .transpose()
            .map_err(AppStoreError::DatabaseError)?;
        let model_candidate = model_timeline
            .as_ref()
            .map(|timeline| timeline.resolve(pricing_at))
            .transpose()
            .map_err(AppStoreError::DatabaseError)?
            .flatten()
            .map(|entry| entry.try_into_snapshot(model_target))
            .transpose()
            .map_err(AppStoreError::DatabaseError)?;
        let (winner_scope, winner) = if let Some(candidate) = model_candidate.clone() {
            (Some(CatalogPromotionWinnerScope::Model), Some(candidate))
        } else if let Some(candidate) = provider_candidate.clone() {
            (Some(CatalogPromotionWinnerScope::Provider), Some(candidate))
        } else {
            (None, None)
        };
        let next_change_at = provider_timeline
            .as_ref()
            .and_then(|timeline| timeline.next_change_after(pricing_at))
            .into_iter()
            .chain(
                model_timeline
                    .as_ref()
                    .and_then(|timeline| timeline.next_change_after(pricing_at)),
            )
            .min();
        Ok(CatalogPromotionResolution {
            provider_candidate,
            model_candidate,
            winner_scope,
            winner,
            next_change_at,
        })
    }

    pub async fn invalidate_promotion_timeline(
        &self,
        target: crate::cost::promotion::PromotionTarget,
    ) -> Result<(), AppStoreError> {
        let (scope, target_id) = match target {
            crate::cost::promotion::PromotionTarget::Provider { provider_id } => {
                ("PROVIDER", provider_id)
            }
            crate::cost::promotion::PromotionTarget::Model { model_id } => ("MODEL", model_id),
        };
        self.promotion_timeline_cache
            .delete(&CacheKey::PromotionTimeline(scope, target_id).to_compact_string())
            .await?;
        Ok(())
    }

    pub async fn get_published_rate_card_version(
        &self,
        version_id: i64,
    ) -> Result<Option<Arc<CachePublishedVersionSnapshot>>, AppStoreError> {
        let cache_key = CacheKey::PublishedRateCardVersion(version_id).to_compact_string();
        self.get_or_load_catalog_timeline(
            &self.published_rate_card_version_cache,
            &cache_key,
            "published_version",
            || async {
                RateCardRepository::load_published_snapshot(&self.database, version_id)
                    .await
                    .map(|snapshot| {
                        snapshot
                            .as_ref()
                            .map(CachePublishedVersionSnapshot::from_domain)
                    })
                    .map_err(|error| {
                        AppStoreError::DatabaseError(format!(
                            "failed to load published Rate Card version {version_id}: {error:?}"
                        ))
                    })
            },
        )
        .await
    }

    pub async fn resolve_published_rate_card_version(
        &self,
        rate_card_id: i64,
        pricing_at: i64,
    ) -> Result<Arc<CachePublishedVersionSnapshot>, CatalogRateCardResolutionError> {
        let timeline = self.get_rate_card_timeline(rate_card_id).await?;
        let selected = match timeline {
            Some(timeline) => timeline.resolve(pricing_at)?,
            None => {
                return Err(
                    crate::cost::rate_card::PublishedVersionResolutionError::NoEffectiveVersion {
                        rate_card_id,
                        pricing_at,
                    }
                    .into(),
                );
            }
        };
        self.get_published_rate_card_version(selected.version_id)
            .await?
            .ok_or(CatalogRateCardResolutionError::SnapshotMissing {
                version_id: selected.version_id,
            })
    }

    pub async fn invalidate_rate_card_timeline(
        &self,
        rate_card_id: i64,
    ) -> Result<(), AppStoreError> {
        self.rate_card_timeline_cache
            .delete(&CacheKey::RateCardTimeline(rate_card_id).to_compact_string())
            .await?;
        Ok(())
    }

    pub async fn invalidate_published_rate_card_version(
        &self,
        version_id: i64,
    ) -> Result<(), AppStoreError> {
        self.published_rate_card_version_cache
            .delete(&CacheKey::PublishedRateCardVersion(version_id).to_compact_string())
            .await?;
        Ok(())
    }

    pub async fn invalidate_rate_card_version_change(
        &self,
        rate_card_id: i64,
        version_id: i64,
    ) -> Result<(), AppStoreError> {
        self.invalidate_rate_card_timeline(rate_card_id).await?;
        self.invalidate_published_rate_card_version(version_id)
            .await
    }

    pub async fn get_api_key(&self, key: &str) -> Result<Option<Arc<CacheApiKey>>, AppStoreError> {
        let hashed_key = Self::hash_api_key(key);
        let cache_key = CacheKey::ApiKeyHash(&hashed_key).to_compact_string();
        let now = chrono::Utc::now().timestamp_millis();

        let result = self
            .get_or_load(&self.api_key_cache, &cache_key, || async {
                match ApiKey::get_active_by_hash(&self.database, &hashed_key).await {
                    Ok(db_key) => Ok(Some(self.load_cache_api_key(db_key).await?)),
                    Err(BaseError::NotFound(_)) => Ok(None),
                    Err(err) => Err(AppStoreError::DatabaseError(format!(
                        "failed to load api key by hash: {:?}",
                        err
                    ))),
                }
            })
            .await?;

        if let Some(api_key) = result {
            if api_key.is_active_at(now) {
                return Ok(Some(api_key));
            }

            self.api_key_cache.delete(&cache_key).await?;
            return Ok(None);
        }

        Ok(None)
    }

    pub async fn get_api_key_by_hash(
        &self,
        api_key_hash: &str,
    ) -> Result<Option<Arc<CacheApiKey>>, AppStoreError> {
        let cache_key = CacheKey::ApiKeyHash(api_key_hash).to_compact_string();
        let now = chrono::Utc::now().timestamp_millis();

        let result = self
            .get_or_load(&self.api_key_cache, &cache_key, || async {
                match ApiKey::get_active_by_hash(&self.database, api_key_hash).await {
                    Ok(db_key) => Ok(Some(self.load_cache_api_key(db_key).await?)),
                    Err(BaseError::NotFound(_)) => Ok(None),
                    Err(err) => Err(AppStoreError::DatabaseError(format!(
                        "failed to load api key by hash: {:?}",
                        err
                    ))),
                }
            })
            .await?;

        if let Some(api_key) = result {
            if api_key.is_active_at(now) {
                return Ok(Some(api_key));
            }

            self.api_key_cache.delete(&cache_key).await?;
            return Ok(None);
        }

        Ok(None)
    }

    pub async fn invalidate_api_key_hash(&self, api_key_hash: &str) -> Result<(), AppStoreError> {
        let cache_key_to_find = CacheKey::ApiKeyHash(api_key_hash).to_compact_string();
        self.api_key_cache.delete(&cache_key_to_find).await?;
        Ok(())
    }

    pub async fn invalidate_api_key_id(&self, id: i64) -> Result<(), AppStoreError> {
        match ApiKey::get_by_id(&self.database, id).await {
            Ok(row) => self.invalidate_api_key_hash(&row.api_key_hash).await?,
            Err(BaseError::NotFound(_)) => {}
            Err(error) => {
                return Err(AppStoreError::DatabaseError(format!(
                    "failed to load api key {id} for cache invalidation: {error:?}"
                )));
            }
        }

        Ok(())
    }

    pub async fn invalidate_api_key(&self, key: &str) -> Result<(), AppStoreError> {
        self.invalidate_api_key_hash(&Self::hash_api_key(key)).await
    }

    pub async fn get_models_catalog(&self) -> Result<Arc<CacheModelsCatalog>, AppStoreError> {
        let cache_key = CacheKey::ModelsCatalog.to_compact_string();

        let catalog = self
            .get_or_load(&self.models_catalog_cache, &cache_key, || async {
                Ok(Some(self.load_models_catalog().await?))
            })
            .await?;

        Ok(catalog.expect("models catalog loader always returns a value"))
    }

    pub async fn invalidate_models_catalog(&self) -> Result<(), AppStoreError> {
        let cache_key = CacheKey::ModelsCatalog.to_compact_string();
        Ok(self.models_catalog_cache.delete(&cache_key).await?)
    }

    pub async fn get_provider_by_id(
        &self,
        id: i64,
    ) -> Result<Option<Arc<CacheProvider>>, AppStoreError> {
        let cache_key = CacheKey::ProviderById(id).to_compact_string();

        self.get_or_load(&self.provider_cache, &cache_key, || async {
            match Provider::get_by_id(&self.database, id).await {
                Ok(db_provider) => {
                    let cache_item = CacheProvider::from(db_provider.clone());
                    self.provider_cache
                        .set_positive(
                            &CacheKey::ProviderByKey(&db_provider.provider_key).to_compact_string(),
                            &cache_item,
                        )
                        .await?;
                    Ok(Some(cache_item))
                }
                Err(BaseError::ParamInvalid(_)) => Ok(None),
                Err(error) => Err(AppStoreError::DatabaseError(format!(
                    "failed to load provider aggregate {id}: {error:?}"
                ))),
            }
        })
        .await
    }

    pub async fn invalidate_provider_by_id(&self, id: i64) -> Result<(), AppStoreError> {
        let cache_key = CacheKey::ProviderById(id).to_compact_string();
        if let Some(provider) = self.get_provider_by_id(id).await? {
            let _ = self
                .invalidate_provider_by_key(&provider.provider_key)
                .await;
        }
        Ok(self.provider_cache.delete(&cache_key).await?)
    }

    pub async fn get_provider_by_key(
        &self,
        key: &str,
    ) -> Result<Option<Arc<CacheProvider>>, AppStoreError> {
        let cache_key = CacheKey::ProviderByKey(key).to_compact_string();

        self.get_or_load(&self.provider_cache, &cache_key, || async {
            match Provider::get_by_key(&self.database, key).await {
                Ok(Some(db_provider)) => {
                    let cache_item = CacheProvider::from(db_provider.clone());
                    self.provider_cache
                        .set_positive(
                            &CacheKey::ProviderById(db_provider.id).to_compact_string(),
                            &cache_item,
                        )
                        .await?;
                    Ok(Some(cache_item))
                }
                Ok(None) => Ok(None),
                Err(error) => Err(AppStoreError::DatabaseError(format!(
                    "failed to load provider aggregate by key {key}: {error:?}"
                ))),
            }
        })
        .await
    }

    pub async fn invalidate_provider_by_key(&self, key: &str) -> Result<(), AppStoreError> {
        let cache_key = CacheKey::ProviderByKey(key).to_compact_string();
        Ok(self.provider_cache.delete(&cache_key).await?)
    }

    pub async fn invalidate_provider(
        &self,
        id: i64,
        key: Option<&str>,
    ) -> Result<(), AppStoreError> {
        self.invalidate_models_catalog().await?;
        if let Some(k) = key {
            let _ = self.invalidate_provider_by_key(k).await;
        } else if let Some(p) = self.get_provider_by_id(id).await? {
            let _ = self.invalidate_provider_by_key(&p.provider_key).await;
        }
        self.invalidate_provider_by_id(id).await
    }

    pub async fn get_model_by_name(
        &self,
        provider_key: &str,
        model_name: &str,
    ) -> Result<Option<Arc<CacheModel>>, AppStoreError> {
        let cache_key = CacheKey::ModelByName(provider_key, model_name).to_compact_string();

        self.get_or_load(&self.model_cache, &cache_key, || async {
            if let Some(provider) = self.get_provider_by_key(provider_key).await? {
                match Model::get_by_name_and_provider_id(&self.database, model_name, provider.id)
                    .await
                {
                    Ok(Some(db_model)) => {
                        let model_id = db_model.id;
                        let cache_item = self.load_cache_model(db_model).await?;
                        self.model_cache
                            .set_positive(
                                &CacheKey::ModelById(model_id).to_compact_string(),
                                &cache_item,
                            )
                            .await?;
                        return Ok(Some(cache_item));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        return Err(AppStoreError::DatabaseError(format!(
                            "failed to load model {model_name} for provider {}: {error:?}",
                            provider.id
                        )));
                    }
                }
            }
            Ok(None)
        })
        .await
    }

    pub async fn get_model_by_id(&self, id: i64) -> Result<Option<Arc<CacheModel>>, AppStoreError> {
        let cache_key = CacheKey::ModelById(id).to_compact_string();

        self.get_or_load(&self.model_cache, &cache_key, || async {
            match Model::get_by_id(&self.database, id).await {
                Ok(db_model) => {
                    let provider_id = db_model.provider_id;
                    let model_name = db_model.model_name.clone();
                    let cache_item = self.load_cache_model(db_model).await?;
                    if let Some(provider) = self.get_provider_by_id(provider_id).await? {
                        self.model_cache
                            .set_positive(
                                &CacheKey::ModelByName(&provider.provider_key, &model_name)
                                    .to_compact_string(),
                                &cache_item,
                            )
                            .await?;
                    }
                    Ok(Some(cache_item))
                }
                Err(BaseError::ParamInvalid(_)) => Ok(None),
                Err(error) => Err(AppStoreError::DatabaseError(format!(
                    "failed to load model {id}: {error:?}"
                ))),
            }
        })
        .await
    }

    pub async fn invalidate_model_by_name(
        &self,
        provider_key: &str,
        model_name: &str,
    ) -> Result<(), AppStoreError> {
        let cache_key = CacheKey::ModelByName(provider_key, model_name).to_compact_string();
        Ok(self.model_cache.delete(&cache_key).await?)
    }

    pub async fn invalidate_model(&self, id: i64, name: Option<&str>) -> Result<(), AppStoreError> {
        self.invalidate_models_catalog().await?;
        if let Some(n) = name {
            let parts: Vec<&str> = n.splitn(2, '/').collect();
            if parts.len() == 2 {
                let _ = self.invalidate_model_by_name(parts[0], parts[1]).await;
            }
        } else if let Some(m) = self.get_model_by_id(id).await? {
            if let Some(p) = self.get_provider_by_id(m.provider_id).await? {
                let _ = self
                    .invalidate_model_by_name(&p.provider_key, &m.model_name)
                    .await;
            }
        }
        Ok(self
            .model_cache
            .delete(&CacheKey::ModelById(id).to_compact_string())
            .await?)
    }

    pub async fn get_provider_api_keys(
        &self,
        provider_id: i64,
    ) -> Result<Arc<Vec<CacheProviderKey>>, AppStoreError> {
        if let Some(snapshot) = self
            .provider_api_key_runtime_snapshots
            .read()
            .await
            .get(&provider_id)
            .cloned()
        {
            return Self::resolve_provider_key_snapshot(provider_id, snapshot);
        }

        let _refresh_guard = self.provider_api_key_refresh_lock.lock().await;
        if let Some(snapshot) = self
            .provider_api_key_runtime_snapshots
            .read()
            .await
            .get(&provider_id)
            .cloned()
        {
            return Self::resolve_provider_key_snapshot(provider_id, snapshot);
        }
        self.provider_api_key_runtime_snapshots
            .write()
            .await
            .insert(provider_id, ProviderApiKeyRuntimeSnapshot::FailClosed);
        let snapshot = Arc::new(self.load_provider_api_key_snapshot(provider_id).await?);
        self.provider_api_key_runtime_snapshots
            .write()
            .await
            .insert(
                provider_id,
                ProviderApiKeyRuntimeSnapshot::Trusted(Arc::clone(&snapshot)),
            );
        self.publish_provider_api_key_snapshot_best_effort(provider_id, snapshot.as_ref())
            .await;
        Ok(snapshot)
    }

    fn resolve_provider_key_snapshot(
        provider_id: i64,
        snapshot: ProviderApiKeyRuntimeSnapshot,
    ) -> Result<Arc<Vec<CacheProviderKey>>, AppStoreError> {
        match snapshot {
            ProviderApiKeyRuntimeSnapshot::Trusted(keys) => Ok(keys),
            ProviderApiKeyRuntimeSnapshot::FailClosed => Err(AppStoreError::CacheError(format!(
                "provider credential snapshot is fail-closed for provider {provider_id}"
            ))),
        }
    }

    async fn load_provider_api_key_snapshot(
        &self,
        provider_id: i64,
    ) -> Result<Vec<CacheProviderKey>, AppStoreError> {
        ProviderApiKeyRepository::list_selections_by_provider_id(&self.database, provider_id)
            .await
            .map(|rows| rows.into_iter().map(CacheProviderKey::from).collect())
            .map_err(|_| {
                AppStoreError::DatabaseError(format!(
                    "failed to load provider credential snapshot for provider {provider_id}"
                ))
            })
    }

    async fn publish_provider_api_key_snapshot_best_effort(
        &self,
        provider_id: i64,
        snapshot: &Vec<CacheProviderKey>,
    ) {
        let cache_key = CacheKey::ProviderApiKeys(provider_id).to_compact_string();
        if let Err(error) = self.provider_api_keys_cache.delete(&cache_key).await {
            crate::warn_event!(
                "provider_credential.remote_cache_delete_failed",
                provider_id = provider_id,
                error = &error.to_string(),
            );
        }
        if let Err(error) = self
            .provider_api_keys_cache
            .set_positive(&cache_key, snapshot)
            .await
        {
            crate::warn_event!(
                "provider_credential.remote_cache_write_failed",
                provider_id = provider_id,
                error = &error.to_string(),
            );
        }
    }

    async fn run_provider_api_keys_invalidation_hook(
        &self,
        provider_id: i64,
    ) -> Result<(), AppStoreError> {
        let hook = self
            .provider_api_keys_invalidation_hook
            .read()
            .await
            .clone();
        if let Some(hook) = hook {
            (hook)(provider_id).await?;
        }
        Ok(())
    }

    pub async fn invalidate_provider_api_keys(
        &self,
        provider_id: i64,
    ) -> Result<(), AppStoreError> {
        let _refresh_guard = self.provider_api_key_refresh_lock.lock().await;
        self.provider_api_key_runtime_snapshots
            .write()
            .await
            .insert(provider_id, ProviderApiKeyRuntimeSnapshot::FailClosed);
        let snapshot = Arc::new(self.load_provider_api_key_snapshot(provider_id).await?);
        if let Err(error) = self
            .run_provider_api_keys_invalidation_hook(provider_id)
            .await
        {
            return Err(error);
        }
        self.provider_api_key_runtime_snapshots
            .write()
            .await
            .insert(
                provider_id,
                ProviderApiKeyRuntimeSnapshot::Trusted(Arc::clone(&snapshot)),
            );
        self.publish_provider_api_key_snapshot_best_effort(provider_id, snapshot.as_ref())
            .await;
        Ok(())
    }

    pub async fn get_request_patch_variants(
        &self,
    ) -> Result<Arc<Vec<CacheRequestPatchVariant>>, AppStoreError> {
        Ok(Arc::new(
            self.get_models_catalog()
                .await?
                .request_patch_variants
                .clone(),
        ))
    }

    pub async fn invalidate_request_patch_source(
        &self,
        _source_id: i64,
    ) -> Result<(), AppStoreError> {
        self.invalidate_models_catalog().await
    }

    pub async fn invalidate_request_patch_model(
        &self,
        _model_id: i64,
    ) -> Result<(), AppStoreError> {
        self.invalidate_models_catalog().await
    }

    async fn load_models_catalog(&self) -> Result<CacheModelsCatalog, AppStoreError> {
        let providers: Vec<CacheProvider> = Provider::list_all(&self.database)
            .await
            .map_err(|e| AppStoreError::DatabaseError(format!("failed to list providers: {e:?}")))?
            .into_iter()
            .map(CacheProvider::from)
            .collect();
        let model_rows = Model::list_all(&self.database)
            .await
            .map_err(|e| AppStoreError::DatabaseError(format!("failed to list models: {e:?}")))?;
        let mut models = Vec::with_capacity(model_rows.len());
        for model in model_rows {
            models.push(self.load_cache_model(model).await?);
        }
        let source_ids = providers
            .iter()
            .flat_map(|provider| provider.upstream_sources.iter().map(|source| source.id))
            .collect::<Vec<_>>();
        let model_ids = models.iter().map(|model| model.id).collect::<Vec<_>>();
        let source_variants =
            RequestPatchVariantRepository::list_by_source_ids(&self.database, &source_ids)
                .await
                .map_err(|e| {
                    AppStoreError::DatabaseError(format!(
                        "failed to list request patch Variants: {e:?}"
                    ))
                })?;
        let model_variants =
            RequestPatchVariantRepository::list_by_model_ids(&self.database, &model_ids)
                .await
                .map_err(|e| {
                    AppStoreError::DatabaseError(format!(
                        "failed to list request patch Variants: {e:?}"
                    ))
                })?;
        let request_patch_variants = source_variants
            .into_iter()
            .chain(model_variants)
            .map(CacheRequestPatchVariant::from)
            .collect();

        Ok(CacheModelsCatalog {
            providers,
            models,
            request_patch_variants,
        })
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
mod tests {
    use super::{
        CATALOG_CACHE_SCHEMA_PREFIX, CatalogService, RETIRED_CATALOG_CACHE_SCHEMA_PREFIX,
        select_catalog_cache_backend_status,
    };
    use crate::config::{CacheBackendType, DatabaseIoConfig};
    use crate::database::TestDatabase;
    use crate::database::model::Model;
    use crate::database::provider::{NewProvider, Provider, ProviderAggregate};
    use crate::database::request_patch::{
        RequestPatchRuleInput, RequestPatchVariantInput, RequestPatchVariantRepository,
    };
    use crate::database::upstream_source::NewUpstreamSource;
    use crate::schema::enum_def::{
        Action, ProviderApiKeyMode, RequestPatchOperation, RequestPatchPlacement,
        UpstreamProfileType,
    };
    use crate::service::cache::repository::FailingCacheRepository;
    use crate::service::cache::types::{
        CacheApiKey, CacheEntry, CacheModel, CacheModelRateCardBinding, CacheModelSourceBinding,
        CacheModelsCatalog, CachePromotionTimeline, CachePromotionTimelineEntry,
        CachePublishedVersionSnapshot, CacheRateCardTimeline,
    };
    use crate::service::catalog::keys::CacheKey;
    use chrono::Utc;
    use std::{sync::Arc, time::Duration};

    async fn seed_rate_card_cache_fixture(
        database: &TestDatabase,
        card_id: i64,
        version_1_id: i64,
        version_2_id: i64,
    ) {
        database
            .execute_sqlite_batch(format!(
                "INSERT INTO rate_card (
                    id, name, name_key, description, model_kind, currency_code,
                    state, revision, created_at, updated_at
                 ) VALUES (
                    {card_id}, 'Cache {card_id}', 'cache {card_id}', NULL, 'CHAT', 'USD',
                    'ACTIVE', 0, 1, 1
                 );
                 INSERT INTO rate_card_version (
                    id, rate_card_id, version_number, state, revision, effective_from,
                    created_at, updated_at
                 ) VALUES
                    ({version_1_id}, {card_id}, 1, 'PUBLISHED', 1, 100, 1, 1),
                    ({version_2_id}, {card_id}, 2, 'PUBLISHED', 1, 200, 1, 1),
                    ({}, {card_id}, 3, 'CANCELLED', 2, 300, 1, 1);
                 INSERT INTO rate_card_price_band (
                    id, version_id, min_total_input_tokens, created_at, updated_at
                 ) VALUES
                    ({}, {version_1_id}, 0, 1, 1),
                    ({}, {version_2_id}, 0, 1, 1),
                    ({}, {}, 0, 1, 1);
                 INSERT INTO rate_card_price_item (
                    id, price_band_id, meter, amount_picos, pricing_quantity,
                    charge_trigger, created_at, updated_at
                 ) VALUES
                    ({}, {}, 'token.uncached_input', 10, 1000, NULL, 1, 1),
                    ({}, {}, 'token.uncached_input', 20, 1000, NULL, 1, 1),
                    ({}, {}, 'token.uncached_input', 30, 1000, NULL, 1, 1);",
                version_2_id + 1,
                version_1_id * 10,
                version_2_id * 10,
                (version_2_id + 1) * 10,
                version_2_id + 1,
                version_1_id * 100,
                version_1_id * 10,
                version_2_id * 100,
                version_2_id * 10,
                (version_2_id + 1) * 100,
                (version_2_id + 1) * 10,
            ))
            .await
            .expect("Rate Card cache fixture should be inserted");
    }

    fn cache_api_key() -> CacheApiKey {
        CacheApiKey {
            id: 42,
            api_key_hash: "hash".to_string(),
            key_prefix: "cyder-prefix".to_string(),
            key_last4: "1234".to_string(),
            name: "runtime".to_string(),
            description: None,
            default_action: Action::Allow,
            is_enabled: true,
            expires_at: None,
            rate_limit_rpm: Some(2),
            max_concurrent_requests: Some(2),
            quota_daily_requests: Some(3),
            quota_daily_tokens: Some(100),
            quota_monthly_tokens: Some(200),
            acl_rules: vec![],
        }
    }

    async fn seed_provider(
        database: &crate::database::runtime::DatabaseRuntime,
        id: i64,
        provider_key: &str,
    ) -> ProviderAggregate {
        Provider::create(
            database,
            &NewProvider {
                id,
                provider_key: provider_key.to_string(),
                name: provider_key.to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: id + 10_000,
                provider_id: id,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://api.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .expect("provider seed should succeed")
    }

    async fn seed_model(
        database: &crate::database::runtime::DatabaseRuntime,
        provider_id: i64,
        model_name: &str,
    ) -> CacheModel {
        let model = Model::create(
            database,
            provider_id,
            model_name,
            None,
            crate::schema::enum_def::ModelKind::Chat,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .expect("model seed should succeed");
        let bindings =
            crate::database::model_source_binding::list_visible_by_model_id(database, model.id)
                .await
                .expect("model source snapshot should load");
        CacheModel::from_db_with_bindings(model, bindings)
    }

    #[test]
    fn catalog_cache_backend_status_uses_memory_when_memory_is_configured() {
        let status =
            select_catalog_cache_backend_status(CacheBackendType::Memory, false, true, true);

        assert_eq!(status.configured_backend, CacheBackendType::Memory);
        assert_eq!(status.effective_backend, CacheBackendType::Memory);
        assert!(status.fallback_reason.is_none());
    }

    #[test]
    fn catalog_cache_backend_status_exposes_missing_redis_config_fallback() {
        let status =
            select_catalog_cache_backend_status(CacheBackendType::Redis, false, false, false);

        assert_eq!(status.configured_backend, CacheBackendType::Redis);
        assert_eq!(status.effective_backend, CacheBackendType::Memory);
        assert_eq!(
            status.fallback_reason.as_deref(),
            Some("redis_config_missing")
        );
    }

    #[test]
    fn catalog_cache_backend_status_exposes_unavailable_redis_fallback() {
        let status =
            select_catalog_cache_backend_status(CacheBackendType::Redis, false, true, false);

        assert_eq!(status.configured_backend, CacheBackendType::Redis);
        assert_eq!(status.effective_backend, CacheBackendType::Memory);
        assert_eq!(status.fallback_reason.as_deref(), Some("redis_unavailable"));
    }

    #[test]
    fn catalog_cache_backend_status_uses_redis_when_configured_and_available() {
        let status =
            select_catalog_cache_backend_status(CacheBackendType::Redis, false, true, true);

        assert_eq!(status.configured_backend, CacheBackendType::Redis);
        assert_eq!(status.effective_backend, CacheBackendType::Redis);
        assert!(status.fallback_reason.is_none());
    }

    #[test]
    fn catalog_cache_backend_status_exposes_test_isolation() {
        let status = select_catalog_cache_backend_status(CacheBackendType::Redis, true, true, true);

        assert_eq!(status.configured_backend, CacheBackendType::Redis);
        assert_eq!(status.effective_backend, CacheBackendType::Memory);
        assert_eq!(status.fallback_reason.as_deref(), Some("test_isolation"));
    }

    #[test]
    fn catalog_cache_schema_uses_r315_and_retires_r314() {
        assert_eq!(CATALOG_CACHE_SCHEMA_PREFIX, "r315:");
        assert_eq!(RETIRED_CATALOG_CACHE_SCHEMA_PREFIX, "r314:");
        assert_ne!(
            CATALOG_CACHE_SCHEMA_PREFIX,
            RETIRED_CATALOG_CACHE_SCHEMA_PREFIX
        );
    }

    #[tokio::test]
    async fn promotion_cache_memory_resolves_override_negative_and_invalidation() {
        let database = TestDatabase::new_sqlite_default("promotion-cache-memory.sqlite").await;
        let runtime = database.runtime();
        let provider = seed_provider(&runtime, 70_001, "promotion-cache-provider").await;
        let model = seed_model(&runtime, provider.id, "promotion-cache-model").await;
        database
            .execute_sqlite_batch(format!(
                "INSERT INTO promotion (
                    id, name, description, scope, provider_id, model_id,
                    multiplier_ppm, starts_at, ends_at, revision,
                    cancelled_at, terminated_at, created_at, updated_at
                 ) VALUES
                    (70101, 'Provider candidate', NULL, 'PROVIDER', {}, NULL,
                     900000, 100, 500, 0, NULL, NULL, 1, 1),
                    (70102, 'Model candidate', NULL, 'MODEL', NULL, {},
                     800000, 200, 400, 0, NULL, NULL, 1, 1);",
                provider.id, model.id
            ))
            .await
            .unwrap();
        let mut catalog = CatalogService::new(Arc::clone(&runtime), true).await;

        let provider_only = catalog
            .resolve_effective_promotion(provider.id, model.id, 150)
            .await
            .unwrap();
        assert_eq!(
            provider_only.winner_scope,
            Some(super::CatalogPromotionWinnerScope::Provider)
        );
        assert_eq!(provider_only.next_change_at, Some(200));
        assert_eq!(provider_only.winner.unwrap().id(), 70_101);

        let overridden = catalog
            .resolve_effective_promotion(provider.id, model.id, 250)
            .await
            .unwrap();
        assert_eq!(overridden.provider_candidate.unwrap().id(), 70_101);
        assert_eq!(overridden.model_candidate.unwrap().id(), 70_102);
        assert_eq!(
            overridden.winner_scope,
            Some(super::CatalogPromotionWinnerScope::Model)
        );
        assert_eq!(overridden.next_change_at, Some(400));
        assert_eq!(overridden.winner.unwrap().id(), 70_102);

        database
            .execute_sqlite_batch(
                "UPDATE promotion
                 SET cancelled_at = 150, revision = 1, updated_at = 150
                 WHERE id = 70102;",
            )
            .await
            .unwrap();
        assert_eq!(
            catalog
                .resolve_effective_promotion(provider.id, model.id, 250)
                .await
                .unwrap()
                .winner
                .unwrap()
                .id(),
            70_102,
            "the test must observe a stale timeline before invalidation"
        );
        catalog
            .invalidate_promotion_timeline(
                crate::cost::promotion::PromotionTarget::model(model.id).unwrap(),
            )
            .await
            .unwrap();
        let refreshed = catalog
            .resolve_effective_promotion(provider.id, model.id, 250)
            .await
            .unwrap();
        assert!(refreshed.model_candidate.is_none());
        assert_eq!(refreshed.winner.unwrap().id(), 70_101);

        let missing_target = crate::cost::promotion::PromotionTarget::provider(79_999).unwrap();
        assert!(
            catalog
                .get_promotion_timeline(missing_target)
                .await
                .unwrap()
                .is_none()
        );
        let negative = catalog
            .promotion_timeline_cache
            .get_entry(&CacheKey::PromotionTimeline("PROVIDER", 79_999).to_compact_string())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(&*negative, CacheEntry::Negative));
        database
            .execute_sqlite_batch(
                "INSERT INTO promotion (
                    id, name, description, scope, provider_id, model_id,
                    multiplier_ppm, starts_at, ends_at, revision,
                    cancelled_at, terminated_at, created_at, updated_at
                 ) VALUES (
                    79991, 'Orphan retained', NULL, 'PROVIDER', 79999, NULL,
                    950000, 100, 200, 0, NULL, NULL, 1, 1
                 );",
            )
            .await
            .unwrap();
        assert!(
            catalog
                .get_promotion_timeline(missing_target)
                .await
                .unwrap()
                .is_none()
        );
        catalog
            .invalidate_promotion_timeline(missing_target)
            .await
            .unwrap();
        assert!(
            catalog
                .get_promotion_timeline(missing_target)
                .await
                .unwrap()
                .is_some()
        );

        catalog.set_promotion_timeline_cache_for_test(Arc::new(FailingCacheRepository));
        let fallback = catalog
            .resolve_effective_promotion(provider.id, model.id, 250)
            .await
            .expect("cache failures must fall back to Promotion persistence");
        assert_eq!(fallback.winner.unwrap().id(), 70_101);
    }

    #[tokio::test]
    async fn rate_card_cache_memory_resolves_arbitrary_time_and_invalidates_exactly() {
        let database = TestDatabase::new_sqlite_default("rate-card-cache-memory.sqlite").await;
        seed_rate_card_cache_fixture(&database, 10_001, 10_101, 10_102).await;
        seed_rate_card_cache_fixture(&database, 20_001, 20_101, 20_102).await;
        let runtime = database.runtime();
        let catalog = CatalogService::new(runtime, true).await;

        let timeline = catalog
            .get_rate_card_timeline(10_001)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(timeline.state, "ACTIVE");
        assert_eq!(
            timeline
                .versions
                .iter()
                .map(|version| version.version_id)
                .collect::<Vec<_>>(),
            vec![10_101, 10_102]
        );
        assert!(timeline.resolve(99).is_err());
        assert_eq!(timeline.resolve(100).unwrap().version_id, 10_101);
        assert_eq!(timeline.resolve(199).unwrap().version_id, 10_101);
        assert_eq!(timeline.resolve(200).unwrap().version_id, 10_102);
        assert_eq!(timeline.resolve(i64::MAX).unwrap().version_id, 10_102);

        let first = catalog
            .resolve_published_rate_card_version(10_001, 150)
            .await
            .unwrap();
        let second = catalog
            .resolve_published_rate_card_version(10_001, 250)
            .await
            .unwrap();
        assert_eq!(first.version_id, 10_101);
        assert_eq!(first.base.items[0].amount_picos, 10);
        assert_eq!(second.version_id, 10_102);
        assert_eq!(second.base.items[0].amount_picos, 20);

        database
            .execute_sqlite_batch(
                "UPDATE rate_card_version
                 SET state = 'CANCELLED', revision = revision + 1
                 WHERE id = 10102;",
            )
            .await
            .unwrap();
        assert_eq!(
            catalog
                .get_rate_card_timeline(10_001)
                .await
                .unwrap()
                .unwrap()
                .resolve(250)
                .unwrap()
                .version_id,
            10_102,
            "the test must prove the pre-invalidation cache is stale"
        );
        catalog
            .invalidate_rate_card_version_change(10_001, 10_102)
            .await
            .unwrap();
        assert_eq!(
            catalog
                .resolve_published_rate_card_version(10_001, 250)
                .await
                .unwrap()
                .version_id,
            10_101
        );
        assert!(
            catalog
                .get_published_rate_card_version(10_102)
                .await
                .is_err(),
            "the cancelled version's cached immutable snapshot must be evicted"
        );

        catalog.get_rate_card_timeline(20_001).await.unwrap();
        database
            .execute_sqlite_batch(
                "UPDATE rate_card SET state = 'ARCHIVED' WHERE id IN (10001, 20001);",
            )
            .await
            .unwrap();
        catalog.invalidate_rate_card_timeline(10_001).await.unwrap();

        let refreshed = catalog
            .get_rate_card_timeline(10_001)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(refreshed.state, "ARCHIVED");
        assert_eq!(refreshed.resolve(250).unwrap().version_id, 10_101);
        let untouched = catalog
            .get_rate_card_timeline(20_001)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(untouched.state, "ACTIVE");

        catalog
            .invalidate_published_rate_card_version(10_101)
            .await
            .unwrap();
        let reloaded = catalog
            .get_published_rate_card_version(10_101)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reloaded.base.items[0].amount_picos, 10);
    }

    #[tokio::test]
    async fn rate_card_cache_negative_entries_and_backend_errors_fall_back_to_database() {
        let database = TestDatabase::new_sqlite_default("rate-card-cache-fallback.sqlite").await;
        let runtime = database.runtime();
        let mut catalog = CatalogService::new(Arc::clone(&runtime), true).await;

        assert!(
            catalog
                .get_rate_card_timeline(30_001)
                .await
                .unwrap()
                .is_none()
        );
        let negative = catalog
            .rate_card_timeline_cache
            .get_entry(&CacheKey::RateCardTimeline(30_001).to_compact_string())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(&*negative, CacheEntry::Negative));

        seed_rate_card_cache_fixture(&database, 30_001, 30_101, 30_102).await;
        assert!(
            catalog
                .get_rate_card_timeline(30_001)
                .await
                .unwrap()
                .is_none()
        );
        catalog.invalidate_rate_card_timeline(30_001).await.unwrap();
        assert!(
            catalog
                .get_rate_card_timeline(30_001)
                .await
                .unwrap()
                .is_some()
        );

        catalog.rate_card_timeline_cache = Arc::new(FailingCacheRepository);
        catalog.published_rate_card_version_cache = Arc::new(FailingCacheRepository);
        let resolved = catalog
            .resolve_published_rate_card_version(30_001, 250)
            .await
            .expect("cache read and write failures must not replace database authority");
        assert_eq!(resolved.version_id, 30_102);
        assert_eq!(resolved.base.items[0].amount_picos, 20);
    }

    #[tokio::test]
    async fn rate_card_cache_reload_and_model_invalidation_refresh_binding_snapshot() {
        let database = TestDatabase::new_sqlite_default("rate-card-cache-binding.sqlite").await;
        let runtime = database.runtime();
        let provider = seed_provider(&runtime, 40_001, "rate-card-cache-provider").await;
        let model = seed_model(&runtime, provider.id, "rate-card-cache-model").await;
        seed_rate_card_cache_fixture(&database, 41_001, 41_101, 41_102).await;
        seed_rate_card_cache_fixture(&database, 42_001, 42_101, 42_102).await;
        database
            .execute_sqlite_batch(format!(
                "INSERT INTO model_rate_card_binding (
                    model_id, rate_card_id, revision, created_at, updated_at
                 ) VALUES ({}, 41001, 0, 1, 1);",
                model.id
            ))
            .await
            .unwrap();

        let catalog = CatalogService::new(runtime, true).await;
        catalog.reload().await;
        assert_eq!(
            catalog
                .get_model_by_id(model.id)
                .await
                .unwrap()
                .unwrap()
                .rate_card_binding,
            Some(CacheModelRateCardBinding {
                rate_card_id: 41_001,
                revision: 0,
            })
        );
        assert_eq!(
            catalog
                .get_models_catalog()
                .await
                .unwrap()
                .models
                .iter()
                .find(|candidate| candidate.id == model.id)
                .unwrap()
                .rate_card_binding,
            Some(CacheModelRateCardBinding {
                rate_card_id: 41_001,
                revision: 0,
            })
        );

        database
            .execute_sqlite_batch(format!(
                "UPDATE model_rate_card_binding
                 SET rate_card_id = 42001, revision = revision + 1
                 WHERE model_id = {};",
                model.id
            ))
            .await
            .unwrap();
        catalog
            .invalidate_model(
                model.id,
                Some("rate-card-cache-provider/rate-card-cache-model"),
            )
            .await
            .unwrap();
        assert_eq!(
            catalog
                .get_model_by_id(model.id)
                .await
                .unwrap()
                .unwrap()
                .rate_card_binding,
            Some(CacheModelRateCardBinding {
                rate_card_id: 42_001,
                revision: 1,
            })
        );
        assert_eq!(
            catalog
                .get_models_catalog()
                .await
                .unwrap()
                .models
                .iter()
                .find(|candidate| candidate.id == model.id)
                .unwrap()
                .rate_card_binding,
            Some(CacheModelRateCardBinding {
                rate_card_id: 42_001,
                revision: 1,
            })
        );
    }

    #[tokio::test]
    #[ignore = "requires CYDER_TEST_REDIS_URL"]
    async fn r7_4_redis_external() {
        use crate::service::cache::{
            memory::MemoryCacheBackend, redis::RedisCacheBackend, repository::CacheRepository,
        };
        use bb8::Pool;
        use bb8_redis::RedisConnectionManager;

        let url = std::env::var("CYDER_TEST_REDIS_URL")
            .expect("CYDER_TEST_REDIS_URL must be set for this ignored test");
        let manager = RedisConnectionManager::new(url.as_str()).unwrap();
        let pool = Pool::builder().max_size(2).build(manager).await.unwrap();
        let unique = format!(
            "cyder:test:r74:{}:{}:",
            std::process::id(),
            Utc::now().timestamp_micros()
        );
        let current_prefix = format!("{unique}{CATALOG_CACHE_SCHEMA_PREFIX}");
        let retired_prefix = format!("{unique}{RETIRED_CATALOG_CACHE_SCHEMA_PREFIX}");
        let unrelated_prefix = format!("{unique}unrelated:");

        let redis: CacheRepository<CacheRateCardTimeline, _> = CacheRepository::new(
            RedisCacheBackend::new(pool.clone(), current_prefix.clone()),
            None,
        );
        let memory: CacheRepository<CacheRateCardTimeline, _> =
            CacheRepository::new(MemoryCacheBackend::new(), None);
        let redis_promotion: CacheRepository<CachePromotionTimeline, _> = CacheRepository::new(
            RedisCacheBackend::new(pool.clone(), current_prefix.clone()),
            None,
        );
        let memory_promotion: CacheRepository<CachePromotionTimeline, _> =
            CacheRepository::new(MemoryCacheBackend::new(), None);
        let redis_snapshot: CacheRepository<CachePublishedVersionSnapshot, _> =
            CacheRepository::new(
                RedisCacheBackend::new(pool.clone(), current_prefix.clone()),
                None,
            );
        let memory_snapshot: CacheRepository<CachePublishedVersionSnapshot, _> =
            CacheRepository::new(MemoryCacheBackend::new(), None);
        let redis_model: CacheRepository<CacheModel, _> = CacheRepository::new(
            RedisCacheBackend::new(pool.clone(), current_prefix.clone()),
            None,
        );
        let memory_model: CacheRepository<CacheModel, _> =
            CacheRepository::new(MemoryCacheBackend::new(), None);
        let retired: CacheRepository<CacheRateCardTimeline, _> =
            CacheRepository::new(RedisCacheBackend::new(pool.clone(), retired_prefix), None);
        let unrelated: CacheRepository<CacheRateCardTimeline, _> =
            CacheRepository::new(RedisCacheBackend::new(pool.clone(), unrelated_prefix), None);
        let timeline = CacheRateCardTimeline {
            rate_card_id: 50_001,
            state: "ACTIVE".to_string(),
            model_kind: crate::schema::enum_def::ModelKind::Chat,
            currency_code: "USD".to_string(),
            versions: vec![crate::service::cache::types::CachePublishedVersionRef {
                version_id: 50_101,
                version_number: 1,
                revision: 1,
                effective_from: 100,
            }],
        };
        let snapshot = CachePublishedVersionSnapshot {
            rate_card_id: 50_001,
            version_id: 50_101,
            version_number: 1,
            revision: 1,
            model_kind: crate::schema::enum_def::ModelKind::Chat,
            currency_code: "USD".to_string(),
            effective_from: 100,
            base: crate::service::cache::types::CacheRateCardPriceBand {
                min_total_input_tokens: 0,
                items: vec![crate::service::cache::types::CacheRateCardPriceItem {
                    meter: "token.uncached_input".to_string(),
                    amount_picos: 10,
                    pricing_quantity: 1_000,
                    charge_trigger: None,
                }],
            },
            tiers: vec![],
            tou_windows: vec![],
        };
        let promotion = CachePromotionTimeline {
            scope: "MODEL".to_string(),
            target_id: 50_201,
            entries: vec![CachePromotionTimelineEntry {
                promotion_id: 50_301,
                revision: 1,
                multiplier_ppm: 750_000,
                starts_at: 100,
                ends_at: Some(200),
            }],
        };
        let model = CacheModel {
            id: 50_201,
            provider_id: 50_200,
            model_name: "redis-rating-context".to_string(),
            real_model_name: None,
            model_kind: crate::schema::enum_def::ModelKind::Chat,
            billing_mode: crate::schema::enum_def::BillingMode::Metered,
            source_selection_mode: "EXPLICIT".to_string(),
            source_bindings: vec![CacheModelSourceBinding {
                source_id: 50_202,
                is_default: true,
            }],
            rate_card_binding: Some(CacheModelRateCardBinding {
                rate_card_id: 50_001,
                revision: 7,
            }),
            is_enabled: true,
        };

        assert!(redis.get("timeline").await.unwrap().is_none());
        assert!(memory.get("timeline").await.unwrap().is_none());
        redis.set_positive("timeline", &timeline).await.unwrap();
        memory.set_positive("timeline", &timeline).await.unwrap();
        assert_eq!(*redis.get("timeline").await.unwrap().unwrap(), timeline);
        assert_eq!(*memory.get("timeline").await.unwrap().unwrap(), timeline);
        redis_model.set_positive("model", &model).await.unwrap();
        memory_model.set_positive("model", &model).await.unwrap();
        assert_eq!(*redis_model.get("model").await.unwrap().unwrap(), model);
        assert_eq!(*memory_model.get("model").await.unwrap().unwrap(), model);
        redis_promotion
            .set_positive("promotion", &promotion)
            .await
            .unwrap();
        memory_promotion
            .set_positive("promotion", &promotion)
            .await
            .unwrap();
        assert_eq!(
            *redis_promotion.get("promotion").await.unwrap().unwrap(),
            promotion
        );
        assert_eq!(
            *memory_promotion.get("promotion").await.unwrap().unwrap(),
            promotion
        );
        assert_eq!(
            redis_promotion
                .get("promotion")
                .await
                .unwrap()
                .unwrap()
                .resolve(100)
                .unwrap()
                .unwrap()
                .promotion_id,
            50_301
        );
        redis_snapshot
            .set_positive("version", &snapshot)
            .await
            .unwrap();
        memory_snapshot
            .set_positive("version", &snapshot)
            .await
            .unwrap();
        assert_eq!(
            *redis_snapshot.get("version").await.unwrap().unwrap(),
            snapshot
        );
        assert_eq!(
            *memory_snapshot.get("version").await.unwrap().unwrap(),
            snapshot
        );
        redis.delete("timeline").await.unwrap();
        memory.delete("timeline").await.unwrap();
        assert!(redis.get("timeline").await.unwrap().is_none());
        assert!(memory.get("timeline").await.unwrap().is_none());

        redis
            .set_negative("negative", Duration::from_secs(60))
            .await
            .unwrap();
        memory
            .set_negative("negative", Duration::from_secs(60))
            .await
            .unwrap();
        assert!(matches!(
            &*redis.get_entry("negative").await.unwrap().unwrap(),
            CacheEntry::Negative
        ));
        assert!(matches!(
            &*memory.get_entry("negative").await.unwrap().unwrap(),
            CacheEntry::Negative
        ));

        redis.set_positive("kept", &timeline).await.unwrap();
        retired.set_positive("retired", &timeline).await.unwrap();
        unrelated.set_positive("kept", &timeline).await.unwrap();
        retired.clear().await.unwrap();
        assert!(retired.get("retired").await.unwrap().is_none());
        assert!(redis.get("kept").await.unwrap().is_some());
        assert!(unrelated.get("kept").await.unwrap().is_some());

        redis.clear().await.unwrap();
        unrelated.clear().await.unwrap();
    }

    #[tokio::test]
    async fn reload_preheats_source_bound_request_patch_variants_and_roundtrips_catalog() {
        let database =
            TestDatabase::new_sqlite_default("catalog-source-bound-request-patch.sqlite").await;
        let runtime = database.runtime();
        (async {
            let provider = seed_provider(&runtime, 301, "catalog-provider").await;
            let model = seed_model(&runtime, provider.id, "catalog-model").await;
            let source_id = provider.upstream_sources[0].id;
            let variant = RequestPatchVariantRepository::create(
                &runtime,
                &RequestPatchVariantInput {
                    source_id,
                    model_id: None,
                    suffix: Some("fast".to_string()),
                    enabled: true,
                    expose_in_models: true,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/options/temperature".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(serde_json::json!(0.2))),
                        description: Some("catalog test".to_string()),
                    }],
                },
            )
            .await
            .expect("request patch Variant should be persisted");
            let model_variant = RequestPatchVariantRepository::create(
                &runtime,
                &RequestPatchVariantInput {
                    source_id,
                    model_id: Some(model.id),
                    suffix: Some("fast".to_string()),
                    enabled: true,
                    expose_in_models: false,
                    rules: vec![RequestPatchRuleInput {
                        placement: RequestPatchPlacement::Body,
                        target: "/options/top_p".to_string(),
                        operation: RequestPatchOperation::Set,
                        value_json: Some(Some(serde_json::json!(0.8))),
                        description: Some("model catalog test".to_string()),
                    }],
                },
            )
            .await
            .expect("model request patch Variant should be persisted");

            let catalog = CatalogService::new(runtime, true).await;
            catalog.reload().await;
            let snapshot = catalog
                .get_models_catalog()
                .await
                .expect("catalog should load");
            let cached = snapshot
                .request_patch_variants
                .iter()
                .find(|item| item.id == variant.variant.id)
                .expect("request patch Variant should be in catalog");
            assert_eq!(cached.source_id, source_id);
            assert_eq!(cached.model_id, None);
            assert_eq!(cached.suffix.as_deref(), Some("fast"));
            assert_eq!(cached.rules.len(), 1);
            assert!(snapshot.models.iter().any(|item| item.id == model.id));
            assert_eq!(snapshot.request_patch_variants.len(), 2);
            assert!(
                snapshot
                    .request_patch_variants
                    .iter()
                    .any(|item| item.id == model_variant.variant.id)
            );

            let encoded = bincode::encode_to_vec(&*snapshot, bincode::config::standard())
                .expect("catalog should encode");
            let (decoded, _): (CacheModelsCatalog, usize) =
                bincode::decode_from_slice(&encoded, bincode::config::standard())
                    .expect("catalog should decode");
            assert_eq!(
                decoded.request_patch_variants,
                snapshot.request_patch_variants
            );
        })
        .await;
    }

    #[tokio::test]
    async fn expired_api_key_cache_hit_is_evicted() {
        let database = TestDatabase::new_sqlite(
            "catalog-expired-api-key.sqlite",
            2,
            DatabaseIoConfig::default(),
        )
        .await;
        let catalog = CatalogService::new(database.runtime(), true).await;
        let expired_at = Utc::now().timestamp_millis() - 1;
        let api_key_hash = "expired-hash".to_string();
        let cache_key = CacheKey::ApiKeyHash(&api_key_hash).to_compact_string();
        let cached_key = CacheApiKey {
            api_key_hash: api_key_hash.clone(),
            expires_at: Some(expired_at),
            ..cache_api_key()
        };

        catalog
            .api_key_cache
            .set_positive(&cache_key, &cached_key)
            .await
            .expect("seed expired cache entry");

        let result = catalog
            .get_api_key_by_hash(&api_key_hash)
            .await
            .expect("expired cache hit should not error");
        assert!(result.is_none());

        let cached_after = catalog
            .api_key_cache
            .get_entry(&cache_key)
            .await
            .expect("read cache after eviction");
        assert!(cached_after.is_none());
    }

    #[tokio::test]
    async fn get_or_load_rehydrates_after_cache_clear() {
        let database =
            TestDatabase::new_sqlite("catalog-rehydrate.sqlite", 2, DatabaseIoConfig::default())
                .await;
        let catalog = CatalogService::new(database.runtime(), true).await;
        let cache_key = CacheKey::ApiKeyHash("rehydrate").to_compact_string();
        let cached_key = cache_api_key();

        catalog
            .api_key_cache
            .set_positive(&cache_key, &cached_key)
            .await
            .expect("seed cache");
        catalog.clear_cache().await;

        let loaded = catalog
            .get_or_load(&catalog.api_key_cache, &cache_key, || async {
                Ok(Some(cached_key.clone()))
            })
            .await
            .expect("reload after clear should succeed")
            .expect("loader should repopulate cache");

        assert_eq!(loaded.id, cached_key.id);

        let cached_after = catalog
            .api_key_cache
            .get_entry(&cache_key)
            .await
            .expect("read cache after reload");
        assert!(matches!(
            cached_after.as_deref(),
            Some(CacheEntry::Positive(_))
        ));
    }
}
