use super::*;

impl CatalogService {
    /// Returns only the already-published trusted Models Catalog snapshot.
    ///
    /// Static Manager explain paths use this boundary so a read never falls
    /// back to persistence or performs a cache self-heal mid-response.
    pub(crate) async fn trusted_models_catalog_snapshot(
        &self,
    ) -> Result<Arc<CacheModelsCatalog>, AppStoreError> {
        match self.models_catalog_runtime_state.read().await.clone() {
            ModelsCatalogRuntimeState::Trusted(snapshot) => Ok(snapshot),
            ModelsCatalogRuntimeState::Mutating => Err(Self::models_catalog_fail_closed_error(
                "mutation_in_progress",
            )),
            ModelsCatalogRuntimeState::Stale { .. } => {
                Err(Self::models_catalog_fail_closed_error("stale"))
            }
        }
    }

    /// Looks up an API key only in the already-published read-only explain
    /// catalog. This never self-heals or falls back to persistence.
    pub(crate) async fn trusted_availability_api_key_snapshot(
        &self,
        api_key_id: i64,
    ) -> Result<Option<Arc<CacheApiKey>>, AppStoreError> {
        let snapshot = match self
            .availability_api_key_catalog_runtime_state
            .read()
            .await
            .clone()
        {
            AvailabilityApiKeyCatalogRuntimeState::Trusted(snapshot) => snapshot,
            AvailabilityApiKeyCatalogRuntimeState::Stale => {
                return Err(AppStoreError::CacheError(
                    "Availability API Key Catalog is fail-closed (stale)".to_string(),
                ));
            }
        };
        let Some(api_key) = snapshot.get(&api_key_id).cloned() else {
            return Ok(None);
        };
        match self
            .api_key_snapshot_runtime_states
            .read()
            .await
            .get(&api_key.api_key_hash)
            .cloned()
        {
            None => Ok(Some(api_key)),
            Some(ApiKeySnapshotRuntimeState::Mutating { .. }) => Err(
                Self::api_key_fail_closed_error(api_key_id, "mutation_in_progress"),
            ),
            Some(ApiKeySnapshotRuntimeState::Stale { .. }) => {
                Err(Self::api_key_fail_closed_error(api_key_id, "stale"))
            }
        }
    }

    pub(super) async fn publish_availability_api_key_snapshot(
        &self,
        api_key_id: i64,
        api_key: Option<CacheApiKey>,
    ) {
        let mut state = self
            .availability_api_key_catalog_runtime_state
            .write()
            .await;
        let AvailabilityApiKeyCatalogRuntimeState::Trusted(current) = &*state else {
            return;
        };
        let mut next = (**current).clone();
        match api_key {
            Some(api_key) => {
                next.insert(api_key_id, Arc::new(api_key));
            }
            None => {
                next.remove(&api_key_id);
            }
        }
        *state = AvailabilityApiKeyCatalogRuntimeState::Trusted(Arc::new(next));
    }

    pub(crate) async fn begin_lifecycle_key_coordination(
        &self,
    ) -> tokio::sync::OwnedMutexGuard<()> {
        Arc::clone(&self.lifecycle_key_coordination_lock)
            .lock_owned()
            .await
    }

