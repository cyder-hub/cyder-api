//! Deferred, read-only price projection. Effective version and schedule
//! selection stay in the request rating resolver.

use chrono::Utc;
use cyder_database::catalog::CatalogRepository;
use cyder_domain::{
    cost::rate_card::{
        PriceBand, PriceProfile, PriceSelector, SelectedPriceProfile, TierMode, UnitPrice,
    },
    model::BillingScene,
    usage::observation::{UsageComponentIdentity, UsageComponentRole},
};
use serde::Serialize;
use serde_json::Value;

use crate::service::rating_context::resolve_valuation_price_from_adjustments;

use super::{SelfAccountError, SelfAccountService, SelfSubject, catalog::build_visible_model_rows};

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfModelPrices {
    pub model_id: i64,
    pub quoted_at: i64,
    pub access_state_id: String,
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
    pub schedule_name: Option<String>,
    pub schedule_description: Option<String>,
    pub selected_profile: Option<String>,
    pub adjustment_factor_permille: Option<i64>,
    pub valid_until: Option<i64>,
    pub tier_basis: Option<Value>,
    pub bands: Vec<SelfPriceBand>,
    pub profiles: Vec<SelfPriceProfile>,
    pub calendar: Option<cyder_domain::cost::pricing_schedule::PricingSchedulePayload>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfPriceProfile {
    pub kind: &'static str,
    pub tier_basis: Option<Value>,
    pub bands: Vec<SelfPriceBand>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfPriceBand {
    pub min_basis_quantity: String,
    pub items: Vec<SelfPriceItem>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfPriceItem {
    pub selector: Value,
    pub charge_trigger: Option<Value>,
    pub unit: &'static str,
    pub flat_amount_picos: Option<String>,
    pub spec_dimensions: Option<Value>,
    pub spec_rows: Vec<SelfSpecPrice>,
    pub unmatched_spec_default_amount_picos: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfSpecPrice {
    pub spec: Value,
    pub amount_picos: String,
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
            schedule_name: None,
            schedule_description: None,
            selected_profile: None,
            adjustment_factor_permille: None,
            valid_until,
            tier_basis: None,
            bands: Vec::new(),
            profiles: Vec::new(),
            calendar: None,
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
        let access_state_id = lease.access_state_id().to_string();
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
        let adjustments = CatalogRepository::list_adjustments(&self.database, Some(model_id))
            .await
            .map_err(|_| SelfAccountError::Unavailable)?;
        let mut scenes = Vec::with_capacity(row.scenes.len());
        for visible in row.scenes {
            let scene = visible.scene;
            let Some(binding) = model.billing_profile(scene) else {
                scenes.push(SelfScenePrice::free(scene));
                continue;
            };
            // Personal billing describes wallet debit, independently of cost pricing.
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
            let schedule = resolved
                .price
                .schedule()
                .zip(resolved.price.rate_card.pricing().schedule_id())
                .map(|(value, schedule_id)| (schedule_id, value.schedule_version_id.get()));
            let mut projected = match project_price(scene, quoted_at, resolved) {
                Ok(value) => value,
                Err(_) => {
                    scenes.push(SelfScenePrice::unavailable(scene, None));
                    continue;
                }
            };
            if let Some((schedule_id, version_id)) = schedule {
                let timeline = match self
                    .catalog
                    .get_pricing_schedule_timeline(schedule_id, quoted_at)
                    .await
                {
                    Ok((value, _)) => value,
                    Err(_) => {
                        scenes.push(SelfScenePrice::unavailable(scene, None));
                        continue;
                    }
                };
                if project_calendar(&mut projected, &timeline, quoted_at, version_id).is_err() {
                    scenes.push(SelfScenePrice::unavailable(scene, None));
                    continue;
                }
            }
            scenes.push(projected);
        }
        Ok(SelfModelPrices {
            model_id,
            quoted_at,
            access_state_id,
            scenes,
        })
    }
}

fn project_calendar(
    scene: &mut SelfScenePrice,
    timeline: &cyder_domain::cost::pricing_schedule::PricingScheduleAggregate,
    quoted_at: i64,
    expected_version_id: i64,
) -> Result<(), SelfAccountError> {
    let version = timeline
        .effective_version(quoted_at)
        .map_err(|_| SelfAccountError::Unavailable)?;
    if version.id != expected_version_id {
        return Err(SelfAccountError::Unavailable);
    }
    let payload = version
        .validated_payload()
        .map_err(|_| SelfAccountError::Unavailable)?;
    scene.calendar = Some(payload.payload().clone());
    scene.schedule_name = Some(timeline.root.name.clone());
    scene.schedule_description = timeline.root.description.clone();
    Ok(())
}

fn project_price(
    scene: BillingScene,
    quoted_at: i64,
    resolved: crate::service::rating_context::ValuationPriceResolution,
) -> Result<SelfScenePrice, SelfAccountError> {
    let price = &resolved.price;
    if quoted_at != price.rate_card.pricing_at() {
        return Err(SelfAccountError::Unavailable);
    }
    let (selected, profile) = price
        .rate_card
        .pricing()
        .selected_profile(price.schedule().map(|v| v.matched))
        .map_err(|_| SelfAccountError::Unavailable)?;
    let selected = match selected {
        SelectedPriceProfile::Standard => "STANDARD",
        SelectedPriceProfile::PeriodicDefault => "PERIODIC_DEFAULT",
        SelectedPriceProfile::PeriodicAlternate => "PERIODIC_ALTERNATE",
    }
    .to_owned();
    let factor = price
        .adjustment
        .as_ref()
        .map(|value| i64::from(value.factor_permille()));
    let profiles = if let Some(periodic) = &price.rate_card.pricing().payload().scheduled {
        vec![
            project_profile("PERIODIC_DEFAULT", &periodic.default_profile, factor)?,
            project_profile("PERIODIC_ALTERNATE", &periodic.alternate_profile, factor)?,
        ]
    } else {
        vec![project_profile("STANDARD", profile, factor)?]
    };
    let bands = std::iter::once(&profile.base)
        .chain(profile.tiers.iter())
        .map(|band| project_band(band, factor))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SelfScenePrice {
        scene,
        status: "METERED",
        currency: Some(price.currency().as_str().to_owned()),
        rate_card_version_id: Some(price.version_id()),
        rate_card_effective_from: Some(price.rate_card.effective_from()),
        schedule_version_id: price
            .schedule()
            .map(|value| value.schedule_version_id.get()),
        schedule_name: None,
        schedule_description: None,
        selected_profile: Some(selected),
        adjustment_factor_permille: factor,
        valid_until: resolved.valid_until,
        tier_basis: (profile.tier_mode == TierMode::InputTotalTokens).then(|| {
            serde_json::to_value(cyder_domain::usage::observation::TOKEN_INPUT_TOTAL)
                .expect("typed key")
        }),
        bands,
        profiles,
        calendar: None,
    })
}

fn project_profile(
    kind: &'static str,
    profile: &PriceProfile,
    factor: Option<i64>,
) -> Result<SelfPriceProfile, SelfAccountError> {
    Ok(SelfPriceProfile {
        kind,
        tier_basis: (profile.tier_mode == TierMode::InputTotalTokens).then(|| {
            serde_json::to_value(cyder_domain::usage::observation::TOKEN_INPUT_TOTAL)
                .expect("typed key")
        }),
        bands: std::iter::once(&profile.base)
            .chain(profile.tiers.iter())
            .map(|band| project_band(band, factor))
            .collect::<Result<Vec<_>, _>>()?,
    })
}

fn project_band(band: &PriceBand, factor: Option<i64>) -> Result<SelfPriceBand, SelfAccountError> {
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
            unit: if matches!(item.selector,PriceSelector::Usage {key} if key.measure==cyder_domain::usage::observation::UsageMeasure::Token)
            {
                "MILLION_TOKENS"
            } else {
                "ITEM"
            },
            flat_amount_picos: None,
            spec_dimensions: None,
            spec_rows: Vec::new(),
            unmatched_spec_default_amount_picos: None,
        };
        match &item.unit_price {
            UnitPrice::Flat { amount_picos } => {
                projection.flat_amount_picos =
                    Some(adjusted_unit(*amount_picos, factor)?.to_string());
            }
            UnitPrice::SpecTable {
                dimensions,
                rows,
                unmatched_spec_default_price,
            } => {
                projection.spec_dimensions = Some(
                    serde_json::to_value(dimensions).map_err(|_| SelfAccountError::Unavailable)?,
                );
                projection.spec_rows = rows
                    .iter()
                    .map(|row| {
                        Ok(SelfSpecPrice {
                            spec: serde_json::to_value(&row.spec)
                                .map_err(|_| SelfAccountError::Unavailable)?,
                            amount_picos: adjusted_unit(row.amount_picos, factor)?.to_string(),
                        })
                    })
                    .collect::<Result<Vec<_>, SelfAccountError>>()?;
                projection.unmatched_spec_default_amount_picos = unmatched_spec_default_price
                    .map(|amount| adjusted_unit(amount, factor).map(|value| value.to_string()))
                    .transpose()?;
            }
        }
        items.push(projection);
    }
    Ok(SelfPriceBand {
        min_basis_quantity: band.min_basis_quantity.to_string(),
        items,
    })
}

