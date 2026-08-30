use super::*;

impl CatalogService {
    pub async fn get_logical_models(&self) -> Result<Arc<Vec<CacheLogicalModel>>, AppStoreError> {
        let previously_committed_resource =
            match self.logical_catalog_runtime_state.read().await.clone() {
                LogicalCatalogRuntimeState::Trusted(snapshot) => return Ok(snapshot),
                LogicalCatalogRuntimeState::Mutating => {
                    return Err(Self::logical_fail_closed_error("mutation_in_progress"));
                }
                LogicalCatalogRuntimeState::Stale { committed_resource } => committed_resource,
            };

        let _refresh_guard = self.logical_catalog_refresh_lock.lock().await;
        let committed_resource = match self.logical_catalog_runtime_state.read().await.clone() {
            LogicalCatalogRuntimeState::Trusted(snapshot) => return Ok(snapshot),
            LogicalCatalogRuntimeState::Mutating => {
                return Err(Self::logical_fail_closed_error("mutation_in_progress"));
            }
            LogicalCatalogRuntimeState::Stale { committed_resource } => {
                committed_resource.or(previously_committed_resource)
            }
        };

        match self.sync_logical_catalog(false).await {
            Ok(snapshot) => {
                *self.logical_catalog_runtime_state.write().await =
                    LogicalCatalogRuntimeState::Trusted(Arc::clone(&snapshot));
                crate::info_event!(
                    "cache.logical_catalog_self_healed",
                    logical_model_count = snapshot.len(),
                );
                Ok(snapshot)
            }
            Err(error) => {
                *self.logical_catalog_runtime_state.write().await =
                    LogicalCatalogRuntimeState::Stale { committed_resource };
                let (logical_model_id, revision) = committed_resource
                    .map(|(logical_model_id, revision)| (Some(logical_model_id), Some(revision)))
                    .unwrap_or((None, None));
                crate::warn_event!(
                    "cache.logical_catalog_self_heal_failed",
                    committed = committed_resource.is_some(),
                    logical_model_id = logical_model_id,
                    revision = revision,
                    failure_stage = error.stage.as_str(),
                    error = error.source.to_string(),
                );
                Err(Self::logical_fail_closed_error("self_heal_failed"))
            }
        }
    }

    pub async fn get_logical_model_by_name(
        &self,
        name: &str,
    ) -> Result<Option<Arc<CacheLogicalModel>>, AppStoreError> {
        Ok(self
            .get_logical_models()
            .await?
            .iter()
            .find(|logical_model| logical_model.name == name)
            .cloned()
            .map(Arc::new))
    }

    pub(crate) async fn begin_logical_catalog_mutation(&self) -> LogicalCatalogMutationFence {
        let guard = Arc::clone(&self.logical_catalog_refresh_lock)
            .lock_owned()
            .await;
        let previous_state = self.logical_catalog_runtime_state.read().await.clone();
        *self.logical_catalog_runtime_state.write().await = LogicalCatalogRuntimeState::Mutating;
        crate::info_event!("cache.logical_catalog_fence_started");
        LogicalCatalogMutationFence {
            previous_state,
            guard,
        }
    }

    pub(crate) async fn finish_logical_catalog_mutation_noop(
        &self,
        fence: LogicalCatalogMutationFence,
    ) {
        *self.logical_catalog_runtime_state.write().await = fence.previous_state;
        crate::info_event!(
            "cache.logical_catalog_fence_released",
            committed = false,
            changed = false,
        );
        drop(fence.guard);
    }