    pub async fn get_models_catalog(&self) -> Result<Arc<CacheModelsCatalog>, AppStoreError> {
        let previously_committed_resource =
            match self.models_catalog_runtime_state.read().await.clone() {
                ModelsCatalogRuntimeState::Trusted(snapshot) => return Ok(snapshot),
                ModelsCatalogRuntimeState::Mutating => {
                    return Err(Self::models_catalog_fail_closed_error(
                        "mutation_in_progress",
                    ));
                }
                ModelsCatalogRuntimeState::Stale { committed_resource } => committed_resource,
            };

        let _refresh_guard = self.models_catalog_refresh_lock.lock().await;
        let committed_resource = match self.models_catalog_runtime_state.read().await.clone() {
            ModelsCatalogRuntimeState::Trusted(snapshot) => return Ok(snapshot),
            ModelsCatalogRuntimeState::Mutating => {
                return Err(Self::models_catalog_fail_closed_error(
                    "mutation_in_progress",
                ));
            }
            ModelsCatalogRuntimeState::Stale { committed_resource } => {
                committed_resource.or(previously_committed_resource)
            }
        };

        match self.sync_models_catalog(false).await {
            Ok(snapshot) => {
                *self.models_catalog_runtime_state.write().await =
                    ModelsCatalogRuntimeState::Trusted(Arc::clone(&snapshot));
                crate::info_event!(
                    "cache.models_catalog_self_healed",
                    provider_count = snapshot.providers.len(),
                    model_count = snapshot.models.len(),
                    logical_model_count = snapshot.logical_models.len(),
                );
                Ok(snapshot)
            }
            Err(error) => {
                *self.models_catalog_runtime_state.write().await =
                    ModelsCatalogRuntimeState::Stale {
                        committed_resource: committed_resource.clone(),
                    };
                crate::warn_event!(
                    "cache.models_catalog_self_heal_failed",
                    committed = committed_resource.is_some(),
                    resource_kind = committed_resource.as_ref().map(|value| value.resource_kind),
                    resource_id = committed_resource.as_ref().map(|value| value.resource_id),
                    revision = committed_resource.as_ref().and_then(|value| value.revision),
                    failure_stage = error.stage.as_str(),
                );
                Err(Self::models_catalog_fail_closed_error("self_heal_failed"))
            }
        }
    }