fn adjusted_unit(amount: i64, factor: Option<i64>) -> Result<i64, SelfAccountError> {
    cyder_domain::cost::price_calculation::apply_pricing_adjustment(
        i128::from(amount),
        factor.unwrap_or(1_000),
    )
    .map_err(|_| SelfAccountError::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::{adjusted_unit, project_calendar, project_price};
    use crate::service::rating_context::ValuationPriceResolution;
    use cyder_domain::{
        cost::{rate_card::*, rating::FrozenAdjustment},
        model::BillingScene,
        request_evidence::facts::FactId,
        usage::observation::TOKEN_INPUT_STANDARD,
    };

    #[test]
    fn periodic_quote_contains_both_adjusted_profiles_of_the_effective_card() {
        use cyder_domain::cost::{
            pricing_schedule::{
                BaseDayKind, BaseRule, MinuteInterval, PricingScheduleAggregate,
                PricingSchedulePayload, PricingScheduleRoot, PricingScheduleVersion,
                ValidatedPricingSchedule,
            },
            rate_card::{
                PriceBand, PriceItem, PriceProfile, PricingPayload, ScheduledPricing, TierMode,
                UnitPrice, ValidatedPricingPayload,
            },
        };
        let calendar = ValidatedPricingSchedule::try_new(PricingSchedulePayload {
            timezone: "UTC".into(),
            rules: vec![BaseRule {
                rule_key: "morning".into(),
                name: "Morning".into(),
                day_kind: BaseDayKind::EveryDay,
                intervals: vec![MinuteInterval {
                    start_minute: 0,
                    end_minute: 1,
                }],
            }],
            include_dates: vec![],
            exclude_dates: vec![],
        })
        .unwrap();
        let version = PricingScheduleVersion {
            id: 70,
            schedule_id: 71,
            effective_from: 0,
            created_at: 0,
            cancelled_at: None,
            cancellation_reason: None,
            canonical_payload: calendar.canonical().to_owned(),
        };
        let profile = |amount_picos| PriceProfile {
            tier_mode: TierMode::None,
            base: PriceBand {
                min_basis_quantity: 0,
                items: vec![PriceItem {
                    selector: PriceSelector::Usage {
                        key: TOKEN_INPUT_STANDARD,
                    },
                    unit_price: UnitPrice::Flat { amount_picos },
                    charge_trigger: None,
                }],
            },
            tiers: vec![],
        };
        let pricing = ValidatedPricingPayload::try_new(
            BillingScene::Conversation,
            Some(71),
            PricingPayload {
                standard: None,
                scheduled: Some(ScheduledPricing {
                    default_profile: profile(1_000_000_000_000),
                    alternate_profile: profile(500_000_000_000),
                }),
            },
        )
        .unwrap();
        let card = crate::service::rating_context::ResolvedRateCard::try_new(
            10,
            11,
            0,
            CurrencyCode::parse("USD").unwrap(),
            pricing.clone(),
            Some(&version),
            BillingScene::Conversation,
            5,
        )
        .unwrap();
        let mut projected = project_price(
            BillingScene::Conversation,
            5,
            ValuationPriceResolution {
                price: crate::service::rating_context::FrozenValuationPrice {
                    rate_card: card,
                    adjustment: Some(
                        FrozenAdjustment::try_new(FactId::try_new(30).unwrap(), 900).unwrap(),
                    ),
                    dispatch_price_issues: vec![],
                },
                valid_until: Some(60_000),
            },
        )
        .unwrap();
        let timeline = PricingScheduleAggregate {
            root: PricingScheduleRoot {
                id: 71,
                name: "Working hours".into(),
                description: Some("Shared periodic prices".into()),
                revision: 0,
                created_at: 0,
                updated_at: 0,
                archived_at: None,
            },
            versions: vec![
                version.clone(),
                PricingScheduleVersion {
                    id: 72,
                    effective_from: 10,
                    ..version.clone()
                },
            ],
        };
        timeline.validate(5).unwrap();
        project_calendar(&mut projected, &timeline, 5, 70).unwrap();
        assert_eq!(projected.schedule_name.as_deref(), Some("Working hours"));
        assert_eq!(
            projected.schedule_description.as_deref(),
            Some("Shared periodic prices")
        );
        assert_eq!(projected.calendar.as_ref(), Some(calendar.payload()));
        assert!(project_calendar(&mut projected.clone(), &timeline, 10, 70).is_err());
        assert!(project_calendar(&mut projected.clone(), &timeline, 5, 72).is_err());
        assert_eq!(
            projected.selected_profile.as_deref(),
            Some("PERIODIC_ALTERNATE")
        );
        assert_eq!(projected.profiles.len(), 2);
        assert_eq!(projected.profiles[0].kind, "PERIODIC_DEFAULT");
        assert_eq!(
            projected.profiles[0].bands[0].items[0]
                .flat_amount_picos
                .as_deref(),
            Some("900000000000")
        );
        assert_eq!(projected.profiles[1].kind, "PERIODIC_ALTERNATE");
        assert_eq!(
            projected.profiles[1].bands[0].items[0]
                .flat_amount_picos
                .as_deref(),
            Some("450000000000")
        );
        assert!(
            crate::service::rating_context::ResolvedRateCard::try_new(
                10,
                11,
                10,
                CurrencyCode::parse("USD").unwrap(),
                pricing,
                Some(&version),
                BillingScene::Conversation,
                5
            )
            .is_err()
        );
    }

    #[test]
    fn adjustment_keeps_exact_decimal_picos_and_half_up_rounding() {
        assert_eq!(adjusted_unit(3, Some(500)).unwrap(), 2);
        assert_eq!(
            adjusted_unit(29_050_000_000_000, Some(900)).unwrap(),
            26_145_000_000_000
        );
    }

    #[test]
    fn selected_price_preserves_tier_conditions_currency_and_adjustment() {
        let item = |amount_picos| cyder_domain::cost::rate_card::PriceItem {
            selector: PriceSelector::Usage {
                key: TOKEN_INPUT_STANDARD,
            },
            unit_price: cyder_domain::cost::rate_card::UnitPrice::Flat { amount_picos },
            charge_trigger: None,
        };
        let pricing = cyder_domain::cost::rate_card::ValidatedPricingPayload::try_new(
            BillingScene::Conversation,
            None,
            cyder_domain::cost::rate_card::PricingPayload {
                standard: Some(cyder_domain::cost::rate_card::PriceProfile {
                    tier_mode: cyder_domain::cost::rate_card::TierMode::InputTotalTokens,
                    base: cyder_domain::cost::rate_card::PriceBand {
                        min_basis_quantity: 0,
                        items: vec![item(1_000_000_000_000)],
                    },
                    tiers: vec![cyder_domain::cost::rate_card::PriceBand {
                        min_basis_quantity: 100,
                        items: vec![item(500_000_000_000)],
                    }],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let card = crate::service::rating_context::ResolvedRateCard::try_new(
            10,
            11,
            1,
            CurrencyCode::parse("CNY").unwrap(),
            pricing,
            None,
            BillingScene::Conversation,
            5,
        )
        .unwrap();
        let price = crate::service::rating_context::FrozenValuationPrice {
            rate_card: card,
            adjustment: Some(FrozenAdjustment::try_new(FactId::try_new(30).unwrap(), 900).unwrap()),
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
        assert_eq!(projected.currency.as_deref(), Some("CNY"));
        assert_eq!(projected.rate_card_effective_from, Some(1));
        assert_eq!(projected.valid_until, Some(100));
        assert_eq!(projected.bands.len(), 2);
        assert_eq!(
            projected.bands[0].items[0].flat_amount_picos.as_deref(),
            Some("900000000000")
        );
        assert_eq!(projected.bands[1].min_basis_quantity, "100");
        assert_eq!(
            projected.bands[1].items[0].flat_amount_picos.as_deref(),
            Some("450000000000")
        );
        assert_eq!(projected.bands[0].items[0].unit, "MILLION_TOKENS");
    }

    #[test]
    fn calendar_quote_invalidates_before_the_next_profile_change() {
        use cyder_domain::cost::pricing_schedule::ValidatedPricingSchedule;
        let calendar=ValidatedPricingSchedule::try_new(serde_json::from_value(serde_json::json!({"timezone":"UTC","rules":[{"rule_key":"window","name":"Window","day_kind":"EVERY_DAY","intervals":[{"start_minute":541,"end_minute":542}]}],"include_dates":[],"exclude_dates":[]})).unwrap()).unwrap();
        let at = chrono::DateTime::parse_from_rfc3339("2026-09-28T09:00:30Z")
            .unwrap()
            .timestamp_millis();
        assert!(!calendar.preview_at(at, None, None).unwrap().matched);
        assert!(
            calendar
                .preview_at(at + 30_000, None, None)
                .unwrap()
                .matched
        );
        assert_eq!(calendar.next_safe_boundary(at).unwrap(), at + 1_000);
    }
}
