//! Deferred, read-only price projection. Effective version and schedule
//! selection stay in the request rating resolver.

use chrono::Utc;
use cyder_database::catalog_v2::CatalogV2Repository;
use cyder_domain::{
    cost::{
        rate_card::{
            v2::{PriceBandV2, SelectedPriceProfileV2, UnitPriceV2},
            v3::SelectedPriceProfileV3,
        },
        rating::v5::FrozenRateCardAny,
    },
    credit::format_picos_decimal,
    model::BillingScene,
    usage::v2::{UsageComponentIdentity, UsageComponentRole},
};
use serde::Serialize;
use serde_json::Value;

use crate::service::rating_context::resolve_valuation_price_from_adjustments;

use super::{SelfAccountError, SelfAccountService, SelfSubject, catalog::build_visible_model_rows};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfModelPrices {
    pub model_id: i64,
    pub quoted_at: i64,
    pub access_revision: i64,
    pub scenes: Vec<SelfScenePrice>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfScenePrice {
    pub scene: BillingScene,
    pub status: &'static str,
    pub currency: Option<String>,
    pub rate_card_version_id: Option<i64>,
    pub rate_card_effective_from: Option<i64>,
    pub schedule_version_id: Option<i64>,
    pub selected_profile: Option<String>,
    pub adjustment_factor_ppm: Option<i64>,
    pub valid_until: Option<i64>,
    pub tier_basis: Option<Value>,
    pub bands: Vec<SelfPriceBand>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfPriceBand {
    pub min_basis_quantity: i64,
    pub items: Vec<SelfPriceItem>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfPriceItem {
    pub selector: Value,
    pub charge_trigger: Option<Value>,
    pub pricing_quantity: i64,
    pub unit: &'static str,
    pub flat_amount: Option<String>,
    pub spec_dimensions: Option<Value>,
    pub spec_rows: Vec<SelfSpecPrice>,
    pub unmatched_spec_default_amount: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfSpecPrice {
    pub spec: Value,
    pub amount: String,
}

impl SelfScenePrice {
    fn unavailable(scene: BillingScene, valid_until: Option<i64>) -> Self {
        Self {
            scene,
            status: "PRICE_UNAVAILABLE",
            currency: None,
            rate_card_version_id: None,
            rate_card_effective_from: None,
            schedule_version_id: None,
            selected_profile: None,
            adjustment_factor_ppm: None,
            valid_until,
            tier_basis: None,
            bands: Vec::new(),
        }
    }

    fn free(scene: BillingScene) -> Self {
        Self {
            status: "FREE",
            ..Self::unavailable(scene, None)
        }
    }
}

impl SelfAccountService {
    pub(crate) async fn model_prices(
        &self,
        subject: &SelfSubject,
        model_id: i64,
    ) -> Result<SelfModelPrices, SelfAccountError> {
        if model_id <= 0 {
            return Err(SelfAccountError::NotFound);
        }
        // Keep a trusted admission fence until the quote has been projected.
        // A group mutation cannot publish a revoked view midway through this read.
        let lease = self
            .model_access
            .trusted_lease()
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let catalog = self
            .catalog
            .get_models_catalog()
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let access_revision = lease.access_revision();
        let row = build_visible_model_rows(&catalog, lease.snapshot(), subject.user_id())
            .into_iter()
            .find(|row| row.model_id == model_id)
            .ok_or(SelfAccountError::NotFound)?;
        let model = catalog
            .models
            .iter()
            .find(|model| model.id == model_id && model.is_enabled)
            .ok_or(SelfAccountError::NotFound)?;
        let quoted_at = Utc::now().timestamp_millis();
        let adjustments = CatalogV2Repository::list_adjustments(&self.database, Some(model_id))
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let mut scenes = Vec::with_capacity(row.scenes.len());
        for visible in row.scenes {
            let scene = visible.scene;
            let Some(binding) = model.billing_profile(scene) else {
                scenes.push(SelfScenePrice::unavailable(scene, None));
                continue;
            };
            if !binding.accounting_mode.requires_wallet() {
                scenes.push(SelfScenePrice::free(scene));
                continue;
            }
            let Some(rate_card_id) = binding.rate_card_id else {
                scenes.push(SelfScenePrice::unavailable(scene, None));
                continue;
            };
            let identity = UsageComponentIdentity::new(
                1,
                UsageComponentRole::Primary,
                scene,
                row.provider_id,
                model.id,
                model.version_id,
                row.model_name.clone(),
                row.model_name.clone(),
            )
            .map_err(|_| SelfAccountError::Unavailable)?;
            let resolved = match resolve_valuation_price_from_adjustments(
                &self.catalog,
                &self.database,
                &identity,
                rate_card_id,
                quoted_at,
                &adjustments,
            )
            .await
            {
                Ok(resolved) => resolved,
                Err(error) => {
                    scenes.push(SelfScenePrice::unavailable(scene, error.valid_until));
                    continue;
                }
            };
            scenes.push(
                project_price(scene, quoted_at, resolved)
                    .unwrap_or_else(|_| SelfScenePrice::unavailable(scene, None)),
            );
        }
        Ok(SelfModelPrices {
            model_id,
            quoted_at,
            access_revision,
            scenes,
        })
    }
}

fn project_price(
    scene: BillingScene,
    quoted_at: i64,
    resolved: crate::service::rating_context::ValuationPriceResolution,
) -> Result<SelfScenePrice, SelfAccountError> {
    let price = &resolved.price;
    let (profile, selected, profile_valid_until) = match &price.rate_card {
        FrozenRateCardAny::V2(card) => {
            let (selected, profile) = card
                .pricing
                .profile_at(quoted_at)
                .map_err(|_| SelfAccountError::Unavailable)?;
            let boundary = next_v2_profile_boundary(&card.pricing, quoted_at)?;
            let name = match selected {
                SelectedPriceProfileV2::Standard => "STANDARD",
                SelectedPriceProfileV2::PeriodicAlternate => "PERIODIC_ALTERNATE",
            };
            (profile, name.to_owned(), boundary)
        }
        FrozenRateCardAny::V3(card) => {
            let (selected, profile) = card
                .pricing()
                .selected_profile(card.schedule().map(|value| value.matched))
                .map_err(|_| SelfAccountError::Unavailable)?;
            let name = match selected {
                SelectedPriceProfileV3::Standard => "STANDARD",
                SelectedPriceProfileV3::PeriodicDefault => "PERIODIC_DEFAULT",
                SelectedPriceProfileV3::PeriodicAlternate => "PERIODIC_ALTERNATE",
            };
            (profile, name.to_owned(), None)
        }
    };
    let factor = price.adjustment.map(|value| value.factor_ppm);
    let bands = std::iter::once(&profile.base)
        .chain(profile.tiers.iter())
        .map(|band| project_band(band, factor))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SelfScenePrice {
        scene,
        status: "METERED",
        currency: Some(price.currency().as_str().to_owned()),
        rate_card_version_id: Some(price.version_id()),
        rate_card_effective_from: Some(match &price.rate_card {
            FrozenRateCardAny::V2(card) => card.effective_from,
            FrozenRateCardAny::V3(card) => card.effective_from(),
        }),
        schedule_version_id: price.schedule().map(|value| value.version_id),
        selected_profile: Some(selected),
        adjustment_factor_ppm: factor,
        valid_until: resolved
            .valid_until
            .into_iter()
            .chain(profile_valid_until)
            .min(),
        tier_basis: profile
            .tier_basis
            .as_ref()
            .map(|value| serde_json::to_value(value).expect("validated tier basis serializes")),
        bands,
    })
}

fn next_v2_profile_boundary(
    pricing: &cyder_domain::cost::rate_card::v2::ValidatedPricingPayloadV2,
    at: i64,
) -> Result<Option<i64>, SelfAccountError> {
    if pricing.payload().scheduled.is_none() {
        return Ok(None);
    }
    let current = pricing
        .profile_at(at)
        .map_err(|_| SelfAccountError::Unavailable)?
        .0;
    let mut minute = at - at.rem_euclid(60_000) + 60_000;
    // V2 windows repeat weekly. Eight days covers a complete cycle and the
    // first boundary after it, including a daylight-saving transition.
    for _ in 0..(8 * 24 * 60) {
        if pricing
            .profile_at(minute)
            .map_err(|_| SelfAccountError::Unavailable)?
            .0
            != current
        {
            return Ok(Some(minute));
        }
        minute += 60_000;
    }
    Ok(None)
}

fn project_band(
    band: &PriceBandV2,
    factor: Option<i64>,
) -> Result<SelfPriceBand, SelfAccountError> {
    let mut items = Vec::with_capacity(band.items.len());
    for item in &band.items {
        let selector =
            serde_json::to_value(item.selector).map_err(|_| SelfAccountError::Unavailable)?;
        let charge_trigger = item
            .charge_trigger
            .map(|value| serde_json::to_value(value).expect("validated trigger serializes"));
        let mut projection = SelfPriceItem {
            selector,
            charge_trigger,
            pricing_quantity: 0,
            unit: "PRICED_QUANTITY",
            flat_amount: None,
            spec_dimensions: None,
            spec_rows: Vec::new(),
            unmatched_spec_default_amount: None,
        };
        match &item.unit_price {
            UnitPriceV2::Flat {
                amount_picos,
                pricing_quantity,
            } => {
                projection.pricing_quantity = *pricing_quantity;
                projection.flat_amount =
                    Some(format_picos_decimal(adjusted_unit(*amount_picos, factor)?));
            }
            UnitPriceV2::SpecTable {
                pricing_quantity,
                dimensions,
                rows,
                unmatched_spec_default_price,
            } => {
                projection.pricing_quantity = *pricing_quantity;
                projection.spec_dimensions = Some(
                    serde_json::to_value(dimensions).map_err(|_| SelfAccountError::Unavailable)?,
                );
                projection.spec_rows = rows
                    .iter()
                    .map(|row| {
                        Ok(SelfSpecPrice {
                            spec: serde_json::to_value(&row.spec)
                                .map_err(|_| SelfAccountError::Unavailable)?,
                            amount: format_picos_decimal(adjusted_unit(row.amount_picos, factor)?),
                        })
                    })
                    .collect::<Result<Vec<_>, SelfAccountError>>()?;
                projection.unmatched_spec_default_amount = unmatched_spec_default_price
                    .map(|amount| adjusted_unit(amount, factor).map(format_picos_decimal))
                    .transpose()?;
            }
        }
        items.push(projection);
    }
    Ok(SelfPriceBand {
        min_basis_quantity: band.min_basis_quantity,
        items,
    })
}

fn adjusted_unit(amount: i64, factor: Option<i64>) -> Result<i64, SelfAccountError> {
    let factor = factor.unwrap_or(1_000_000);
    if amount < 0 || !(0..=10_000_000).contains(&factor) {
        return Err(SelfAccountError::Unavailable);
    }
    let numerator = i128::from(amount) * i128::from(factor);
    i64::try_from((numerator + 500_000) / 1_000_000).map_err(|_| SelfAccountError::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::{adjusted_unit, next_v2_profile_boundary, project_price};
    use crate::service::rating_context::ValuationPriceResolution;
    use cyder_domain::{
        cost::{
            rate_card::{
                CurrencyCode,
                v2::{
                    DaySelectorV2, PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2,
                    PricingPayloadV2, ScheduleWindowV2, ScheduledPricingV2, UnitPriceV2,
                    ValidatedPricingPayloadV2,
                },
            },
            rating::{
                v4::{FrozenPricingAdjustmentV2, FrozenRateCardV2},
                v5::FrozenRateCardAny,
                v6::FrozenValuationPrice,
            },
        },
        model::BillingScene,
        usage::v2::TOKEN_INPUT_STANDARD,
    };

    #[test]
    fn adjustment_keeps_exact_decimal_picos_and_half_up_rounding() {
        assert_eq!(adjusted_unit(3, Some(500_000)).unwrap(), 2);
        assert_eq!(
            adjusted_unit(29_050_000_000_000, Some(900_000)).unwrap(),
            26_145_000_000_000
        );
    }

    #[test]
    fn selected_price_preserves_tier_conditions_currency_and_adjustment() {
        let item = |amount_picos| PriceItemV2 {
            selector: PriceSelectorV2::Usage {
                key: TOKEN_INPUT_STANDARD,
            },
            unit_price: UnitPriceV2::Flat {
                amount_picos,
                pricing_quantity: 1_000,
            },
            charge_trigger: None,
        };
        let pricing = ValidatedPricingPayloadV2::try_new(
            BillingScene::Conversation,
            PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: Some(TOKEN_INPUT_STANDARD),
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: vec![item(1_000_000_000_000)],
                    },
                    tiers: vec![PriceBandV2 {
                        min_basis_quantity: 100,
                        items: vec![item(500_000_000_000)],
                    }],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let card = FrozenRateCardV2::try_new(
            10,
            11,
            1,
            1,
            CurrencyCode::parse("EUR").unwrap(),
            pricing,
            BillingScene::Conversation,
        )
        .unwrap();
        let price = FrozenValuationPrice {
            rate_card: FrozenRateCardAny::V2(card),
            adjustment: Some(FrozenPricingAdjustmentV2::try_new(30, 20, 900_000).unwrap()),
            dispatch_price_issues: vec![],
        };
        let projected = project_price(
            BillingScene::Conversation,
            5,
            ValuationPriceResolution {
                price,
                valid_until: Some(100),
            },
        )
        .unwrap();
        assert_eq!(projected.status, "METERED");
        assert_eq!(projected.currency.as_deref(), Some("EUR"));
        assert_eq!(projected.rate_card_effective_from, Some(1));
        assert_eq!(projected.valid_until, Some(100));
        assert_eq!(projected.bands.len(), 2);
        assert_eq!(
            projected.bands[0].items[0].flat_amount.as_deref(),
            Some("0.9")
        );
        assert_eq!(projected.bands[1].min_basis_quantity, 100);
        assert_eq!(
            projected.bands[1].items[0].flat_amount.as_deref(),
            Some("0.45")
        );
        assert_eq!(projected.bands[0].items[0].pricing_quantity, 1_000);
    }

    #[test]
    fn legacy_periodic_quote_expires_at_first_profile_change() {
        let profile = |amount_picos| PriceProfileV2 {
            tier_basis: None,
            base: PriceBandV2 {
                min_basis_quantity: 0,
                items: vec![PriceItemV2 {
                    selector: PriceSelectorV2::RequestCount,
                    unit_price: UnitPriceV2::Flat {
                        amount_picos,
                        pricing_quantity: 1,
                    },
                    charge_trigger: Some(
                        cyder_domain::cost::rate_card::ChargeTrigger::UpstreamDispatched,
                    ),
                }],
            },
            tiers: vec![],
        };
        let pricing = ValidatedPricingPayloadV2::try_new(
            BillingScene::Conversation,
            PricingPayloadV2 {
                standard: None,
                scheduled: Some(ScheduledPricingV2 {
                    default_profile: profile(1),
                    alternate_profile: profile(2),
                    timezone: "UTC".into(),
                    windows: vec![ScheduleWindowV2 {
                        day_selector: DaySelectorV2::EveryDay,
                        start_minute: 541,
                        end_minute: 542,
                    }],
                }),
            },
        )
        .unwrap();
        let at = chrono::DateTime::parse_from_rfc3339("2026-09-28T09:00:30Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(
            next_v2_profile_boundary(&pricing, at).unwrap(),
            Some(at + 30_000)
        );
    }
}
