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
                        version.state == crate::domain::cost::rate_card::VersionState::Published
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
                        crate::domain::cost::rate_card::CardState::Active => "ACTIVE",
                        crate::domain::cost::rate_card::CardState::Archived => "ARCHIVED",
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
        target: crate::domain::cost::promotion::PromotionTarget,
    ) -> Result<Option<Arc<CachePromotionTimeline>>, AppStoreError> {
        let (scope, target_id) = match target {
            crate::domain::cost::promotion::PromotionTarget::Provider { provider_id } => {
                ("PROVIDER", provider_id)
            }
            crate::domain::cost::promotion::PromotionTarget::Model { model_id } => {
                ("MODEL", model_id)
            }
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
        let provider_target =
            crate::domain::cost::promotion::PromotionTarget::provider(provider_id)
                .map_err(|error| AppStoreError::DatabaseError(error.to_string()))?;
        let model_target = crate::domain::cost::promotion::PromotionTarget::model(model_id)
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
        target: crate::domain::cost::promotion::PromotionTarget,
    ) -> Result<(), AppStoreError> {
        let (scope, target_id) = match target {
            crate::domain::cost::promotion::PromotionTarget::Provider { provider_id } => {
                ("PROVIDER", provider_id)
            }
            crate::domain::cost::promotion::PromotionTarget::Model { model_id } => {
                ("MODEL", model_id)
            }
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
                    crate::domain::cost::rate_card::PublishedVersionResolutionError::NoEffectiveVersion {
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
