use super::*;

impl CatalogService {
    pub async fn get_api_key(&self, key: &str) -> Result<Option<Arc<CacheApiKey>>, AppStoreError> {
        let hashed_key = Self::hash_api_key(key);
        self.ensure_api_key_acl_trusted(&hashed_key).await?;
        let cache_key = CacheKey::ApiKeyHash(&hashed_key).to_compact_string();
        let now = chrono::Utc::now().timestamp_millis();

        let result = self
            .get_or_load(&self.api_key_cache, &cache_key, || async {
                match cyder_database::api_key::ApiKeyRepository::get_active_by_hash(
                    &self.database,
                    &hashed_key,
                )
                .await
                {
                    Ok(db_key) => Ok(Some(self.load_cache_api_key(db_key).await?)),
                    Err(PersistenceError::NotFound(_)) => Ok(None),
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
        self.ensure_api_key_acl_trusted(api_key_hash).await?;
        let cache_key = CacheKey::ApiKeyHash(api_key_hash).to_compact_string();
        let now = chrono::Utc::now().timestamp_millis();

        let result = self
            .get_or_load(&self.api_key_cache, &cache_key, || async {
                match cyder_database::api_key::ApiKeyRepository::get_active_by_hash(
                    &self.database,
                    api_key_hash,
                )
                .await
                {
                    Ok(db_key) => Ok(Some(self.load_cache_api_key(db_key).await?)),
                    Err(PersistenceError::NotFound(_)) => Ok(None),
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
        match cyder_database::api_key::ApiKeyRepository::get_by_id(&self.database, id).await {
            Ok(row) => self.invalidate_api_key_hash(&row.api_key_hash).await?,
            Err(PersistenceError::NotFound(_)) => {}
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
            match cyder_database::provider::ProviderRepository::get_by_id(&self.database, id).await
            {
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
                Err(PersistenceError::ParamInvalid(_)) => Ok(None),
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
            match cyder_database::provider::ProviderRepository::get_by_key(&self.database, key)
                .await
            {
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
                match cyder_database::model::ModelRepository::get_by_name_and_provider_id(
                    &self.database,
                    model_name,
                    provider.id,
                )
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
            match cyder_database::model::ModelRepository::get_by_id(&self.database, id).await {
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
                Err(PersistenceError::ParamInvalid(_)) => Ok(None),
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
    ) -> Result<Arc<Vec<CatalogRequestPatchVariant>>, AppStoreError> {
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

    pub(super) async fn load_models_catalog(&self) -> Result<CacheModelsCatalog, AppStoreError> {
        let providers: Vec<CacheProvider> =
            cyder_database::provider::ProviderRepository::list_all(&self.database)
                .await
                .map_err(|e| {
                    AppStoreError::DatabaseError(format!("failed to list providers: {e:?}"))
                })?
                .into_iter()
                .map(CacheProvider::from)
                .collect();
        let model_rows = cyder_database::model::ModelRepository::list_all(&self.database)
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
            .map(crate::service::cache::types::catalog_request_patch_variant)
            .collect();
        let logical_models =
            LogicalModelRepository::list(&self.database, LogicalModelListFilter::default())
                .await
                .map_err(|error| {
                    AppStoreError::DatabaseError(format!(
                        "failed to load Logical Model catalog: {error}"
                    ))
                })?
                .into_iter()
                .map(CacheLogicalModel::from)
                .collect();

        Ok(CacheModelsCatalog {
            providers,
            models,
            logical_models,
            request_patch_variants,
        })
    }
}