    pub async fn get_logical_models(&self) -> Result<Arc<Vec<CacheLogicalModel>>, AppStoreError> {
        Ok(Arc::new(
            self.get_models_catalog().await?.logical_models.clone(),
        ))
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

    pub(crate) async fn begin_models_catalog_mutation(&self) -> ModelsCatalogMutationFence {
        let guard = Arc::clone(&self.models_catalog_refresh_lock)
            .lock_owned()
            .await;
        let previous_state = self.models_catalog_runtime_state.read().await.clone();
        *self.models_catalog_runtime_state.write().await = ModelsCatalogRuntimeState::Mutating;
        crate::info_event!("cache.models_catalog_fence_started");
        ModelsCatalogMutationFence {
            previous_state,
            guard,
        }
    }

    pub(crate) async fn finish_models_catalog_mutation_noop(
        &self,
        fence: ModelsCatalogMutationFence,
    ) {
        *self.models_catalog_runtime_state.write().await = fence.previous_state;
        crate::info_event!(
            "cache.models_catalog_fence_released",
            committed = false,
            changed = false,
        );
        drop(fence.guard);
    }

    pub(crate) async fn finish_models_catalog_mutation_committed(
        &self,
        fence: ModelsCatalogMutationFence,
        committed_resource: ModelsCatalogCommittedResource,
    ) -> Result<(), CatalogSyncError> {
        let prepared = self
            .prepare_models_catalog_mutation_committed(committed_resource)
            .await;
        self.finish_prepared_models_catalog_mutation(fence, prepared)
            .await
    }

    pub(crate) async fn prepare_models_catalog_mutation_committed(
        &self,
        committed_resource: ModelsCatalogCommittedResource,
    ) -> PreparedModelsCatalogCommit {
        #[cfg(feature = "test-support")]
        if self
            .models_catalog_sync_failure_once
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return PreparedModelsCatalogCommit {
                snapshot: None,
                committed_resource,
                error: Some(CatalogSyncError {
                    stage: CatalogSyncStage::Load,
                    committed: true,
                    source: AppStoreError::CacheError("controlled catalog sync failure".into()),
                }),
            };
        }
        match self.sync_models_catalog(true).await {
            Ok(snapshot) => PreparedModelsCatalogCommit {
                snapshot: Some(snapshot),
                committed_resource,
                error: None,
            },
            Err(error) => PreparedModelsCatalogCommit {
                snapshot: None,
                committed_resource,
                error: Some(error),
            },
        }
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn fail_models_catalog_sync_once_for_test(&self) {
        self.models_catalog_sync_failure_once
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub(crate) async fn finish_prepared_models_catalog_mutation(
        &self,
        fence: ModelsCatalogMutationFence,
        prepared: PreparedModelsCatalogCommit,
    ) -> Result<(), CatalogSyncError> {
        let PreparedModelsCatalogCommit {
            snapshot,
            committed_resource,
            error,
        } = prepared;
        let result = match (snapshot, error) {
            (Some(snapshot), None) => {
                *self.models_catalog_runtime_state.write().await =
                    ModelsCatalogRuntimeState::Trusted(Arc::clone(&snapshot));
                crate::info_event!(
                    "cache.models_catalog_fence_released",
                    committed = true,
                    resource_kind = committed_resource.resource_kind,
                    resource_id = committed_resource.resource_id,
                    revision = committed_resource.revision,
                    provider_count = snapshot.providers.len(),
                    model_count = snapshot.models.len(),
                    logical_model_count = snapshot.logical_models.len(),
                );
                Ok(())
            }
            (None, Some(error)) => {
                *self.models_catalog_runtime_state.write().await =
                    ModelsCatalogRuntimeState::Stale {
                        committed_resource: Some(committed_resource.clone()),
                    };
                crate::warn_event!(
                    "cache.models_catalog_runtime_sync_failed",
                    committed = true,
                    resource_kind = committed_resource.resource_kind,
                    resource_id = committed_resource.resource_id,
                    revision = committed_resource.revision,
                    failure_stage = error.stage.as_str(),
                );
                Err(error)
            }
            _ => unreachable!("prepared Models Catalog commit must contain a snapshot or error"),
        };
        drop(fence.guard);
        result
    }

    pub(crate) async fn finish_models_catalog_mutation_uncommitted(
        &self,
        fence: ModelsCatalogMutationFence,
    ) -> Result<(), CatalogSyncError> {
        let result = self.sync_models_catalog(false).await;
        match &result {
            Ok(snapshot) => {
                *self.models_catalog_runtime_state.write().await =
                    ModelsCatalogRuntimeState::Trusted(Arc::clone(snapshot));
                crate::info_event!(
                    "cache.models_catalog_fence_released",
                    committed = false,
                    provider_count = snapshot.providers.len(),
                    model_count = snapshot.models.len(),
                    logical_model_count = snapshot.logical_models.len(),
                );
            }
            Err(error) => {
                *self.models_catalog_runtime_state.write().await =
                    ModelsCatalogRuntimeState::Stale {
                        committed_resource: None,
                    };
                crate::warn_event!(
                    "cache.models_catalog_recovery_failed",
                    committed = false,
                    failure_stage = error.stage.as_str(),
                );
            }
        }
        drop(fence.guard);
        result.map(|_| ())
    }

    async fn sync_models_catalog(
        &self,
        committed: bool,
    ) -> Result<Arc<CacheModelsCatalog>, CatalogSyncError> {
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
        self.models_catalog_cache
            .set_positive(&cache_key, &catalog)
            .await
            .map_err(|source| CatalogSyncError {
                stage: CatalogSyncStage::Publish,
                committed,
                source: source.into(),
            })?;
        Ok(Arc::new(catalog))
    }

    fn models_catalog_fail_closed_error(reason: &'static str) -> AppStoreError {
        AppStoreError::CacheError(format!("Models Catalog is fail-closed ({reason})"))
    }

    pub(crate) async fn begin_api_key_snapshot_mutation(
        &self,
        api_key_id: i64,
        api_key_hash: &str,
    ) -> ApiKeySnapshotMutationFence {
        let api_key_hash = api_key_hash.to_string();
        let lock = {
            let mut locks = self.api_key_snapshot_refresh_locks.lock().await;
            Arc::clone(
                locks
                    .entry(api_key_hash.clone())
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        let guard = lock.lock_owned().await;
        let previous_state = self.api_key_snapshot_runtime_states.write().await.insert(
            api_key_hash.clone(),
            ApiKeySnapshotRuntimeState::Mutating { api_key_id },
        );
        #[cfg(test)]
        self.api_key_snapshot_fence_order
            .lock()
            .expect("API key snapshot fence order trace should lock")
            .push(api_key_id);
        crate::info_event!(
            "cache.api_key_snapshot_fence_started",
            api_key_id = api_key_id,
        );
        ApiKeySnapshotMutationFence {
            api_key_id,
            api_key_hash,
            previous_state,
            guard,
        }
    }

    pub(crate) async fn begin_api_key_snapshot_mutations(
        &self,
        mut targets: Vec<ApiKeySnapshotMutationTarget>,
    ) -> Result<ApiKeySnapshotMutationFenceSet, AppStoreError> {
        targets.sort_by(|left, right| {
            left.api_key_hash
                .as_bytes()
                .cmp(right.api_key_hash.as_bytes())
                .then_with(|| left.api_key_id.cmp(&right.api_key_id))
        });
        let mut seen_ids = HashSet::with_capacity(targets.len());
        let mut seen_hashes = HashSet::with_capacity(targets.len());
        for target in &targets {
            if target.api_key_id <= 0
                || target.api_key_hash.is_empty()
                || !seen_ids.insert(target.api_key_id)
                || !seen_hashes.insert(target.api_key_hash.clone())
            {
                return Err(AppStoreError::DatabaseError(
                    "invalid or duplicate API key snapshot mutation target".to_string(),
                ));
            }
        }

        let mut fences = Vec::with_capacity(targets.len());
        for target in targets {
            fences.push(
                self.begin_api_key_snapshot_mutation(target.api_key_id, &target.api_key_hash)
                    .await,
            );
        }
        Ok(ApiKeySnapshotMutationFenceSet { fences })
    }

    pub(crate) async fn finish_api_key_snapshot_mutations_committed(
        &self,
        fences: ApiKeySnapshotMutationFenceSet,
        committed_at: i64,
    ) -> Vec<ApiKeySnapshotSyncFailure> {
        let mut failures = Vec::new();
        for fence in fences.fences {
            let api_key_id = fence.api_key_id;
            if let Err(error) = self
                .finish_api_key_snapshot_mutation_committed(fence, committed_at)
                .await
            {
                failures.push(ApiKeySnapshotSyncFailure { api_key_id, error });
            }
        }
        failures
    }

    pub(crate) async fn finish_api_key_snapshot_mutations_uncommitted(
        &self,
        fences: ApiKeySnapshotMutationFenceSet,
    ) -> Vec<ApiKeySnapshotSyncFailure> {
        let mut failures = Vec::new();
        for fence in fences.fences {
            let api_key_id = fence.api_key_id;
            if let Err(error) = self
                .finish_api_key_snapshot_mutation_uncommitted(fence)
                .await
            {
                failures.push(ApiKeySnapshotSyncFailure { api_key_id, error });
            }
        }
        failures
    }

    pub(crate) async fn finish_api_key_snapshot_mutations_noop(
        &self,
        fences: ApiKeySnapshotMutationFenceSet,
    ) {
        for fence in fences.fences {
            self.finish_api_key_snapshot_mutation_noop(fence).await;
        }
    }

    pub(crate) async fn finish_api_key_snapshot_mutation_noop(
        &self,
        fence: ApiKeySnapshotMutationFence,
    ) {
        match fence.previous_state {
            Some(previous_state) => {
                self.api_key_snapshot_runtime_states
                    .write()
                    .await
                    .insert(fence.api_key_hash.clone(), previous_state);
            }
            None => {
                self.api_key_snapshot_runtime_states
                    .write()
                    .await
                    .remove(&fence.api_key_hash);
            }
        }
        crate::info_event!(
            "cache.api_key_snapshot_fence_released",
            committed = false,
            changed = false,
            api_key_id = fence.api_key_id,
        );
        drop(fence.guard);
    }

    pub(crate) async fn finish_api_key_snapshot_mutation_committed(
        &self,
        fence: ApiKeySnapshotMutationFence,
        updated_at: i64,
    ) -> Result<(), CatalogSyncError> {
        let result = self
            .sync_api_key_snapshot(fence.api_key_id, &fence.api_key_hash, true)
            .await;
        match &result {
            Ok(()) => {
                self.api_key_snapshot_runtime_states
                    .write()
                    .await
                    .remove(&fence.api_key_hash);
                crate::info_event!(
                    "cache.api_key_snapshot_fence_released",
                    committed = true,
                    api_key_id = fence.api_key_id,
                    updated_at = updated_at,
                );
            }
            Err(error) => {
                self.api_key_snapshot_runtime_states.write().await.insert(
                    fence.api_key_hash.clone(),
                    ApiKeySnapshotRuntimeState::Stale {
                        api_key_id: fence.api_key_id,
                        committed_updated_at: Some(updated_at),
                    },
                );
                crate::warn_event!(
                    "cache.api_key_snapshot_runtime_sync_failed",
                    committed = true,
                    api_key_id = fence.api_key_id,
                    updated_at = updated_at,
                    failure_stage = error.stage.as_str(),
                );
            }
        }
        drop(fence.guard);
        result
    }

    pub(crate) async fn finish_api_key_snapshot_mutation_uncommitted(
        &self,
        fence: ApiKeySnapshotMutationFence,
    ) -> Result<(), CatalogSyncError> {
        let result = self
            .sync_api_key_snapshot(fence.api_key_id, &fence.api_key_hash, false)
            .await;
        match &result {
            Ok(()) => {
                self.api_key_snapshot_runtime_states
                    .write()
                    .await
                    .remove(&fence.api_key_hash);
                crate::info_event!(
                    "cache.api_key_snapshot_fence_released",
                    committed = false,
                    api_key_id = fence.api_key_id,
                );
            }
            Err(error) => {
                self.api_key_snapshot_runtime_states.write().await.insert(
                    fence.api_key_hash.clone(),
                    ApiKeySnapshotRuntimeState::Stale {
                        api_key_id: fence.api_key_id,
                        committed_updated_at: None,
                    },
                );
                crate::warn_event!(
                    "cache.api_key_snapshot_recovery_failed",
                    committed = false,
                    api_key_id = fence.api_key_id,
                    failure_stage = error.stage.as_str(),
                );
            }
        }
        drop(fence.guard);
        result
    }

    pub(super) async fn ensure_api_key_snapshot_trusted(
        &self,
        api_key_hash: &str,
    ) -> Result<(), AppStoreError> {
        let state = self
            .api_key_snapshot_runtime_states
            .read()
            .await
            .get(api_key_hash)
            .cloned();
        match state {
            None => return Ok(()),
            Some(ApiKeySnapshotRuntimeState::Mutating { api_key_id }) => {
                return Err(Self::api_key_fail_closed_error(
                    api_key_id,
                    "mutation_in_progress",
                ));
            }
            Some(ApiKeySnapshotRuntimeState::Stale { .. }) => {}
        }

        let lock = {
            let mut locks = self.api_key_snapshot_refresh_locks.lock().await;
            Arc::clone(
                locks
                    .entry(api_key_hash.to_string())
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        let _guard = lock.lock().await;
        let state = self
            .api_key_snapshot_runtime_states
            .read()
            .await
            .get(api_key_hash)
            .cloned();
        let Some(state) = state else {
            return Ok(());
        };
        let (api_key_id, committed_updated_at) = match state {
            ApiKeySnapshotRuntimeState::Mutating { api_key_id } => {
                return Err(Self::api_key_fail_closed_error(
                    api_key_id,
                    "mutation_in_progress",
                ));
            }
            ApiKeySnapshotRuntimeState::Stale {
                api_key_id,
                committed_updated_at,
            } => (api_key_id, committed_updated_at),
        };

        match self
            .sync_api_key_snapshot(api_key_id, api_key_hash, committed_updated_at.is_some())
            .await
        {
            Ok(()) => {
                self.api_key_snapshot_runtime_states
                    .write()
                    .await
                    .remove(api_key_hash);
                crate::info_event!(
                    "cache.api_key_snapshot_self_healed",
                    api_key_id = api_key_id,
                    committed_updated_at = committed_updated_at,
                );
                Ok(())
            }
            Err(error) => {
                crate::warn_event!(
                    "cache.api_key_snapshot_self_heal_failed",
                    api_key_id = api_key_id,
                    committed_updated_at = committed_updated_at,
                    failure_stage = error.stage.as_str(),
                );
                Err(Self::api_key_fail_closed_error(
                    api_key_id,
                    "self_heal_failed",
                ))
            }
        }
    }

    async fn sync_api_key_snapshot(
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
        let cache_item = match cyder_database::api_key::ApiKeyRepository::get_by_hash(
            &self.database,
            api_key_hash,
        )
        .await
        {
            Ok(Some(row)) if row.id == api_key_id => Some(
                self.load_cache_api_key(row)
                    .await
                    .map_err(|source| CatalogSyncError {
                        stage: CatalogSyncStage::Load,
                        committed,
                        source,
                    })?,
            ),
            Ok(Some(row)) => {
                return Err(CatalogSyncError {
                    stage: CatalogSyncStage::Load,
                    committed,
                    source: AppStoreError::DatabaseError(format!(
                        "API key hash owner changed from {api_key_id} to {}",
                        row.id
                    )),
                });
            }
            Ok(None) | Err(PersistenceError::NotFound(_)) => None,
            Err(error) => {
                return Err(CatalogSyncError {
                    stage: CatalogSyncStage::Load,
                    committed,
                    source: AppStoreError::DatabaseError(format!(
                        "failed to reload API key {api_key_id} snapshot: {error:?}"
                    )),
                });
            }
        };
        let now_ms = chrono::Utc::now().timestamp_millis();
        let publish_result = match cache_item.as_ref() {
            Some(item) if item.is_active_at(now_ms) => {
                self.api_key_cache.set_positive(&cache_key, item).await
            }
            Some(_) | None => {
                self.api_key_cache
                    .set_negative(&cache_key, self.negative_cache_ttl)
                    .await
            }
        };
        publish_result.map_err(|source| CatalogSyncError {
            stage: CatalogSyncStage::Publish,
            committed,
            source: source.into(),
        })?;
        self.publish_availability_api_key_snapshot(api_key_id, cache_item)
            .await;
        Ok(())
    }

    fn api_key_fail_closed_error(api_key_id: i64, reason: &'static str) -> AppStoreError {
        AppStoreError::CacheError(format!(
            "API key {api_key_id} snapshot is fail-closed ({reason})"
        ))
    }

    #[cfg(test)]
    pub(crate) async fn models_catalog_trust_state_for_test(&self) -> &'static str {
        match &*self.models_catalog_runtime_state.read().await {
            ModelsCatalogRuntimeState::Trusted(_) => "trusted",
            ModelsCatalogRuntimeState::Mutating => "mutating",
            ModelsCatalogRuntimeState::Stale { .. } => "stale",
        }
    }

    #[cfg(test)]
    pub(crate) async fn install_models_catalog_snapshot_for_test(
        &self,
        snapshot: CacheModelsCatalog,
    ) {
        *self.models_catalog_runtime_state.write().await =
            ModelsCatalogRuntimeState::Trusted(Arc::new(snapshot));
    }

    #[cfg(test)]
    pub(crate) async fn api_key_snapshot_trust_state_for_test(
        &self,
        api_key_hash: &str,
    ) -> &'static str {
        match self
            .api_key_snapshot_runtime_states
            .read()
            .await
            .get(api_key_hash)
        {
            None => "trusted",
            Some(ApiKeySnapshotRuntimeState::Mutating { .. }) => "mutating",
            Some(ApiKeySnapshotRuntimeState::Stale { .. }) => "stale",
        }
    }

    #[cfg(test)]
    pub(crate) fn drain_api_key_snapshot_fence_order_for_test(&self) -> Vec<i64> {
        let mut order = self
            .api_key_snapshot_fence_order
            .lock()
            .expect("API key snapshot fence order trace should lock");
        std::mem::take(&mut *order)
    }
}
