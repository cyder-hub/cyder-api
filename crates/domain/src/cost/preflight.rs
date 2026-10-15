//! Dispatch admission for a completely frozen multi-component price graph.

mod v5;
mod v6;
pub use v5::FrozenDispatchPricingV5;
pub use v6::FrozenDispatchPricingV6;

use std::collections::BTreeSet;

use thiserror::Error;

use crate::{
    cost::{
        rate_card::{
            CurrencyCode,
            v2::{PriceSelectionError, PriceSelectorV2},
        },
        rating::{
            v4::{ComponentBillingContextV3, RatingContextV3},
            v5::{ComponentBillingContextV4, FrozenRateCardAny, RatingContextV4},
        },
    },
    enums::{BillingMode, CreditAccountStatus},
    usage::v2::ImageSpec,
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct KnownDispatchPriceFactV3 {
    pub component_id: u16,
    pub selector: PriceSelectorV2,
    pub tier_basis_quantity: Option<u64>,
    pub image_spec: Option<ImageSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenDispatchPricingV4 {
    pub rating: RatingContextV4,
    pub credit: Option<FrozenCreditAdmissionV2>,
    pub valid_until: Option<i64>,
    known_facts: Vec<KnownDispatchPriceFactV3>,
}

impl FrozenDispatchPricingV4 {
    pub fn try_new(
        rating: RatingContextV4,
        credit: Option<FrozenCreditAdmissionV2>,
        valid_until: Option<i64>,
        known_facts: &[KnownDispatchPriceFactV3],
    ) -> Result<Self, DispatchPricingAdmissionError> {
        let scheduled = rating
            .components()
            .iter()
            .any(|component| match &component.billing {
                ComponentBillingContextV4::Metered {
                    rate_card: Some(FrozenRateCardAny::V2(card)),
                    ..
                } => card.pricing.payload().scheduled.is_some(),
                ComponentBillingContextV4::Metered {
                    rate_card: Some(FrozenRateCardAny::V3(card)),
                    ..
                } => card.schedule().is_some(),
                _ => false,
            });
        let valid_until = if scheduled {
            let next_second = rating
                .pricing_at()
                .checked_div(1000)
                .and_then(|value| value.checked_add(1))
                .and_then(|value| value.checked_mul(1000))
                .ok_or(DispatchPricingAdmissionError::InvalidBoundary)?;
            Some(valid_until.map_or(next_second, |boundary| boundary.min(next_second)))
        } else {
            valid_until
        };
        let validated = FrozenDispatchPricingV3::try_new(
            rating.calculation_context().clone(),
            credit,
            valid_until,
            known_facts,
        )?;
        Ok(Self {
            rating,
            credit: validated.credit,
            valid_until: validated.valid_until,
            known_facts: validated.known_facts,
        })
    }

    pub fn requires_refresh(&self, dispatch_at: i64) -> bool {
        dispatch_at < self.rating.pricing_at()
            || self
                .valid_until
                .is_some_and(|boundary| dispatch_at >= boundary)
    }

    pub fn known_facts(&self) -> &[KnownDispatchPriceFactV3] {
        &self.known_facts
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenCreditAdmissionV2 {
    pub account_id: i64,
    pub api_key_id: i64,
    pub currency: CurrencyCode,
    pub status: CreditAccountStatus,
    pub revision: i64,
    pub available_amount_picos: i64,
    pub verified_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenDispatchPricingV3 {
    pub rating: RatingContextV3,
    pub credit: Option<FrozenCreditAdmissionV2>,
    /// First known Rate Card, adjustment, FX, or account boundary after
    /// `pricing_at`. `None` means no scheduled boundary is currently known.
    pub valid_until: Option<i64>,
    known_facts: Vec<KnownDispatchPriceFactV3>,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum DispatchPricingAdmissionError {
    #[error("a potentially billable component is not dispatch-ready")]
    ComponentNotReady,
    #[error("credit admission is missing or inconsistent")]
    InvalidCredit,
    #[error("credit account is closed")]
    CreditClosed,
    #[error("credit balance is exhausted")]
    CreditExhausted,
    #[error("known price fact references an unknown or free component")]
    InvalidKnownFact,
    #[error("known request facts do not have an executable price: {0}")]
    KnownPriceUnavailable(PriceSelectionError),
    #[error("the frozen pricing interval is invalid")]
    InvalidBoundary,
}

impl FrozenDispatchPricingV3 {
    pub fn try_new(
        rating: RatingContextV3,
        credit: Option<FrozenCreditAdmissionV2>,
        valid_until: Option<i64>,
        known_facts: &[KnownDispatchPriceFactV3],
    ) -> Result<Self, DispatchPricingAdmissionError> {
        if !rating.is_dispatch_ready() {
            return Err(DispatchPricingAdmissionError::ComponentNotReady);
        }
        if valid_until.is_some_and(|boundary| boundary <= rating.pricing_at()) {
            return Err(DispatchPricingAdmissionError::InvalidBoundary);
        }
        let has_metered = rating
            .components()
            .iter()
            .any(|component| component.billing.mode() == BillingMode::Metered);
        if has_metered {
            let credit = credit
                .as_ref()
                .ok_or(DispatchPricingAdmissionError::InvalidCredit)?;
            if credit.account_id <= 0
                || credit.api_key_id <= 0
                || credit.revision < 0
                || credit.verified_at > rating.pricing_at()
                || &credit.currency != rating.account_currency()
            {
                return Err(DispatchPricingAdmissionError::InvalidCredit);
            }
            if credit.status != CreditAccountStatus::Open {
                return Err(DispatchPricingAdmissionError::CreditClosed);
            }
            if credit.available_amount_picos <= 0 {
                return Err(DispatchPricingAdmissionError::CreditExhausted);
            }
        }

        let mut seen = BTreeSet::new();
        for fact in known_facts {
            if !seen.insert((fact.component_id, fact.selector)) {
                return Err(DispatchPricingAdmissionError::InvalidKnownFact);
            }
            let component = rating
                .component(fact.component_id)
                .ok_or(DispatchPricingAdmissionError::InvalidKnownFact)?;
            let ComponentBillingContextV3::Metered {
                rate_card: Some(card),
                ..
            } = &component.billing
            else {
                return Err(DispatchPricingAdmissionError::InvalidKnownFact);
            };
            card.pricing
                .select_price_for_dispatch(
                    rating.pricing_at(),
                    fact.selector,
                    fact.tier_basis_quantity,
                    fact.image_spec.as_ref(),
                )
                .map_err(DispatchPricingAdmissionError::KnownPriceUnavailable)?;
        }
        Ok(Self {
            rating,
            credit: has_metered.then_some(credit).flatten(),
            valid_until,
            known_facts: known_facts.to_vec(),
        })
    }

    pub fn requires_refresh(&self, dispatch_at: i64) -> bool {
        dispatch_at < self.rating.pricing_at()
            || self
                .valid_until
                .is_some_and(|valid_until| dispatch_at >= valid_until)
    }

    pub fn known_facts(&self) -> &[KnownDispatchPriceFactV3] {
        &self.known_facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::{
            rate_card::v2::{
                ImageSpecDimensionsV2, ImageSpecKeyV2, ImageSpecPriceRowV2, PriceBandV2,
                PriceItemV2, PriceProfileV2, PricingPayloadV2, UnitPriceV2,
                ValidatedPricingPayloadV2,
            },
            rating::v4::{ComponentRatingContextV3, FrozenFxConversionV2, FrozenRateCardV2},
        },
        model::BillingScene,
        usage::v2::{
            IMAGE_OUTPUT_FINAL, ImageSpecSource, ImageSpecValue, UsageComponentIdentity,
            UsageComponentRole,
        },
    };

    fn currency(value: &str) -> CurrencyCode {
        CurrencyCode::parse(value).unwrap()
    }

    fn identity(
        id: u16,
        role: UsageComponentRole,
        scene: BillingScene,
        model: i64,
    ) -> UsageComponentIdentity {
        UsageComponentIdentity::new(
            id,
            role,
            scene,
            1,
            model,
            model + 100,
            format!("m-{model}"),
            format!("u-{model}"),
        )
        .unwrap()
    }

    pub(super) fn card(scene: BillingScene, currency_code: &str, spec: bool) -> FrozenRateCardV2 {
        let unit_price = if spec {
            UnitPriceV2::SpecTable {
                pricing_quantity: 1,
                dimensions: ImageSpecDimensionsV2 {
                    pixel_size: true,
                    resolution_tier: false,
                    quality: false,
                },
                rows: vec![ImageSpecPriceRowV2 {
                    spec: ImageSpecKeyV2 {
                        width: Some(1024),
                        height: Some(1024),
                        resolution_tier: None,
                        quality: None,
                    },
                    amount_picos: 7,
                }],
                unmatched_spec_default_price: None,
            }
        } else {
            UnitPriceV2::Flat {
                amount_picos: 3,
                pricing_quantity: 1,
            }
        };
        FrozenRateCardV2::try_new(
            10 + scene as i64,
            20 + scene as i64,
            1,
            0,
            currency(currency_code),
            ValidatedPricingPayloadV2::try_new(
                scene,
                PricingPayloadV2 {
                    standard: Some(PriceProfileV2 {
                        tier_basis: None,
                        base: PriceBandV2 {
                            min_basis_quantity: 0,
                            items: vec![PriceItemV2 {
                                selector: PriceSelectorV2::Usage {
                                    key: IMAGE_OUTPUT_FINAL,
                                },
                                unit_price,
                                charge_trigger: None,
                            }],
                        },
                        tiers: vec![],
                    }),
                    scheduled: None,
                },
            )
            .unwrap(),
            scene,
        )
        .unwrap()
    }

    fn component(
        id: u16,
        role: UsageComponentRole,
        scene: BillingScene,
        model: i64,
        mode: BillingMode,
        spec: bool,
    ) -> ComponentRatingContextV3 {
        let account = currency("CNY");
        let billing = match mode {
            BillingMode::Free => ComponentBillingContextV3::Free {
                retained_rate_card_id: None,
                retained_rate_card_version_id: None,
            },
            BillingMode::Metered => ComponentBillingContextV3::Metered {
                rate_card: Some(card(scene, "USD", spec)),
                adjustment: None,
            },
        };
        let fx = (mode == BillingMode::Metered).then(|| {
            FrozenFxConversionV2::rate(
                90 + i64::from(id),
                currency("USD"),
                account.clone(),
                crate::fx::FxRatio::try_new(7, 1).unwrap(),
                9,
            )
            .unwrap()
        });
        ComponentRatingContextV3::try_new(
            identity(id, role, scene, model),
            billing,
            fx,
            &account,
            10,
        )
        .unwrap()
    }

    fn credit() -> FrozenCreditAdmissionV2 {
        FrozenCreditAdmissionV2 {
            account_id: 1,
            api_key_id: 2,
            currency: currency("CNY"),
            status: CreditAccountStatus::Open,
            revision: 0,
            available_amount_picos: 1,
            verified_at: 10,
        }
    }

    #[test]
    fn both_free_metered_combinations_freeze_every_potential_component() {
        for (primary_mode, tool_mode, needs_credit) in [
            (BillingMode::Free, BillingMode::Free, false),
            (BillingMode::Free, BillingMode::Metered, true),
            (BillingMode::Metered, BillingMode::Free, true),
            (BillingMode::Metered, BillingMode::Metered, true),
        ] {
            let rating = RatingContextV3::try_new(
                "r",
                10,
                currency("CNY"),
                vec![
                    component(
                        1,
                        UsageComponentRole::Primary,
                        BillingScene::ImageGeneration,
                        10,
                        primary_mode,
                        false,
                    ),
                    component(
                        2,
                        UsageComponentRole::HostedImageTool,
                        BillingScene::HostedImageTool,
                        20,
                        tool_mode,
                        false,
                    ),
                ],
            )
            .unwrap();
            let frozen =
                FrozenDispatchPricingV3::try_new(rating, needs_credit.then(credit), Some(20), &[])
                    .unwrap();
            assert_eq!(frozen.rating.components().len(), 2);
            assert_eq!(frozen.credit.is_some(), needs_credit);
            assert!(!frozen.requires_refresh(19));
            assert!(frozen.requires_refresh(20));
        }
    }

    #[test]
    fn known_final_request_spec_must_match_but_unknown_auto_is_not_invented() {
        let rating = RatingContextV3::try_new(
            "r",
            10,
            currency("CNY"),
            vec![component(
                1,
                UsageComponentRole::Primary,
                BillingScene::ImageGeneration,
                10,
                BillingMode::Metered,
                true,
            )],
        )
        .unwrap();
        assert!(
            FrozenDispatchPricingV3::try_new(rating.clone(), Some(credit()), None, &[]).is_ok()
        );
        let fact = |size| KnownDispatchPriceFactV3 {
            component_id: 1,
            selector: PriceSelectorV2::Usage {
                key: IMAGE_OUTPUT_FINAL,
            },
            tier_basis_quantity: None,
            image_spec: Some(ImageSpec {
                width: Some(ImageSpecValue {
                    value: size,
                    source: ImageSpecSource::RequestDeclared,
                }),
                height: Some(ImageSpecValue {
                    value: size,
                    source: ImageSpecSource::RequestDeclared,
                }),
                ..ImageSpec::default()
            }),
        };
        assert!(
            FrozenDispatchPricingV3::try_new(rating.clone(), Some(credit()), None, &[fact(1024)])
                .is_ok()
        );
        assert_eq!(
            FrozenDispatchPricingV3::try_new(rating, Some(credit()), None, &[fact(512)]),
            Err(DispatchPricingAdmissionError::KnownPriceUnavailable(
                PriceSelectionError::UnmatchedSpec
            ))
        );
    }

    #[test]
    fn metered_tool_cannot_bypass_credit_fx_or_price_readiness() {
        let rating = RatingContextV3::try_new(
            "r",
            10,
            currency("CNY"),
            vec![
                component(
                    1,
                    UsageComponentRole::Primary,
                    BillingScene::Conversation,
                    10,
                    BillingMode::Free,
                    false,
                ),
                component(
                    2,
                    UsageComponentRole::HostedImageTool,
                    BillingScene::HostedImageTool,
                    20,
                    BillingMode::Metered,
                    false,
                ),
            ],
        )
        .unwrap();
        assert_eq!(
            FrozenDispatchPricingV3::try_new(rating.clone(), None, None, &[]),
            Err(DispatchPricingAdmissionError::InvalidCredit)
        );
        let mut empty = credit();
        empty.available_amount_picos = 0;
        assert_eq!(
            FrozenDispatchPricingV3::try_new(rating, Some(empty), None, &[]),
            Err(DispatchPricingAdmissionError::CreditExhausted)
        );
    }
}
