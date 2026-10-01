use crate::service::catalog::CatalogService;
use std::borrow::Cow;

pub(crate) mod accounting;
use cyder_database::catalog_v2::CatalogV2Repository;

use cyder_domain::{
    cost::{
        rate_card::CurrencyCode,
        rate_card::{
            v2::{PricingAdjustmentV2, ValidatedPricingPayloadV2},
            v3::{RateCardVersionAny, ValidatedPricingPayloadV3},
        },
        rating::{
            v4::{FrozenPricingAdjustmentV2, FrozenRateCardV2},
            v5::{FrozenRateCardAny, FrozenRateCardV3},
        },
    },
    usage::v2::UsageComponentIdentity,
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
    pub(crate) price: cyder_domain::cost::rating::v6::FrozenValuationPrice,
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

/// Shared saved-schedule selection for production and hypothetical V3 drafts.
pub(crate) async fn resolve_price_schedule(
    catalog: &CatalogService,
    schedule_id: i64,
    pricing_at: i64,
) -> Result<
    (
        cyder_domain::cost::pricing_schedule::PricingScheduleVersionV1,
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
    let mut valid_until = None;
    let price = async {
        let snapshot =
            CatalogV2Repository::get_rate_card_for_pricing(database, rate_card_id, pricing_at)
                .await
                .map_err(|_| RatingContextFailureKind::RateCardStore)?;
        if snapshot.root.scene != scene {
            return Err(RatingContextFailureKind::BillingSceneMismatch);
        }
        valid_until = snapshot.next_effective_from;
        let version = snapshot
            .effective_version
            .as_ref()
            .ok_or(RatingContextFailureKind::MissingEffectiveRateCardVersion)?;
        let rate_card = match version {
            RateCardVersionAny::V2(value) => {
                let pricing = ValidatedPricingPayloadV2::decode(
                    snapshot.root.scene,
                    &value.pricing_payload,
                    value.payload_hash,
                )
                .map_err(|_| RatingContextFailureKind::InvalidRateCardSnapshot)?;
                FrozenRateCardAny::V2(
                    FrozenRateCardV2::try_new(
                        rate_card_id,
                        value.id,
                        value.version_no,
                        value.effective_from,
                        snapshot.root.currency_code.clone(),
                        pricing,
                        scene,
                    )
                    .map_err(|_| RatingContextFailureKind::InvalidRateCardSnapshot)?,
                )
            }
            RateCardVersionAny::V3(value) => {
                let pricing = ValidatedPricingPayloadV3::decode(
                    snapshot.root.scene,
                    &value.pricing_payload,
                    value.payload_hash,
                )
                .map_err(|_| RatingContextFailureKind::InvalidRateCardSnapshot)?;
                let schedule = if let Some(schedule_id) = pricing.schedule_id() {
                    let (version, boundary) =
                        match resolve_price_schedule(catalog, schedule_id, pricing_at).await {
                            Ok(selection) => selection,
                            Err(failure) => {
                                valid_until =
                                    valid_until.into_iter().chain(failure.valid_until).min();
                                return Err(failure.kind);
                            }
                        };
                    valid_until = Some(valid_until.map_or(boundary, |at| at.min(boundary)));
                    Some(version)
                } else {
                    None
                };
                FrozenRateCardAny::V3(
                    FrozenRateCardV3::try_new(
                        rate_card_id,
                        value.id,
                        value.version_no,
                        value.effective_from,
                        snapshot.root.currency_code.clone(),
                        pricing,
                        schedule.as_ref(),
                        scene,
                        pricing_at,
                    )
                    .map_err(|_| RatingContextFailureKind::InvalidRateCardSnapshot)?,
                )
            }
        };
        let adjustments = match supplied_adjustments {
            Some(adjustments) => Cow::Borrowed(adjustments),
            None => Cow::Owned(
                CatalogV2Repository::list_adjustments(database, Some(model_id))
                    .await
                    .map_err(|_| RatingContextFailureKind::PricingAdjustmentStore)?,
            ),
        };
        let next_adjustment = adjustments
            .iter()
            .flat_map(|value| [value.starts_at, value.stopped_at.unwrap_or(value.ends_at)])
            .filter(|boundary| *boundary > pricing_at)
            .min();
        valid_until = valid_until.into_iter().chain(next_adjustment).min();
        let adjustment = adjustments
            .iter()
            .find(|value| {
                value.starts_at <= pricing_at
                    && pricing_at < value.stopped_at.unwrap_or(value.ends_at)
            })
            .map(|value| {
                FrozenPricingAdjustmentV2::try_new(value.id, value.model_id, value.factor_ppm)
                    .map_err(|_| RatingContextFailureKind::PricingAdjustmentStore)
            })
            .transpose()?;
        Ok(cyder_domain::cost::rating::v6::FrozenValuationPrice {
            rate_card,
            adjustment,
            dispatch_price_issues: vec![],
        })
    }
    .await;
    price
        .map(|price| ValuationPriceResolution { price, valid_until })
        .map_err(|kind| ValuationPriceFailure { kind, valid_until })
}

#[cfg(test)]
mod tests {
    use super::accounting::{
        AccountingRatingDispatchTarget, resolve_dispatch_accounting_rating_context,
    };
    use super::*;
    use cyder_database::TestDatabase;
    use cyder_domain::cost::{
        accounting::AccountingMode,
        rating::v6::{FrozenAccountingProfileV1, FrozenComponentPricingV1},
    };
    use cyder_domain::{
        cost::rate_card::{
            ChargeTrigger,
            v2::{
                PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, PricingAdjustmentV2,
                RateCardRootV2, UnitPriceV2,
            },
            v3::{PricingPayloadV3, RateCardAggregateMixed, RateCardVersionAny, RateCardVersionV3},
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
        let db = TestDatabase::new_sqlite_default("rating-adjustment-publication.sqlite").await;
        db.execute_batch("BEGIN;
            INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
            VALUES(1,2,'rating-provider','Rating Provider',0,1,1);
            INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
            VALUES(2,1,1,'Rating Provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
            INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
            VALUES(10,1,11,'model',0,1,1);
            INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
            VALUES(11,10,1,1,'model','upstream',TRUE,TRUE,1);
            COMMIT;").await.unwrap();
        let runtime = db.runtime();
        let catalog = CatalogService::new(runtime.clone(), true).await;
        let pricing = ValidatedPricingPayloadV3::try_new(
            BillingScene::Conversation,
            PricingPayloadV3 {
                standard: Some(PriceProfileV2 {
                    tier_basis: None,
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: vec![PriceItemV2 {
                            selector: PriceSelectorV2::RequestCount,
                            unit_price: UnitPriceV2::Flat {
                                amount_picos: 10,
                                pricing_quantity: 1,
                            },
                            charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                        }],
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        )
        .unwrap();
        CatalogV2Repository::insert_rate_card_v3(
            &runtime,
            RateCardAggregateMixed {
                root: RateCardRootV2 {
                    id: 200,
                    name_key: "rating".into(),
                    name: "Rating".into(),
                    description: None,
                    scene: BillingScene::Conversation,
                    currency_code: CurrencyCode::parse("USD").unwrap(),
                    archived_at: None,
                    revision: 0,
                    created_at: 1,
                    updated_at: 1,
                },
                current_version_id: 201,
                versions: vec![RateCardVersionAny::V3(RateCardVersionV3 {
                    id: 201,
                    rate_card_id: 200,
                    version_no: 1,
                    effective_from: 20,
                    pricing_schema_version: 3,
                    pricing_payload: pricing.canonical().into(),
                    payload_hash: pricing.digest(),
                    cancelled_at: None,
                    cancellation_reason: None,
                    created_at: 1,
                })],
            },
            10,
        )
        .await
        .unwrap();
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
                rate_card_id: Some(200),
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
            Some(&CurrencyCode::parse("USD").unwrap()),
            100,
            Instant::now() + Duration::from_secs(1),
        )
        .await
        .unwrap();
        let FrozenComponentPricingV1::Ready(price) = before.component.pricing else {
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
            target,
            Some(&CurrencyCode::parse("USD").unwrap()),
            100,
            Instant::now() + Duration::from_secs(1),
        )
        .await
        .unwrap();
        let FrozenComponentPricingV1::Ready(price) = after.component.pricing else {
            panic!("published adjustment must be selected");
        };
        assert_eq!(price.adjustment.unwrap().factor_ppm, 500_000);
        assert_eq!(after.valid_until, Some(200));
        runtime.close_and_drain().await;
    }
}
