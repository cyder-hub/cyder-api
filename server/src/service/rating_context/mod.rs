use crate::service::catalog::CatalogService;
use std::borrow::Cow;

pub(crate) mod accounting;
mod price;
pub(crate) mod wire;
#[cfg(test)]
use cyder_database::catalog::CatalogRepository;
pub(crate) use price::*;

use cyder_domain::{
    cost::{pricing_adjustment::PricingAdjustment, rate_card::PublishedVersionResolutionError},
    usage::observation::UsageComponentIdentity,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RatingContextFailureKind {
    MissingEffectiveRateCardVersion,
    RateCardStore,
    InvalidRateCardSnapshot,
    BillingSceneMismatch,
    PricingAdjustmentStore,
    ScheduleUnavailable,
    MissingEffectiveScheduleVersion,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ValuationPriceFailure {
    pub(crate) kind: RatingContextFailureKind,
    pub(crate) valid_until: Option<i64>,
}

pub(crate) struct ValuationPriceResolution {
    pub(crate) price: FrozenValuationPrice,
    pub(crate) valid_until: Option<i64>,
}

pub(crate) async fn resolve_valuation_price(
    catalog: &CatalogService,
    database: &cyder_database::runtime::DatabaseRuntime,
    identity: &UsageComponentIdentity,
    rate_card_id: i64,
    pricing_at: i64,
) -> Result<ValuationPriceResolution, ValuationPriceFailure> {
    resolve_valuation_price_inner(
        catalog,
        database,
        identity.scene,
        identity.model_id,
        rate_card_id,
        pricing_at,
        None,
    )
    .await
}

pub(crate) async fn resolve_valuation_price_from_adjustments(
    catalog: &CatalogService,
    database: &cyder_database::runtime::DatabaseRuntime,
    identity: &UsageComponentIdentity,
    rate_card_id: i64,
    pricing_at: i64,
    adjustments: &[PricingAdjustment],
) -> Result<ValuationPriceResolution, ValuationPriceFailure> {
    resolve_valuation_price_inner(
        catalog,
        database,
        identity.scene,
        identity.model_id,
        rate_card_id,
        pricing_at,
        Some(adjustments),
    )
    .await
}

pub(crate) async fn resolve_valuation_price_for_model(
    catalog: &CatalogService,
    database: &cyder_database::runtime::DatabaseRuntime,
    scene: cyder_domain::model::BillingScene,
    model_id: i64,
    rate_card_id: i64,
    pricing_at: i64,
) -> Result<ValuationPriceResolution, ValuationPriceFailure> {
    resolve_valuation_price_inner(
        catalog,
        database,
        scene,
        model_id,
        rate_card_id,
        pricing_at,
        None,
    )
    .await
}

/// Shared immutable schedule selection for current pricing.
pub(crate) async fn resolve_price_schedule(
    catalog: &CatalogService,
    schedule_id: i64,
    pricing_at: i64,
) -> Result<
    (
        cyder_domain::cost::pricing_schedule::PricingScheduleVersion,
        i64,
    ),
    ValuationPriceFailure,
> {
    let (timeline, _) = catalog
        .get_pricing_schedule_timeline(schedule_id, pricing_at)
        .await
        .map_err(|_| ValuationPriceFailure {
            kind: RatingContextFailureKind::ScheduleUnavailable,
            valid_until: None,
        })?;
    let next = timeline
        .versions
        .iter()
        .filter(|v| v.cancelled_at.is_none() && v.effective_from > pricing_at)
        .map(|v| v.effective_from)
        .min();
    let version = timeline
        .effective_version(pricing_at)
        .map_err(|_| ValuationPriceFailure {
            kind: RatingContextFailureKind::MissingEffectiveScheduleVersion,
            valid_until: next,
        })?
        .clone();
    let boundary = timeline
        .next_safe_boundary(pricing_at)
        .map_err(|_| ValuationPriceFailure {
            kind: RatingContextFailureKind::ScheduleUnavailable,
            valid_until: next,
        })?;
    Ok((version, next.map_or(boundary, |value| value.min(boundary))))
}

async fn resolve_valuation_price_inner(
    catalog: &CatalogService,
    _database: &cyder_database::runtime::DatabaseRuntime,
    scene: cyder_domain::model::BillingScene,
    model_id: i64,
    rate_card_id: i64,
    pricing_at: i64,
    supplied_adjustments: Option<&[PricingAdjustment]>,
) -> Result<ValuationPriceResolution, ValuationPriceFailure> {
    let timeline = catalog
        .get_rate_card_timeline(rate_card_id)
        .await
        .map_err(|_| ValuationPriceFailure {
            kind: RatingContextFailureKind::RateCardStore,
            valid_until: None,
        })?
        .ok_or(ValuationPriceFailure {
            kind: RatingContextFailureKind::RateCardStore,
            valid_until: None,
        })?;
    let mut valid_until = timeline
        .versions
        .iter()
        .map(|v| v.effective_from)
        .filter(|at| *at > pricing_at)
        .min();
    if timeline.rate_card_id != rate_card_id {
        return Err(ValuationPriceFailure {
            kind: RatingContextFailureKind::InvalidRateCardSnapshot,
            valid_until,
        });
    }
    if timeline.billing_scene != crate::service::cache::types::billing_scene_name(scene) {
        return Err(ValuationPriceFailure {
            kind: RatingContextFailureKind::BillingSceneMismatch,
            valid_until,
        });
    }
    let selected = timeline
        .resolve(pricing_at)
        .map_err(|error| ValuationPriceFailure {
            kind: match error {
                PublishedVersionResolutionError::NoEffectiveVersion { .. } => {
                    RatingContextFailureKind::MissingEffectiveRateCardVersion
                }
                PublishedVersionResolutionError::NegativePricingAt => {
                    RatingContextFailureKind::InvalidRateCardSnapshot
                }
            },
            valid_until,
        })?;
    let version = catalog
        .get_published_rate_card_version(selected.version_id)
        .await
        .map_err(|_| ValuationPriceFailure {
            kind: RatingContextFailureKind::RateCardStore,
            valid_until,
        })?
        .ok_or(ValuationPriceFailure {
            kind: RatingContextFailureKind::InvalidRateCardSnapshot,
            valid_until,
        })?;
    if version.rate_card_id != rate_card_id
        || version.version_id != selected.version_id
        || version.effective_from != selected.effective_from
        || version.billing_scene != timeline.billing_scene
        || version.currency_code != timeline.currency_code
    {
        return Err(ValuationPriceFailure {
            kind: RatingContextFailureKind::InvalidRateCardSnapshot,
            valid_until,
        });
    }
    let schedule = if let Some(schedule_id) = version.schedule_id {
        match resolve_price_schedule(catalog, schedule_id, pricing_at).await {
            Ok((schedule, boundary)) => {
                valid_until = Some(valid_until.map_or(boundary, |at| at.min(boundary)));
                Some(schedule)
            }
            Err(failure) => {
                return Err(ValuationPriceFailure {
                    kind: failure.kind,
                    valid_until: valid_until.into_iter().chain(failure.valid_until).min(),
                });
            }
        }
    } else {
        None
    };
    let invalid = || ValuationPriceFailure {
        kind: RatingContextFailureKind::InvalidRateCardSnapshot,
        valid_until,
    };
    let pricing = version
        .as_ref()
        .clone()
        .try_into_rating_snapshot()
        .map_err(|_| invalid())?;
    let rate_card = ResolvedRateCard::try_new(
        rate_card_id,
        version.version_id,
        version.effective_from,
        cyder_domain::cost::rate_card::CurrencyCode::parse(&version.currency_code)
            .map_err(|_| invalid())?,
        pricing,
        schedule.as_ref(),
        scene,
        pricing_at,
    )
    .map_err(|_| invalid())?;
    let adjustments = match supplied_adjustments {
        Some(values) => Cow::Borrowed(values),
        None => {
            let timeline = catalog
                .get_pricing_adjustment_timeline(model_id)
                .await
                .map_err(|_| ValuationPriceFailure {
                    kind: RatingContextFailureKind::PricingAdjustmentStore,
                    valid_until,
                })?;
            if timeline.as_ref().is_some_and(|t| {
                t.model_id != model_id || t.entries.iter().any(|v| v.model_id != model_id)
            }) {
                return Err(ValuationPriceFailure {
                    kind: RatingContextFailureKind::PricingAdjustmentStore,
                    valid_until,
                });
            }
            Cow::Owned(
                timeline
                    .into_iter()
                    .flat_map(|t| t.entries.clone())
                    .map(|v| PricingAdjustment {
                        id: v.id,
                        model_id: v.model_id,
                        name: v.name,
                        description: v.description,
                        factor_permille: v.factor_permille,
                        starts_at: v.starts_at,
                        ends_at: v.ends_at,
                        stopped_at: v.stopped_at,
                        created_at: v.created_at,
                    })
                    .collect(),
            )
        }
    };
    let next_adjustment = adjustments
        .iter()
        .flat_map(|v| [v.starts_at, v.stopped_at.unwrap_or(v.ends_at)])
        .filter(|at| *at > pricing_at)
        .min();
    valid_until = valid_until.into_iter().chain(next_adjustment).min();
    let effective = adjustments
        .iter()
        .filter(|v| {
            v.model_id == model_id
                && v.starts_at <= pricing_at
                && pricing_at < v.stopped_at.unwrap_or(v.ends_at)
        })
        .collect::<Vec<_>>();
    if effective.len() > 1 {
        return Err(ValuationPriceFailure {
            kind: RatingContextFailureKind::PricingAdjustmentStore,
            valid_until,
        });
    }
    let adjustment = effective
        .first()
        .map(|value| {
            let id =
                cyder_domain::request_evidence::facts::FactId::try_new(value.id).map_err(|_| ())?;
            let factor = u32::try_from(value.factor_permille).map_err(|_| ())?;
            cyder_domain::cost::rating::FrozenAdjustment::try_new(id, factor).map_err(|_| ())
        })
        .transpose()
        .map_err(|_| ValuationPriceFailure {
            kind: RatingContextFailureKind::PricingAdjustmentStore,
            valid_until,
        })?;
    Ok(ValuationPriceResolution {
        price: FrozenValuationPrice {
            rate_card,
            adjustment,
            dispatch_price_issues: vec![],
        },
        valid_until,
    })
}

#[cfg(test)]
mod tests {
    use super::accounting::{
        AccountingRatingDispatchTarget, resolve_dispatch_accounting_rating_context,
    };
    use super::*;
    use cyder_domain::{
        cost::{accounting::AccountingMode, rating::FrozenAccountingProfile},
        model::BillingScene,
        usage::observation::UsageComponentRole,
    };
    use std::{sync::Arc, time::Duration};
    use tokio::time::Instant;

    #[test]
    fn missing_effective_card_or_schedule_is_fail_closed() {
        assert_ne!(
            RatingContextFailureKind::MissingEffectiveRateCardVersion,
            RatingContextFailureKind::MissingEffectiveScheduleVersion
        );
    }

    #[tokio::test]
    async fn adjustment_publication_is_visible_to_runtime_rating_after_cache_prime() {
        let db = cyder_database::TestDatabase::new_sqlite_default(
            "rating-adjustment-publication.sqlite",
        )
        .await;
        db.execute_transactional_fixture_batch("INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(1,2,'simulation','Simulation',0,1,1);
       INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json) VALUES(2,1,TRUE,'QUEUE',1,'DEEPSEEK','{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
       INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(10,1,11,'model',0,1,1);
       INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'CONVERSATION');
       INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(11,10,1,'model','upstream',FALSE,TRUE,1);").await.unwrap();
        super::accounting::tests::card(&db, "USD", 20).await;
        let catalog = CatalogService::new(db.runtime(), true).await;
        let runtime = db.runtime();
        let target = AccountingRatingDispatchTarget {
            identity: UsageComponentIdentity::new(
                1,
                UsageComponentRole::Primary,
                BillingScene::Conversation,
                1,
                10,
                11,
                "model",
                "upstream",
            )
            .unwrap(),
            profile: FrozenAccountingProfile {
                scene: BillingScene::Conversation,
                model_id: 10,
                profile_id: 30,
                profile_version_id: 31,
                accounting_mode: AccountingMode::WalletAndCost,
                rate_card_id: Some(100),
            },
        };
        assert!(
            catalog
                .get_pricing_adjustment_timeline(10)
                .await
                .unwrap()
                .is_none()
        );
        let before = resolve_dispatch_accounting_rating_context(
            &catalog,
            &runtime,
            target.clone(),
            100,
            Instant::now() + Duration::from_secs(1),
            false,
        )
        .await
        .unwrap();
        let super::accounting::ComponentPrice::Ready(price) = before.component.pricing else {
            panic!("price must be ready")
        };
        assert!(price.adjustment.is_none());
        let previous_generation = catalog.pricing_generation();
        let _publication_guard = catalog.begin_pricing_write().await;
        CatalogRepository::insert_adjustment(
            &runtime,
            PricingAdjustment {
                id: 300,
                model_id: 10,
                name: "Half price".into(),
                description: None,
                factor_permille: 500,
                starts_at: 100,
                ends_at: 200,
                stopped_at: None,
                created_at: 10,
            },
        )
        .await
        .unwrap();
        drop(_publication_guard);
        assert!(catalog.pricing_generation() > previous_generation);
        let after = resolve_dispatch_accounting_rating_context(
            &catalog,
            &runtime,
            target.clone(),
            100,
            Instant::now() + Duration::from_secs(1),
            false,
        )
        .await
        .unwrap();
        let super::accounting::ComponentPrice::Ready(price) = after.component.pricing else {
            panic!("published adjustment must be selected");
        };
        assert_eq!(price.adjustment.as_ref().unwrap().factor_permille(), 500);
        assert_eq!(after.valid_until, Some(200));
        let stop_guard = catalog.begin_pricing_write().await;
        CatalogRepository::stop_adjustment(&runtime, 300, 100)
            .await
            .unwrap();
        drop(stop_guard);
        let stopped = resolve_dispatch_accounting_rating_context(
            &catalog,
            &runtime,
            target,
            100,
            Instant::now() + Duration::from_secs(1),
            false,
        )
        .await
        .unwrap();
        let super::accounting::ComponentPrice::Ready(stopped_price) = stopped.component.pricing
        else {
            panic!("base price must remain ready after the adjustment stops");
        };
        assert!(stopped_price.adjustment.is_none());
        assert_eq!(price.adjustment.as_ref().unwrap().factor_permille(), 500);
        runtime.close_and_drain().await;
    }
    #[tokio::test]
    async fn pricing_generation_with_failed_eviction_reads_db_instead_of_a_stale_cached_price() {
        use crate::service::cache::repository::FailingCacheRepository;
        let db =
            cyder_database::TestDatabase::new_sqlite_default("native-price-cache-failure.sqlite")
                .await;
        super::accounting::tests::card(&db, "USD", 20).await;
        let mut catalog = CatalogService::new(db.runtime(), true).await;
        let published = catalog
            .get_published_rate_card_version(101)
            .await
            .unwrap()
            .unwrap();
        let mut stale = (*published).clone();
        stale.currency_code = "CNY".into();
        catalog
            .set_published_rate_card_version_for_test(101, &stale)
            .await;
        catalog.set_pricing_adjustment_timeline_cache_for_test(Arc::new(FailingCacheRepository));
        let guard = catalog.begin_pricing_write().await;
        drop(guard);
        let selected = resolve_valuation_price_for_model(
            &catalog,
            &db.runtime(),
            BillingScene::Conversation,
            10,
            100,
            100,
        )
        .await
        .unwrap();
        assert_eq!(selected.price.rate_card.currency().as_str(), "USD");
        db.runtime().close_and_drain().await;
    }
}
