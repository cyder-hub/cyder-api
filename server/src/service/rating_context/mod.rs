use crate::service::{cache::types::CacheModelRateCardBinding, catalog::CatalogService};
use cyder_database::catalog_v2::CatalogV2Repository;
use cyder_database::fx_rate::{FxRateRepository, FxRateRepositoryError};
use cyder_domain::{
    cost::{
        rate_card::CurrencyCode,
        rate_card::{
            v2::ValidatedPricingPayloadV2,
            v3::{RateCardVersionAny, ValidatedPricingPayloadV3},
        },
        rating::{
            v4::{FrozenFxConversionV2, FrozenPricingAdjustmentV2, FrozenRateCardV2},
            v5::{
                ComponentBillingContextV4, ComponentRatingContextV4, FrozenRateCardAny,
                FrozenRateCardV3,
            },
        },
    },
    enums::BillingMode,
    usage::v2::UsageComponentIdentity,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RatingDispatchTarget {
    pub(crate) identity: UsageComponentIdentity,
    pub(crate) rate_card_binding: CacheModelRateCardBinding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RatingContextFailureKind {
    InvalidBindingSnapshot,
    MissingEffectiveRateCardVersion,
    RateCardStore,
    RateCardSnapshotMissing,
    InvalidRateCardSnapshot,
    BillingSceneMismatch,
    PricingAdjustmentStore,
    InvalidContextSnapshot,
    FxUnavailable,
    ScheduleUnavailable,
    MissingEffectiveScheduleVersion,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RatingContextResolution {
    pub(crate) component: ComponentRatingContextV4,
    pub(crate) valid_until: Option<i64>,
}

pub(crate) async fn resolve_dispatch_rating_context(
    catalog: &CatalogService,
    database: &cyder_database::runtime::DatabaseRuntime,
    target: RatingDispatchTarget,
    account_currency: &CurrencyCode,
    pricing_at: i64,
) -> Result<RatingContextResolution, RatingContextFailureKind> {
    let binding = target.rate_card_binding;
    let mut schedule_valid_until = None;
    let mut next_rate_version = None;
    let mut next_adjustment = None;
    let billing = match binding.billing_mode {
        BillingMode::Free => ComponentBillingContextV4::Free {
            retained_rate_card_id: None,
            retained_rate_card_version_id: None,
        },
        BillingMode::Metered => {
            let rate_card_id = binding
                .rate_card_id
                .ok_or(RatingContextFailureKind::InvalidBindingSnapshot)?;
            let snapshot =
                CatalogV2Repository::get_rate_card_for_pricing(database, rate_card_id, pricing_at)
                    .await
                    .map_err(|_| RatingContextFailureKind::RateCardStore)?;
            if snapshot.root.scene != target.identity.scene {
                return Err(RatingContextFailureKind::BillingSceneMismatch);
            }
            let version = snapshot
                .effective_version
                .as_ref()
                .ok_or(RatingContextFailureKind::MissingEffectiveRateCardVersion)?;
            next_rate_version = snapshot.next_effective_from;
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
                            target.identity.scene,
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
                        let (timeline, _) = catalog
                            .get_pricing_schedule_timeline(schedule_id, pricing_at)
                            .await
                            .map_err(|_| RatingContextFailureKind::ScheduleUnavailable)?;
                        schedule_valid_until = Some(
                            timeline
                                .next_safe_boundary(pricing_at)
                                .map_err(|_| RatingContextFailureKind::ScheduleUnavailable)?,
                        );
                        Some(
                            timeline
                                .effective_version(pricing_at)
                                .map_err(|_| {
                                    RatingContextFailureKind::MissingEffectiveScheduleVersion
                                })?
                                .clone(),
                        )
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
                            target.identity.scene,
                            pricing_at,
                        )
                        .map_err(|_| RatingContextFailureKind::InvalidRateCardSnapshot)?,
                    )
                }
            };
            let adjustments =
                CatalogV2Repository::list_adjustments(database, Some(target.identity.model_id))
                    .await
                    .map_err(|_| RatingContextFailureKind::PricingAdjustmentStore)?;
            next_adjustment = adjustments
                .iter()
                .flat_map(|value| [value.starts_at, value.stopped_at.unwrap_or(value.ends_at)])
                .filter(|boundary| *boundary > pricing_at)
                .min();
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
            ComponentBillingContextV4::Metered {
                rate_card: Some(rate_card),
                adjustment,
            }
        }
    };

    let fx = match &billing {
        ComponentBillingContextV4::Free { .. } => None,
        ComponentBillingContextV4::Metered {
            rate_card: Some(rate_card),
            ..
        } => {
            let currency = match rate_card {
                FrozenRateCardAny::V2(value) => &value.currency,
                FrozenRateCardAny::V3(value) => value.currency(),
            };
            let fx = if currency == account_currency {
                FrozenFxConversionV2::identity(account_currency.clone())
            } else {
                let snapshot = FxRateRepository::resolve(
                    database,
                    currency.clone(),
                    account_currency.clone(),
                    pricing_at,
                )
                .await
                .map_err(map_fx_error)?;
                FrozenFxConversionV2::rate(
                    snapshot.fact_id,
                    snapshot.source_currency,
                    snapshot.account_currency,
                    snapshot.ratio,
                    snapshot.observed_at,
                )
                .map_err(|_| RatingContextFailureKind::FxUnavailable)?
            };
            Some(fx)
        }
        ComponentBillingContextV4::Metered {
            rate_card: None, ..
        } => return Err(RatingContextFailureKind::RateCardSnapshotMissing),
    };

    let component = ComponentRatingContextV4 {
        identity: target.identity,
        billing,
        fx,
    };
    Ok(RatingContextResolution {
        component,
        valid_until: next_rate_version
            .into_iter()
            .chain(next_adjustment)
            .chain(schedule_valid_until)
            .min(),
    })
}

fn map_fx_error(_error: FxRateRepositoryError) -> RatingContextFailureKind {
    RatingContextFailureKind::FxUnavailable
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::TestDatabase;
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
        let target = RatingDispatchTarget {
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
            rate_card_binding: CacheModelRateCardBinding {
                billing_scene: "CONVERSATION".into(),
                profile_id: 30,
                profile_version_id: 31,
                billing_mode: BillingMode::Metered,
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
        let before = resolve_dispatch_rating_context(
            &catalog,
            &runtime,
            target.clone(),
            &CurrencyCode::parse("USD").unwrap(),
            100,
        )
        .await
        .unwrap();
        assert!(matches!(
            before.component.billing,
            ComponentBillingContextV4::Metered {
                adjustment: None,
                ..
            }
        ));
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
        let after = resolve_dispatch_rating_context(
            &catalog,
            &runtime,
            target,
            &CurrencyCode::parse("USD").unwrap(),
            100,
        )
        .await
        .unwrap();
        let ComponentBillingContextV4::Metered {
            adjustment: Some(adjustment),
            ..
        } = after.component.billing
        else {
            panic!("published adjustment must be selected");
        };
        assert_eq!(adjustment.factor_ppm, 500_000);
        assert_eq!(after.valid_until, Some(200));
        runtime.close_and_drain().await;
    }
}