    pub(crate) async fn finish_logical_catalog_mutation_committed(
        &self,
        fence: LogicalCatalogMutationFence,
        logical_model_id: i64,
        revision: i64,
    ) -> Result<(), CatalogSyncError> {
        let result = self.sync_logical_catalog(true).await;
        match &result {
            Ok(snapshot) => {
                *self.logical_catalog_runtime_state.write().await =
                    LogicalCatalogRuntimeState::Trusted(Arc::clone(snapshot));
                crate::info_event!(
                    "cache.logical_catalog_fence_released",
                    committed = true,
                    logical_model_id = logical_model_id,
                    revision = revision,
                    logical_model_count = snapshot.len(),
                );
            }
            Err(error) => {
                *self.logical_catalog_runtime_state.write().await =
                    LogicalCatalogRuntimeState::Stale {
                        committed_resource: Some((logical_model_id, revision)),
                    };
                crate::warn_event!(
                    "cache.logical_catalog_runtime_sync_failed",
                    committed = true,
                    logical_model_id = logical_model_id,
                    revision = revision,
                    failure_stage = error.stage.as_str(),
                    error = error.source.to_string(),
                );
            }
        }
        drop(fence.guard);
        result.map(|_| ())
    }

    pub(crate) async fn finish_logical_catalog_mutation_uncommitted(
        &self,
        fence: LogicalCatalogMutationFence,
    ) -> Result<(), CatalogSyncError> {
        let result = self.sync_logical_catalog(false).await;
        match &result {
            Ok(snapshot) => {
                *self.logical_catalog_runtime_state.write().await =
                    LogicalCatalogRuntimeState::Trusted(Arc::clone(snapshot));
                crate::info_event!(
                    "cache.logical_catalog_fence_released",
                    committed = false,
                    logical_model_count = snapshot.len(),
                );
            }
            Err(error) => {
                *self.logical_catalog_runtime_state.write().await =
                    LogicalCatalogRuntimeState::Stale {
                        committed_resource: None,
                    };
                crate::warn_event!(
                    "cache.logical_catalog_recovery_failed",
                    committed = false,
                    failure_stage = error.stage.as_str(),
                    error = error.source.to_string(),
                );
            }
        }
        drop(fence.guard);
        result.map(|_| ())
    }

    async fn sync_logical_catalog(
        &self,
        committed: bool,
    ) -> Result<Arc<Vec<CacheLogicalModel>>, CatalogSyncError> {
        let cache_key = CacheKey::ModelsCatalog.to_compact_string();
        self.models_catalog_cache
            .delete(&cache_key)
            .await
            .map_err(|source| CatalogSyncError {
                stage: CatalogSyncStage::Invalidate,
                committed,
                source: source.into(),
            })?;
        let catalog = self
            .load_models_catalog()
            .await
            .map_err(|source| CatalogSyncError {
                stage: CatalogSyncStage::Load,
                committed,
                source,
            })?;
        let logical_models = Arc::new(catalog.logical_models.clone());
        self.models_catalog_cache
            .set_positive(&cache_key, &catalog)
            .await
            .map_err(|source| CatalogSyncError {
                stage: CatalogSyncStage::Publish,
                committed,
                source: source.into(),
            })?;
        Ok(logical_models)
    }

    fn logical_fail_closed_error(reason: &'static str) -> AppStoreError {
        AppStoreError::CacheError(format!("Logical Model catalog is fail-closed ({reason})"))
    }

