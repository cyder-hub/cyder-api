use crate::service::catalog::CatalogService;
use std::borrow::Cow;

pub(crate) mod accounting;
mod v5;
pub(crate) mod wire;
use cyder_database::catalog_v2::CatalogV2Repository;
pub(crate) use v5::*;

use cyder_domain::{cost::rate_card::v2::PricingAdjustmentV2, usage::v2::UsageComponentIdentity};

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
    pub(crate) price: FrozenValuationPriceV5,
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
    adjustments: &[PricingAdjustmentV2],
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

/// Shared immutable schedule selection for Current29 pricing.
pub(crate) async fn resolve_price_schedule(
    catalog: &CatalogService,
    schedule_id: i64,
    pricing_at: i64,
) -> Result<
    (
        cyder_domain::cost::pricing_schedule::v2::PricingScheduleVersionV2,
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
    database: &cyder_database::runtime::DatabaseRuntime,
    scene: cyder_domain::model::BillingScene,
    model_id: i64,
    rate_card_id: i64,
    pricing_at: i64,
    supplied_adjustments: Option<&[PricingAdjustmentV2]>,
) -> Result<ValuationPriceResolution, ValuationPriceFailure> {
    let snapshot =
        cyder_database::catalog_v2::rate_card_json::v5::RateCardPricingRepositoryV5::get_for_pricing(
            database,
            rate_card_id,
            pricing_at,
        )
        .await
        .map_err(|_| ValuationPriceFailure {
            kind: RatingContextFailureKind::RateCardStore,
            valid_until: None,
        })?;
    let mut valid_until = snapshot.next_effective_from;
    if snapshot.root.scene != scene {
        return Err(ValuationPriceFailure {
            kind: RatingContextFailureKind::BillingSceneMismatch,
            valid_until,
        });
    }
    let version = snapshot.effective_version.ok_or(ValuationPriceFailure {
        kind: RatingContextFailureKind::MissingEffectiveRateCardVersion,
        valid_until,
    })?;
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
        .validated_pricing(&snapshot.root)
        .map_err(|_| invalid())?;
    let rate_card = ResolvedRateCardV5::try_new(
        rate_card_id,
        version.id,
        version.effective_from,
        snapshot.root.currency_code,
        pricing,
        schedule.as_ref(),
        scene,
        pricing_at,
    )
    .map_err(|_| invalid())?;
    let adjustments = match supplied_adjustments {
        Some(values) => Cow::Borrowed(values),
        None => Cow::Owned(
            CatalogV2Repository::list_adjustments(database, Some(model_id))
                .await
                .map_err(|_| ValuationPriceFailure {
                    kind: RatingContextFailureKind::PricingAdjustmentStore,
                    valid_until,
                })?,
        ),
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
        .map(|v| {
            cyder_domain::cost::rating::v4::FrozenPricingAdjustmentV2::try_new(
                v.id,
                v.model_id,
                v.factor_ppm,
            )
        })
        .transpose()
        .map_err(|_| ValuationPriceFailure {
            kind: RatingContextFailureKind::PricingAdjustmentStore,
            valid_until,
        })?;
    Ok(ValuationPriceResolution {
        price: FrozenValuationPriceV5 {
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
        cost::{
            accounting::AccountingMode, rate_card::CurrencyCode,
            rating::v6::FrozenAccountingProfileV1,
        },
        model::BillingScene,
        usage::v2::UsageComponentRole,
    };
    use std::time::Duration;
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
       INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,TRUE,'QUEUE',1,'DEEPSEEK',2,'{\"base_url_override\":null,\"use_proxy\":false,\"generation_api_policy\":{\"default_api\":\"chat_completions\",\"disabled_apis\":[]}}');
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
            profile: FrozenAccountingProfileV1 {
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
        )
        .await
        .unwrap();
        let super::accounting::ComponentPriceV22::Ready(price) = before.component.pricing else {
            panic!("price must be ready")
        };
        assert!(price.adjustment.is_none());
        let previous_generation = catalog.pricing_generation();
        let _publication_guard = catalog.begin_pricing_write().await;
        CatalogV2Repository::insert_adjustment(
            &runtime,
            PricingAdjustmentV2 {
                id: 300,
                model_id: 10,
                name: "Half price".into(),
                description: None,
                factor_ppm: 500_000,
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
        )
        .await
        .unwrap();
        let super::accounting::ComponentPriceV22::Ready(price) = after.component.pricing else {
            panic!("published adjustment must be selected");
        };
        assert_eq!(price.adjustment.unwrap().factor_ppm, 500_000);
        assert_eq!(after.valid_until, Some(200));
        let stop_guard = catalog.begin_pricing_write().await;
        CatalogV2Repository::stop_adjustment(&runtime, 300, 100)
            .await
            .unwrap();
        drop(stop_guard);
        let stopped = resolve_dispatch_accounting_rating_context(
            &catalog,
            &runtime,
            target,
            100,
            Instant::now() + Duration::from_secs(1),
        )
        .await
        .unwrap();
        let super::accounting::ComponentPriceV22::Ready(stopped_price) = stopped.component.pricing
        else {
            panic!("base price must remain ready after the adjustment stops");
        };
        assert!(stopped_price.adjustment.is_none());
        assert_eq!(price.adjustment.unwrap().factor_ppm, 500_000);
        runtime.close_and_drain().await;
    }
}
