use super::*;

impl CatalogService {
    pub(super) async fn get_or_load<T, F, Fut>(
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

    async fn prepare_pricing_caches(&self) -> Result<bool, AppStoreError> {
        use std::sync::atomic::Ordering;
        let generation = self.pricing_generation();
        if self.pricing_cache_generation.load(Ordering::Acquire) == generation {
            return Ok(true);
        }
        // An uncertain write also expires cached prices; failed eviction uses DB reads.
        self.pricing_adjustment_timeline_cache.clear().await?;
        self.rate_card_timeline_cache.clear().await?;
        self.published_rate_card_version_cache.clear().await?;
        if self.pricing_generation() != generation {
            return Ok(false);
        }
        self.pricing_cache_generation
            .store(generation, Ordering::Release);
        Ok(true)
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
        let _pricing_guard = self.lock_pricing_dispatch().await;
        let ready = match self.prepare_pricing_caches().await {
            Ok(ready) => ready,
            Err(_error) => {
                crate::warn_event!("cache.catalog.timeline_read_failed", cache = cache_name);
                false
            }
        };
        if !ready {
            return loader().await.map(|value| value.map(Arc::new));
        }
        match cache.get_entry(key).await {
            Ok(Some(entry)) => {
                return match &*entry {
                    CacheEntry::Positive(value) => Ok(Some(value.clone())),
                    CacheEntry::Negative => Ok(None),
                };
            }
            Ok(None) => {}
            Err(_error) => {
                crate::warn_event!("cache.catalog.timeline_read_failed", cache = cache_name,);
            }
        }

        let loaded = loader().await?;
        match loaded {
            Some(item) => {
                if let Err(_error) = cache.set_positive(key, &item).await {
                    crate::warn_event!("cache.catalog.timeline_write_failed", cache = cache_name,);
                }
                Ok(Some(Arc::new(item)))
            }
            None => {
                if let Err(_error) = cache.set_negative(key, self.negative_cache_ttl).await {
                    crate::warn_event!(
                        "cache.catalog.timeline_negative_write_failed",
                        cache = cache_name,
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
                let aggregate =
                    match cyder_database::catalog::rate_card::RateCardPricingRepository::get(
                        &self.database,
                        rate_card_id,
                        chrono::Utc::now().timestamp_millis(),
                    )
                    .await
                    {
                        Ok(aggregate) => aggregate,
                        Err(cyder_database::catalog::CatalogPersistenceError::Persistence(
                            PersistenceError::NotFound(_),
                        )) => return Ok(None),
                        Err(error) => {
                            return Err(AppStoreError::DatabaseError(format!(
                                "failed to load Rate Card {rate_card_id} timeline: {error:?}"
                            )));
                        }
                    };
                let mut versions = aggregate
                    .versions
                    .iter()
                    .filter(|version| version.cancelled_at.is_none())
                    .map(|version| CachePublishedVersionRef {
                        version_id: version.id,
                        revision: aggregate.root.revision,
                        effective_from: version.effective_from,
                    })
                    .collect::<Vec<_>>();
                versions.sort_by_key(|version| (version.effective_from, version.version_id));
                Ok(Some(CacheRateCardTimeline {
                    rate_card_id,
                    billing_scene: crate::service::cache::types::billing_scene_name(
                        aggregate.root.scene,
                    )
                    .to_string(),
                    currency_code: aggregate.root.currency_code.as_str().to_string(),
                    versions,
                }))
            },
        )
        .await
    }

    pub async fn get_pricing_adjustment_timeline(
        &self,
        model_id: i64,
    ) -> Result<Option<Arc<CachePricingAdjustmentTimeline>>, AppStoreError> {
        let cache_key = CacheKey::PricingAdjustmentTimeline(model_id).to_compact_string();
        self.get_or_load_catalog_timeline(
            &self.pricing_adjustment_timeline_cache,
            &cache_key,
            "pricing_adjustment_timeline",
            || async {
                let rows = CatalogRepository::list_adjustments(&self.database, Some(model_id))
                    .await
                    .map_err(|error| {
                        AppStoreError::DatabaseError(format!(
                            "failed to load Pricing Adjustment timeline for Model {model_id}: {error}"
                        ))
                    })?;
                if rows.is_empty() {
                    return Ok(None);
                }
                Ok(Some(CachePricingAdjustmentTimeline {
                    model_id,
                    entries: rows
                        .into_iter()
                        .map(|row| CachePricingAdjustmentEntry {
                            id: row.id,
                            model_id: row.model_id,
                            name: row.name,
                            description: row.description,
                            factor_permille: row.factor_permille,
                            starts_at: row.starts_at,
                            ends_at: row.ends_at,
                            stopped_at: row.stopped_at,
                            created_at: row.created_at,
                        })
                        .collect(),
                }))
            },
        )
        .await
    }

    pub async fn invalidate_pricing_adjustment_timeline(
        &self,
        model_id: i64,
    ) -> Result<(), AppStoreError> {
        self.pricing_adjustment_timeline_cache
            .delete(&CacheKey::PricingAdjustmentTimeline(model_id).to_compact_string())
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
                match cyder_database::catalog::rate_card::RateCardPricingRepository::get_version(
                    &self.database,
                    version_id,
                    chrono::Utc::now().timestamp_millis(),
                )
                .await
                {
                    Ok((root, version)) if version.cancelled_at.is_none() => Ok(Some(
                        CachePublishedVersionSnapshot::from_persisted(&root, &version),
                    )),
                    Ok(_) => Ok(None),
                    Err(cyder_database::catalog::CatalogPersistenceError::Persistence(
                        PersistenceError::NotFound(_),
                    )) => Ok(None),
                    Err(error) => Err(AppStoreError::DatabaseError(format!(
                        "failed to load Rate Card version {version_id}: {error:?}"
                    ))),
                }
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
                    cyder_domain::cost::rate_card::PublishedVersionResolutionError::NoEffectiveVersion {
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
}