    pub(crate) async fn begin_api_key_acl_mutation(
        &self,
        api_key_id: i64,
        api_key_hash: &str,
    ) -> ApiKeyAclMutationFence {
        let api_key_hash = api_key_hash.to_string();
        let lock = {
            let mut locks = self.api_key_acl_refresh_locks.lock().await;
            Arc::clone(
                locks
                    .entry(api_key_hash.clone())
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        let guard = lock.lock_owned().await;
        self.api_key_acl_runtime_states.write().await.insert(
            api_key_hash.clone(),
            ApiKeyAclRuntimeState::Mutating { api_key_id },
        );
        crate::info_event!("cache.api_key_acl_fence_started", api_key_id = api_key_id,);
        ApiKeyAclMutationFence {
            api_key_id,
            api_key_hash,
            guard,
        }
    }

    pub(crate) async fn finish_api_key_acl_mutation_committed(
        &self,
        fence: ApiKeyAclMutationFence,
        updated_at: i64,
    ) -> Result<(), CatalogSyncError> {
        let result = self
            .sync_api_key_acl_snapshot(fence.api_key_id, &fence.api_key_hash, true)
            .await;
        match &result {
            Ok(()) => {
                self.api_key_acl_runtime_states
                    .write()
                    .await
                    .remove(&fence.api_key_hash);
                crate::info_event!(
                    "cache.api_key_acl_fence_released",
                    committed = true,
                    api_key_id = fence.api_key_id,
                    updated_at = updated_at,
                );
            }
            Err(error) => {
                self.api_key_acl_runtime_states.write().await.insert(
                    fence.api_key_hash.clone(),
                    ApiKeyAclRuntimeState::Stale {
                        api_key_id: fence.api_key_id,
                        committed_updated_at: Some(updated_at),
                    },
                );
                crate::warn_event!(
                    "cache.api_key_acl_runtime_sync_failed",
                    committed = true,
                    api_key_id = fence.api_key_id,
                    updated_at = updated_at,
                    failure_stage = error.stage.as_str(),
                    error = error.source.to_string(),
                );
            }
        }
        drop(fence.guard);
        result
    }

    pub(crate) async fn finish_api_key_acl_mutation_uncommitted(
        &self,
        fence: ApiKeyAclMutationFence,
    ) -> Result<(), CatalogSyncError> {
        let result = self
            .sync_api_key_acl_snapshot(fence.api_key_id, &fence.api_key_hash, false)
            .await;
        match &result {
            Ok(()) => {
                self.api_key_acl_runtime_states
                    .write()
                    .await
                    .remove(&fence.api_key_hash);
                crate::info_event!(
                    "cache.api_key_acl_fence_released",
                    committed = false,
                    api_key_id = fence.api_key_id,
                );
            }
            Err(error) => {
                self.api_key_acl_runtime_states.write().await.insert(
                    fence.api_key_hash.clone(),
                    ApiKeyAclRuntimeState::Stale {
                        api_key_id: fence.api_key_id,
                        committed_updated_at: None,
                    },
                );
                crate::warn_event!(
                    "cache.api_key_acl_recovery_failed",
                    committed = false,
                    api_key_id = fence.api_key_id,
                    failure_stage = error.stage.as_str(),
                    error = error.source.to_string(),
                );
            }
        }
        drop(fence.guard);
        result
    }

    pub(super) async fn ensure_api_key_acl_trusted(
        &self,
        api_key_hash: &str,
    ) -> Result<(), AppStoreError> {
        let state = self
            .api_key_acl_runtime_states
            .read()
            .await
            .get(api_key_hash)
            .cloned();
        match state {
            None => return Ok(()),
            Some(ApiKeyAclRuntimeState::Mutating { api_key_id }) => {
                return Err(Self::api_key_fail_closed_error(
                    api_key_id,
                    "mutation_in_progress",
                ));
            }
            Some(ApiKeyAclRuntimeState::Stale { .. }) => {}
        }

        let lock = {
            let mut locks = self.api_key_acl_refresh_locks.lock().await;
            Arc::clone(
                locks
                    .entry(api_key_hash.to_string())
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        let _guard = lock.lock().await;
        let state = self
            .api_key_acl_runtime_states
            .read()
            .await
            .get(api_key_hash)
            .cloned();
        let Some(state) = state else {
            return Ok(());
        };
        let (api_key_id, committed_updated_at) = match state {
            ApiKeyAclRuntimeState::Mutating { api_key_id } => {
                return Err(Self::api_key_fail_closed_error(
                    api_key_id,
                    "mutation_in_progress",
                ));
            }
            ApiKeyAclRuntimeState::Stale {
                api_key_id,
                committed_updated_at,
            } => (api_key_id, committed_updated_at),
        };

        match self
            .sync_api_key_acl_snapshot(api_key_id, api_key_hash, committed_updated_at.is_some())
            .await
        {
            Ok(()) => {
                self.api_key_acl_runtime_states
                    .write()
                    .await
                    .remove(api_key_hash);
                crate::info_event!(
                    "cache.api_key_acl_self_healed",
                    api_key_id = api_key_id,
                    committed_updated_at = committed_updated_at,
                );
                Ok(())
            }
            Err(error) => {
                crate::warn_event!(
                    "cache.api_key_acl_self_heal_failed",
                    api_key_id = api_key_id,
                    committed_updated_at = committed_updated_at,
                    failure_stage = error.stage.as_str(),
                    error = error.source.to_string(),
                );
                Err(Self::api_key_fail_closed_error(
                    api_key_id,
                    "self_heal_failed",
                ))
            }
        }
    }

    async fn sync_api_key_acl_snapshot(
        &self,
        api_key_id: i64,
        api_key_hash: &str,
        committed: bool,
    ) -> Result<(), CatalogSyncError> {
        let cache_key = CacheKey::ApiKeyHash(api_key_hash).to_compact_string();
        self.api_key_cache
            .delete(&cache_key)
            .await
            .map_err(|source| CatalogSyncError {
                stage: CatalogSyncStage::Invalidate,
                committed,
                source: source.into(),
            })?;
        let cache_item = match cyder_database::api_key::ApiKeyRepository::get_active_by_hash(
            &self.database,
            api_key_hash,
        )
        .await
        {
            Ok(row) if row.id == api_key_id => Some(self.load_cache_api_key(row).await.map_err(
                |source| CatalogSyncError {
                    stage: CatalogSyncStage::Load,
                    committed,
                    source,
                },
            )?),
            Ok(row) => {
                return Err(CatalogSyncError {
                    stage: CatalogSyncStage::Load,
                    committed,
                    source: AppStoreError::DatabaseError(format!(
                        "API key hash owner changed from {api_key_id} to {}",
                        row.id
                    )),
                });
            }
            Err(PersistenceError::NotFound(_)) => None,
            Err(error) => {
                return Err(CatalogSyncError {
                    stage: CatalogSyncStage::Load,
                    committed,
                    source: AppStoreError::DatabaseError(format!(
                        "failed to reload API key {api_key_id} ACL snapshot: {error:?}"
                    )),
                });
            }
        };
        match cache_item {
            Some(item) => self
                .api_key_cache
                .set_positive(&cache_key, &item)
                .await
                .map_err(|source| CatalogSyncError {
                    stage: CatalogSyncStage::Publish,
                    committed,
                    source: source.into(),
                }),
            None => self
                .api_key_cache
                .set_negative(&cache_key, self.negative_cache_ttl)
                .await
                .map_err(|source| CatalogSyncError {
                    stage: CatalogSyncStage::Publish,
                    committed,
                    source: source.into(),
                }),
        }
    }

    fn api_key_fail_closed_error(api_key_id: i64, reason: &'static str) -> AppStoreError {
        AppStoreError::CacheError(format!(
            "API key {api_key_id} ACL snapshot is fail-closed ({reason})"
        ))
    }

    #[cfg(test)]
    pub(crate) async fn logical_trust_state_for_test(&self) -> &'static str {
        match &*self.logical_catalog_runtime_state.read().await {
            LogicalCatalogRuntimeState::Trusted(_) => "trusted",
            LogicalCatalogRuntimeState::Mutating => "mutating",
            LogicalCatalogRuntimeState::Stale { .. } => "stale",
        }
    }

    #[cfg(test)]
    pub(crate) async fn api_key_acl_trust_state_for_test(
        &self,
        api_key_hash: &str,
    ) -> &'static str {
        match self
            .api_key_acl_runtime_states
            .read()
            .await
            .get(api_key_hash)
        {
            None => "trusted",
            Some(ApiKeyAclRuntimeState::Mutating { .. }) => "mutating",
            Some(ApiKeyAclRuntimeState::Stale { .. }) => "stale",
        }
    }
}
