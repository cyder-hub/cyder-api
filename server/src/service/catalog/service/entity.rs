use super::*;

impl CatalogService {
    pub async fn get_api_key(&self, key: &str) -> Result<Option<Arc<CacheApiKey>>, AppStoreError> {
        let hashed_key = Self::hash_api_key(key);
        self.ensure_api_key_snapshot_trusted(&hashed_key).await?;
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
                    Ok(Some(db_key)) => Ok(Some(self.load_cache_api_key(db_key).await?)),
                    Ok(None) => Ok(None),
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
        self.ensure_api_key_snapshot_trusted(api_key_hash).await?;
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
                    Ok(Some(db_key)) => Ok(Some(self.load_cache_api_key(db_key).await?)),
                    Ok(None) => Ok(None),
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

    pub async fn retire_api_key(&self, id: i64, old_hash: &str) -> Result<(), AppStoreError> {
        self.invalidate_api_key_hash(old_hash).await?;
        self.publish_availability_api_key_snapshot(id, None).await;
        Ok(())
    }

    pub async fn invalidate_api_key_id(&self, id: i64) -> Result<(), AppStoreError> {
        let snapshot =
            match cyder_database::api_key::ApiKeyRepository::get_by_id(&self.database, id).await {
                Ok(row) => {
                    let api_key_hash = row.api_key_hash.clone();
                    let snapshot = match self.load_cache_api_key(row).await {
                        Ok(snapshot) => snapshot,
                        Err(error) => {
                            *self
                                .availability_api_key_catalog_runtime_state
                                .write()
                                .await = AvailabilityApiKeyCatalogRuntimeState::Stale;
                            return Err(AppStoreError::DatabaseError(format!(
                                "failed to refresh API key {id} explain snapshot: {error:?}"
                            )));
                        }
                    };
                    if let Err(error) = self.invalidate_api_key_hash(&api_key_hash).await {
                        *self
                            .availability_api_key_catalog_runtime_state
                            .write()
                            .await = AvailabilityApiKeyCatalogRuntimeState::Stale;
                        return Err(error);
                    }
                    Some(snapshot)
                }
                Err(PersistenceError::NotFound(_)) => None,
                Err(error) => {
                    *self
                        .availability_api_key_catalog_runtime_state
                        .write()
                        .await = AvailabilityApiKeyCatalogRuntimeState::Stale;
                    return Err(AppStoreError::DatabaseError(format!(
                        "failed to load api key {id} for cache invalidation: {error:?}"
                    )));
                }
            };
        self.publish_availability_api_key_snapshot(id, snapshot)
            .await;

        Ok(())
    }

    pub async fn invalidate_api_key(&self, key: &str) -> Result<(), AppStoreError> {
        self.invalidate_api_key_hash(&Self::hash_api_key(key)).await
    }

    pub async fn invalidate_models_catalog(&self) -> Result<(), AppStoreError> {
        let _refresh_guard = self.models_catalog_refresh_lock.lock().await;
        *self.models_catalog_runtime_state.write().await = ModelsCatalogRuntimeState::Stale {
            committed_resource: None,
        };
        let cache_key = CacheKey::ModelsCatalog.to_compact_string();
        Ok(self.models_catalog_cache.delete(&cache_key).await?)
    }

    pub async fn get_provider_by_id(
        &self,
        id: i64,
    ) -> Result<Option<Arc<CacheProvider>>, AppStoreError> {
        Ok(self
            .get_models_catalog()
            .await?
            .providers
            .iter()
            .find(|provider| provider.id == id)
            .cloned()
            .map(Arc::new))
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
        Ok(self
            .get_models_catalog()
            .await?
            .providers
            .iter()
            .find(|provider| provider.provider_key == key)
            .cloned()
            .map(Arc::new))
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
        let catalog = self.get_models_catalog().await?;
        let Some(provider_id) = catalog
            .providers
            .iter()
            .find(|provider| provider.provider_key == provider_key)
            .map(|provider| provider.id)
        else {
            return Ok(None);
        };
        Ok(catalog
            .models
            .iter()
            .find(|model| model.provider_id == provider_id && model.model_name == model_name)
            .cloned()
            .map(Arc::new))
    }

    pub async fn get_model_by_id(&self, id: i64) -> Result<Option<Arc<CacheModel>>, AppStoreError> {
        Ok(self
            .get_models_catalog()
            .await?
            .models
            .iter()
            .find(|model| model.id == id)
            .cloned()
            .map(Arc::new))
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
        if let Err(_error) = self.provider_api_keys_cache.delete(&cache_key).await {
            crate::warn_event!(
                "provider_credential.remote_cache_delete_failed",
                provider_id = provider_id,
            );
        }
        if let Err(_error) = self
            .provider_api_keys_cache
            .set_positive(&cache_key, snapshot)
            .await
        {
            crate::warn_event!(
                "provider_credential.remote_cache_write_failed",
                provider_id = provider_id,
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

    pub async fn get_logical_public_name(
        &self,
        public_name: &str,
    ) -> Result<Option<Arc<LogicalPublicNameEntry>>, AppStoreError> {
        let catalog = self.get_models_catalog().await?;
        Ok(catalog
            .logical_public_names
            .binary_search_by(|entry| entry.public_name.as_str().cmp(public_name))
            .ok()
            .map(|index| Arc::new(catalog.logical_public_names[index].clone())))
    }

    pub async fn invalidate_request_patch_model(
        &self,
        _model_id: i64,
    ) -> Result<(), AppStoreError> {
        Ok(())
    }

    pub(super) async fn load_models_catalog(&self) -> Result<CacheModelsCatalog, AppStoreError> {
        let providers: Vec<CacheProvider> = ProviderVersionedRepository::list(&self.database)
            .await
            .map_err(|e| AppStoreError::DatabaseError(format!("failed to list providers: {e:?}")))?
            .iter()
            .map(CacheProvider::from)
            .collect();
        let model_rows = CatalogV2Repository::list_models(&self.database, false)
            .await
            .map_err(|e| AppStoreError::DatabaseError(format!("failed to list models: {e:?}")))?;
        let mut billing_profiles_by_model =
            self.load_billing_profiles_by_model().await.map_err(|e| {
                AppStoreError::DatabaseError(format!(
                    "failed to list model billing profiles: {e:?}"
                ))
            })?;
        let models = model_rows
            .iter()
            .map(|model| {
                let mut cache_model = CacheModel::from_versioned(model);
                cache_model.set_billing_profiles(
                    billing_profiles_by_model
                        .remove(&model.root.id)
                        .unwrap_or_default(),
                );
                cache_model
            })
            .collect::<Vec<_>>();
        let provider_ids = providers
            .iter()
            .map(|provider| provider.id)
            .collect::<Vec<_>>();
        let provider_variants =
            RequestPatchVariantRepository::list_by_provider_ids(&self.database, &provider_ids)
                .await
                .map_err(|e| {
                    AppStoreError::DatabaseError(format!(
                        "failed to list request patch Variants: {e:?}"
                    ))
                })?;
        let request_patch_variants = provider_variants
            .into_iter()
            .map(crate::service::cache::types::catalog_request_patch_variant)
            .collect();
        let logical_models = CatalogV2Repository::list_logical_models(&self.database, false)
            .await
            .map_err(|error| {
                AppStoreError::DatabaseError(format!(
                    "failed to load Logical Model catalog: {error}"
                ))
            })?
            .iter()
            .map(CacheLogicalModel::from)
            .collect::<Vec<_>>();
        for logical_model in &logical_models {
            if !models
                .iter()
                .any(|model| model.id == logical_model.target_model_id)
            {
                return Err(AppStoreError::DatabaseError(format!(
                    "Logical Model {} references missing target Model {}",
                    logical_model.id, logical_model.target_model_id
                )));
            }
        }
        let logical_public_names = self.load_trusted_logical_public_names().await?;

        Ok(CacheModelsCatalog {
            providers,
            models,
            logical_models,
            logical_public_names,
            request_patch_variants,
        })
    }

    pub(super) async fn load_billing_profiles_by_model(
        &self,
    ) -> Result<
        HashMap<i64, Vec<cyder_domain::model::VersionedModelAccountingProfile>>,
        cyder_database::catalog_v2::CatalogV2PersistenceError,
    > {
        let mut by_model = HashMap::new();
        for profile in CatalogV2Repository::list_accounting_profiles(&self.database, None).await? {
            by_model
                .entry(profile.root.model_id)
                .or_insert_with(Vec::new)
                .push(profile);
        }
        Ok(by_model)
    }

    pub(super) async fn load_trusted_logical_public_names(
        &self,
    ) -> Result<Vec<LogicalPublicNameEntry>, AppStoreError> {
        let registry = LogicalPublicNameRepository::report(&self.database)
            .await
            .map_err(|error| {
                AppStoreError::DatabaseError(format!(
                    "failed to load logical public-name Registry: {error}"
                ))
            })?;
        if registry.is_trusted() {
            return Ok(registry.entries);
        }

        Self::log_untrusted_public_name_registry(&registry);
        Err(AppStoreError::CacheError(format!(
            "logical public-name Registry is untrusted (diagnostic_count={})",
            registry.diagnostics.len()
        )))
    }

    fn log_untrusted_public_name_registry(registry: &LogicalPublicNameRegistry) {
        crate::warn_event!(
            "cache.models_catalog_registry_untrusted",
            diagnostic_count = registry.diagnostics.len(),
        );
        for LogicalPublicNameDiagnostic { key, .. } in &registry.diagnostics {
            let logical_model_ids = format_stable_ids(&key.logical_model_ids);
            let provider_ids = format_stable_ids(&key.provider_ids);
            let variant_ids = format_stable_ids(&key.variant_ids);
            crate::warn_event!(
                "cache.models_catalog_registry_diagnostic",
                diagnostic_kind = format!("{:?}", key.kind),
                logical_model_ids = logical_model_ids,
                provider_ids = provider_ids,
                variant_ids = variant_ids,
            );
        }
    }
}

fn format_stable_ids(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}
