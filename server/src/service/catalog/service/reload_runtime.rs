use super::*;

impl CatalogService {
    pub async fn reload(&self) {
        let _models_catalog_refresh_guard = self.models_catalog_refresh_lock.lock().await;
        *self.models_catalog_runtime_state.write().await = ModelsCatalogRuntimeState::Mutating;
        crate::info_event!("cache.reload_started");
        let mut failure_counts: HashMap<&'static str, usize> = HashMap::new();
        let mut catalog_providers = Vec::new();
        let mut catalog_models = Vec::new();
        let mut catalog_logical_models = Vec::new();
        let mut catalog_logical_public_names = Vec::new();
        let mut catalog_request_patch_variants = Vec::new();
        let mut api_key_count = 0usize;
        let mut provider_count = 0usize;
        let mut model_count = 0usize;
        let mut provider_api_key_count = 0usize;
        let mut provider_api_key_group_count = 0usize;
        let mut request_patch_variant_count = 0usize;
        let mut models_catalog_load_succeeded = true;
        let mut availability_api_key_catalog_load_succeeded = true;
        let mut availability_api_keys = HashMap::new();

        match cyder_database::api_key::ApiKeyRepository::list_all_undeleted(&self.database).await {
            Ok(keys) => {
                let now = chrono::Utc::now().timestamp_millis();
                for key in keys {
                    match self.load_cache_api_key(key).await {
                        Ok(cache_item) => {
                            if cache_item.is_active_at(now) {
                                api_key_count += 1;
                                let api_key_cache_key =
                                    CacheKey::ApiKeyHash(&cache_item.api_key_hash)
                                        .to_compact_string();
                                let _ = self
                                    .api_key_cache
                                    .set_positive(&api_key_cache_key, &cache_item)
                                    .await;
                            }
                            availability_api_keys.insert(cache_item.id, Arc::new(cache_item));
                        }
                        Err(_) => {
                            increment_failure_counter(&mut failure_counts, "api_key_snapshot");
                            availability_api_key_catalog_load_succeeded = false;
                        }
                    }
                }
            }
            Err(_) => {
                increment_failure_counter(&mut failure_counts, "api_key_list");
                availability_api_key_catalog_load_succeeded = false;
            }
        }
        *self
            .availability_api_key_catalog_runtime_state
            .write()
            .await = if availability_api_key_catalog_load_succeeded {
            AvailabilityApiKeyCatalogRuntimeState::Trusted(Arc::new(availability_api_keys))
        } else {
            AvailabilityApiKeyCatalogRuntimeState::Stale
        };

        let mut provider_id_to_key: HashMap<i64, String> = HashMap::new();
        match cyder_database::provider::ProviderRepository::list_all(&self.database).await {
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
                models_catalog_load_succeeded = false;
            }
        }

        match cyder_database::model::ModelRepository::list_all(&self.database).await {
            Ok(models) => {
                model_count = models.len();
                for model in models {
                    let Ok(cache_item) = self.load_cache_model(model).await else {
                        increment_failure_counter(
                            &mut failure_counts,
                            "model_source_binding_snapshot",
                        );
                        models_catalog_load_succeeded = false;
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
                models_catalog_load_succeeded = false;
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
            Ok::<_, PersistenceError>(
                source_variants
                    .into_iter()
                    .chain(model_variants)
                    .map(crate::service::cache::types::catalog_request_patch_variant)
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
                models_catalog_load_succeeded = false;
            }
        }

        match LogicalModelRepository::list(&self.database, LogicalModelListFilter::default()).await
        {
            Ok(logical_models) => {
                catalog_logical_models = logical_models
                    .into_iter()
                    .map(CacheLogicalModel::from)
                    .collect();
            }
            Err(_) => {
                increment_failure_counter(&mut failure_counts, "logical_model_list");
                models_catalog_load_succeeded = false;
            }
        }

        match self.load_trusted_logical_public_names().await {
            Ok(entries) => catalog_logical_public_names = entries,
            Err(_) => {
                increment_failure_counter(&mut failure_counts, "logical_public_name_registry");
                models_catalog_load_succeeded = false;
            }
        }

        let models_catalog = CacheModelsCatalog {
            providers: catalog_providers.clone(),
            models: catalog_models.clone(),
            logical_models: catalog_logical_models.clone(),
            logical_public_names: catalog_logical_public_names,
            request_patch_variants: catalog_request_patch_variants.clone(),
        };
        let cache_key = CacheKey::ModelsCatalog.to_compact_string();
        let catalog_invalidate_succeeded =
            self.models_catalog_cache.delete(&cache_key).await.is_ok();
        if !catalog_invalidate_succeeded {
            increment_failure_counter(&mut failure_counts, "models_catalog_invalidate");
        }
        let catalog_publish_succeeded = models_catalog_load_succeeded
            && catalog_invalidate_succeeded
            && self
                .models_catalog_cache
                .set_positive(&cache_key, &models_catalog)
                .await
                .is_ok();
        if !catalog_publish_succeeded {
            increment_failure_counter(&mut failure_counts, "models_catalog_publish");
        }
        *self.models_catalog_runtime_state.write().await =
            if models_catalog_load_succeeded && catalog_publish_succeeded {
                ModelsCatalogRuntimeState::Trusted(Arc::new(models_catalog))
            } else {
                ModelsCatalogRuntimeState::Stale {
                    committed_resource: None,
                }
            };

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
        let _models_catalog_refresh_guard = self.models_catalog_refresh_lock.lock().await;
        crate::info_event!("cache.clear_started");

        *self.models_catalog_runtime_state.write().await = ModelsCatalogRuntimeState::Stale {
            committed_resource: None,
        };
        *self
            .availability_api_key_catalog_runtime_state
            .write()
            .await = AvailabilityApiKeyCatalogRuntimeState::Stale;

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
}
