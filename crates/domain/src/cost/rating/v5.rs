//! Rating V5 freezes the selected schedule version before calculating cost.
//! Existing V4 price arithmetic is reused on a selected immutable profile;
//! the V5 fingerprint and CostFact carry the original Rate Card and schedule
//! identities rather than a synthetic V2 pricing identity.

use serde::Serialize;
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    cost::{
        pricing_schedule::{MatchReasonV1, PricingScheduleError, PricingScheduleVersionV1},
        rate_card::{
            CurrencyCode,
            v3::{RateCardV3Error, SelectedPriceProfileV3, ValidatedPricingPayloadV3},
        },
        rating::v4::{
            ComponentBillingContextV3, ComponentRatingContextV3, CostComponentV4, CostFactStatusV4,
            CostFactV4, CostIssueV4, CurrencySubtotalV4, FrozenFxConversionV2,
            FrozenPricingAdjustmentV2, FrozenRateCardV2, RatingContextV3, RatingV4Error,
            rate_cost_fact_v4,
        },
    },
    enums::BillingMode,
    usage::v2::{RequestUsageFact, UsageComponentIdentity},
};

pub const RATING_CONTEXT_V4_SCHEMA_VERSION: u16 = 4;
pub const COST_FACT_V5_SCHEMA_VERSION: u16 = 5;
pub const RATING_ENGINE_V5_VERSION: u16 = 5;
pub const RATING_INPUT_V5_DIGEST_DOMAIN: &str = "rating.input.v5";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FrozenScheduleSelectionV1 {
    pub schedule_id: i64,
    pub version_id: i64,
    pub version_no: i64,
    pub effective_from: i64,
    pub digest: String,
    pub matched: bool,
    pub reason: MatchReasonV1,
}

impl FrozenScheduleSelectionV1 {
    pub fn from_version(
        version: &PricingScheduleVersionV1,
        pricing_at: i64,
    ) -> Result<Self, RatingV5Error> {
        if version.id <= 0
            || version.schedule_id <= 0
            || version.version_no <= 0
            || version.cancelled_at.is_some()
            || version.effective_from > pricing_at
        {
            return Err(RatingV5Error::InvalidSchedule);
        }
        let preview = version.preview_at(pricing_at)?;
        Ok(Self {
            schedule_id: version.schedule_id,
            version_id: version.id,
            version_no: version.version_no,
            effective_from: version.effective_from,
            digest: version.payload_digest.to_hex(),
            matched: preview.matched,
            reason: preview.reason,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenRateCardV3 {
    rate_card_id: i64,
    rate_card_version_id: i64,
    rate_card_version_no: i64,
    effective_from: i64,
    currency: CurrencyCode,
    pricing: ValidatedPricingPayloadV3,
    schedule: Option<FrozenScheduleSelectionV1>,
    selection_at: i64,
}

impl FrozenRateCardV3 {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        rate_card_id: i64,
        rate_card_version_id: i64,
        rate_card_version_no: i64,
        effective_from: i64,
        currency: CurrencyCode,
        pricing: ValidatedPricingPayloadV3,
        schedule_version: Option<&PricingScheduleVersionV1>,
        scene: crate::model::BillingScene,
        pricing_at: i64,
    ) -> Result<Self, RatingV5Error> {
        if rate_card_id <= 0
            || rate_card_version_id <= 0
            || rate_card_version_no <= 0
            || effective_from < 0
            || effective_from > pricing_at
            || pricing.scene() != scene
        {
            return Err(RatingV5Error::InvalidRateCard);
        }
        let schedule = match (pricing.schedule_id(), schedule_version) {
            (Some(expected_id), Some(version)) if version.schedule_id == expected_id => Some(
                FrozenScheduleSelectionV1::from_version(version, pricing_at)?,
            ),
            (None, None) => None,
            _ => return Err(RatingV5Error::InvalidSchedule),
        };
        Ok(Self {
            rate_card_id,
            rate_card_version_id,
            rate_card_version_no,
            effective_from,
            currency,
            pricing,
            schedule,
            selection_at: pricing_at,
        })
    }

    pub const fn rate_card_id(&self) -> i64 {
        self.rate_card_id
    }
    pub const fn rate_card_version_id(&self) -> i64 {
        self.rate_card_version_id
    }
    pub const fn rate_card_version_no(&self) -> i64 {
        self.rate_card_version_no
    }
    pub const fn effective_from(&self) -> i64 {
        self.effective_from
    }
    pub fn currency(&self) -> &CurrencyCode {
        &self.currency
    }
    pub fn pricing(&self) -> &ValidatedPricingPayloadV3 {
        &self.pricing
    }
    pub fn schedule(&self) -> Option<&FrozenScheduleSelectionV1> {
        self.schedule.as_ref()
    }
    pub const fn selection_at(&self) -> i64 {
        self.selection_at
    }

    pub fn selected_profile(&self) -> Result<SelectedPriceProfileV3, RatingV5Error> {
        Ok(self
            .pricing
            .selected_profile(self.schedule.as_ref().map(|schedule| schedule.matched))?
            .0)
    }

    fn selected_v2_card(
        &self,
        scene: crate::model::BillingScene,
        pricing_at: i64,
    ) -> Result<FrozenRateCardV2, RatingV5Error> {
        if self.selection_at != pricing_at {
            return Err(RatingV5Error::InvalidSchedule);
        }
        let pricing = self.pricing.selected_v2_standard_pricing(
            self.schedule.as_ref().map(|schedule| schedule.matched),
        )?;
        Ok(FrozenRateCardV2::try_new(
            self.rate_card_id,
            self.rate_card_version_id,
            self.rate_card_version_no,
            self.effective_from,
            self.currency.clone(),
            pricing,
            scene,
        )?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrozenRateCardAny {
    V2(FrozenRateCardV2),
    V3(FrozenRateCardV3),
}

impl FrozenRateCardAny {
    pub(super) fn selected_v2_card(
        &self,
        scene: crate::model::BillingScene,
        pricing_at: i64,
    ) -> Result<FrozenRateCardV2, RatingV5Error> {
        match self {
            Self::V2(card) => Ok(card.clone()),
            Self::V3(card) => card.selected_v2_card(scene, pricing_at),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComponentBillingContextV4 {
    Free {
        retained_rate_card_id: Option<i64>,
        retained_rate_card_version_id: Option<i64>,
    },
    Metered {
        rate_card: Option<FrozenRateCardAny>,
        adjustment: Option<FrozenPricingAdjustmentV2>,
    },
}

impl ComponentBillingContextV4 {
    pub const fn mode(&self) -> BillingMode {
        match self {
            Self::Free { .. } => BillingMode::Free,
            Self::Metered { .. } => BillingMode::Metered,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentRatingContextV4 {
    pub identity: UsageComponentIdentity,
    pub billing: ComponentBillingContextV4,
    pub fx: Option<FrozenFxConversionV2>,
}

impl ComponentRatingContextV4 {
    fn calculation_component(
        &self,
        account_currency: &CurrencyCode,
        pricing_at: i64,
    ) -> Result<ComponentRatingContextV3, RatingV5Error> {
        let billing = match &self.billing {
            ComponentBillingContextV4::Free {
                retained_rate_card_id,
                retained_rate_card_version_id,
            } => ComponentBillingContextV3::Free {
                retained_rate_card_id: *retained_rate_card_id,
                retained_rate_card_version_id: *retained_rate_card_version_id,
            },
            ComponentBillingContextV4::Metered {
                rate_card,
                adjustment,
            } => ComponentBillingContextV3::Metered {
                rate_card: rate_card
                    .as_ref()
                    .map(|card| card.selected_v2_card(self.identity.scene, pricing_at))
                    .transpose()?,
                adjustment: *adjustment,
            },
        };
        Ok(ComponentRatingContextV3::try_new(
            self.identity.clone(),
            billing,
            self.fx.clone(),
            account_currency,
            pricing_at,
        )?)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatingContextV4 {
    request_id: String,
    pricing_at: i64,
    account_currency: CurrencyCode,
    components: Vec<ComponentRatingContextV4>,
    calculation_context: RatingContextV3,
}

impl RatingContextV4 {
    pub fn try_new(
        request_id: impl Into<String>,
        pricing_at: i64,
        account_currency: CurrencyCode,
        mut components: Vec<ComponentRatingContextV4>,
    ) -> Result<Self, RatingV5Error> {
        components.sort_by_key(|component| component.identity.component_id);
        let calculation_components = components
            .iter()
            .map(|component| component.calculation_component(&account_currency, pricing_at))
            .collect::<Result<Vec<_>, _>>()?;
        let request_id = request_id.into();
        let calculation_context = RatingContextV3::try_new(
            request_id.clone(),
            pricing_at,
            account_currency.clone(),
            calculation_components,
        )?;
        Ok(Self {
            request_id,
            pricing_at,
            account_currency,
            components,
            calculation_context,
        })
    }

    pub const fn schema_version(&self) -> u16 {
        RATING_CONTEXT_V4_SCHEMA_VERSION
    }
    pub fn request_id(&self) -> &str {
        &self.request_id
    }
    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub fn account_currency(&self) -> &CurrencyCode {
        &self.account_currency
    }
    pub fn components(&self) -> &[ComponentRatingContextV4] {
        &self.components
    }
    pub fn component(&self, component_id: u16) -> Option<&ComponentRatingContextV4> {
        self.components
            .iter()
            .find(|component| component.identity.component_id == component_id)
    }
    pub fn is_dispatch_ready(&self) -> bool {
        self.calculation_context.is_dispatch_ready()
    }
    pub fn calculation_context(&self) -> &RatingContextV3 {
        &self.calculation_context
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RateCardKindV5 {
    V2,
    V3,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostComponentV5 {
    pub cost: CostComponentV4,
    pub rate_card_kind: Option<RateCardKindV5>,
    pub rate_card_id: Option<i64>,
    pub rate_card_version_id: Option<i64>,
    pub schedule: Option<FrozenScheduleSelectionV1>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactV5 {
    schema_version: u16,
    engine_version: u16,
    request_id: String,
    pricing_at: i64,
    status: CostFactStatusV4,
    components: Vec<CostComponentV5>,
    original_currency_subtotals: Vec<CurrencySubtotalV4>,
    issues: Vec<CostIssueV4>,
    input_digest: String,
    #[serde(skip)]
    calculation_fact: CostFactV4,
}

impl CostFactV5 {
    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }
    pub const fn engine_version(&self) -> u16 {
        self.engine_version
    }
    pub fn request_id(&self) -> &str {
        &self.request_id
    }
    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub const fn status(&self) -> CostFactStatusV4 {
        self.status
    }
    pub fn components(&self) -> &[CostComponentV5] {
        &self.components
    }
    pub fn original_currency_subtotals(&self) -> &[CurrencySubtotalV4] {
        &self.original_currency_subtotals
    }
    pub fn issues(&self) -> &[CostIssueV4] {
        &self.issues
    }
    pub fn input_digest(&self) -> &str {
        &self.input_digest
    }
    pub fn has_unknown_exposure(&self) -> bool {
        self.calculation_fact.has_unknown_exposure()
    }
    pub fn calculation_fact(&self) -> &CostFactV4 {
        &self.calculation_fact
    }
}

pub fn rate_cost_fact_v5(
    usage: &RequestUsageFact,
    context: &RatingContextV4,
) -> Result<CostFactV5, RatingV5Error> {
    let calculation_fact = rate_cost_fact_v4(usage, context.calculation_context())?;
    let mut components = Vec::with_capacity(calculation_fact.components().len());
    for cost in calculation_fact.components() {
        let component = context
            .component(cost.component_id)
            .ok_or(RatingV5Error::ComponentMismatch)?;
        let (rate_card_kind, rate_card_id, rate_card_version_id, schedule) =
            match &component.billing {
                ComponentBillingContextV4::Free { .. }
                | ComponentBillingContextV4::Metered {
                    rate_card: None, ..
                } => (None, None, None, None),
                ComponentBillingContextV4::Metered {
                    rate_card: Some(FrozenRateCardAny::V2(card)),
                    ..
                } => (
                    Some(RateCardKindV5::V2),
                    Some(card.rate_card_id),
                    Some(card.rate_card_version_id),
                    None,
                ),
                ComponentBillingContextV4::Metered {
                    rate_card: Some(FrozenRateCardAny::V3(card)),
                    ..
                } => (
                    Some(RateCardKindV5::V3),
                    Some(card.rate_card_id),
                    Some(card.rate_card_version_id),
                    card.schedule.clone(),
                ),
            };
        components.push(CostComponentV5 {
            cost: cost.clone(),
            rate_card_kind,
            rate_card_id,
            rate_card_version_id,
            schedule,
        });
    }
    Ok(CostFactV5 {
        schema_version: COST_FACT_V5_SCHEMA_VERSION,
        engine_version: RATING_ENGINE_V5_VERSION,
        request_id: calculation_fact.request_id().to_owned(),
        pricing_at: calculation_fact.pricing_at(),
        status: calculation_fact.status(),
        components,
        original_currency_subtotals: calculation_fact.original_currency_subtotals().to_vec(),
        issues: calculation_fact.issues().to_vec(),
        input_digest: rating_input_digest_v5(usage, context)?.to_hex(),
        calculation_fact,
    })
}

fn rating_input_digest_v5(
    usage: &RequestUsageFact,
    context: &RatingContextV4,
) -> Result<ContentDigest, RatingV5Error> {
    #[derive(Serialize)]
    struct CardProjection<'a> {
        kind: Option<RateCardKindV5>,
        rate_card_id: Option<i64>,
        version_id: Option<i64>,
        version_no: Option<i64>,
        effective_from: Option<i64>,
        currency: Option<&'a CurrencyCode>,
        pricing_digest: Option<String>,
        schedule: Option<&'a FrozenScheduleSelectionV1>,
    }
    #[derive(Serialize)]
    struct ComponentProjection<'a> {
        identity: &'a UsageComponentIdentity,
        billing_mode: BillingMode,
        card: CardProjection<'a>,
        adjustment: Option<FrozenPricingAdjustmentV2>,
        fx: &'a Option<FrozenFxConversionV2>,
    }
    #[derive(Serialize)]
    struct InputProjection<'a> {
        schema_version: u16,
        request_id: &'a str,
        pricing_at: i64,
        account_currency: &'a CurrencyCode,
        usage_digest: String,
        components: Vec<ComponentProjection<'a>>,
    }
    let usage_bytes = usage
        .canonical_json()
        .map_err(|_| RatingV5Error::Fingerprint)?;
    let usage_canonical = CanonicalJsonCodec::try_new(
        crate::usage::v2::MAX_REQUEST_USAGE_FACT_BYTES,
        MAX_CANONICAL_JSON_DEPTH,
    )
    .map_err(|_| RatingV5Error::Fingerprint)?
    .canonicalize(&usage_bytes)
    .map_err(|_| RatingV5Error::Fingerprint)?;
    let usage_digest = ContentDigest::compute("usage.fact.v2", 2, &usage_canonical)
        .map_err(|_| RatingV5Error::Fingerprint)?;
    let components = context
        .components
        .iter()
        .map(|component| {
            let (card, adjustment) = match &component.billing {
                ComponentBillingContextV4::Free {
                    retained_rate_card_id,
                    retained_rate_card_version_id,
                } => (
                    CardProjection {
                        kind: None,
                        rate_card_id: *retained_rate_card_id,
                        version_id: *retained_rate_card_version_id,
                        version_no: None,
                        effective_from: None,
                        currency: None,
                        pricing_digest: None,
                        schedule: None,
                    },
                    None,
                ),
                ComponentBillingContextV4::Metered {
                    rate_card,
                    adjustment,
                } => {
                    let card = match rate_card {
                        Some(FrozenRateCardAny::V2(card)) => CardProjection {
                            kind: Some(RateCardKindV5::V2),
                            rate_card_id: Some(card.rate_card_id),
                            version_id: Some(card.rate_card_version_id),
                            version_no: Some(card.rate_card_version_no),
                            effective_from: Some(card.effective_from),
                            currency: Some(&card.currency),
                            pricing_digest: Some(card.pricing.digest().to_hex()),
                            schedule: None,
                        },
                        Some(FrozenRateCardAny::V3(card)) => CardProjection {
                            kind: Some(RateCardKindV5::V3),
                            rate_card_id: Some(card.rate_card_id),
                            version_id: Some(card.rate_card_version_id),
                            version_no: Some(card.rate_card_version_no),
                            effective_from: Some(card.effective_from),
                            currency: Some(&card.currency),
                            pricing_digest: Some(card.pricing.digest().to_hex()),
                            schedule: card.schedule.as_ref(),
                        },
                        None => CardProjection {
                            kind: None,
                            rate_card_id: None,
                            version_id: None,
                            version_no: None,
                            effective_from: None,
                            currency: None,
                            pricing_digest: None,
                            schedule: None,
                        },
                    };
                    (card, *adjustment)
                }
            };
            ComponentProjection {
                identity: &component.identity,
                billing_mode: component.billing.mode(),
                card,
                adjustment,
                fx: &component.fx,
            }
        })
        .collect();
    let projection = InputProjection {
        schema_version: RATING_CONTEXT_V4_SCHEMA_VERSION,
        request_id: &context.request_id,
        pricing_at: context.pricing_at,
        account_currency: &context.account_currency,
        usage_digest: usage_digest.to_hex(),
        components,
    };
    let canonical = CanonicalJsonCodec::try_new(1024 * 1024, MAX_CANONICAL_JSON_DEPTH)
        .map_err(|_| RatingV5Error::Fingerprint)?
        .encode(&projection)
        .map_err(|_| RatingV5Error::Fingerprint)?;
    ContentDigest::compute(
        RATING_INPUT_V5_DIGEST_DOMAIN,
        RATING_ENGINE_V5_VERSION.into(),
        &canonical,
    )
    .map_err(|_| RatingV5Error::Fingerprint)
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RatingV5Error {
    #[error("Rate Card selection is invalid")]
    InvalidRateCard,
    #[error("schedule selection is invalid")]
    InvalidSchedule,
    #[error("rating component graph disagrees")]
    ComponentMismatch,
    #[error("rating input fingerprint failed")]
    Fingerprint,
    #[error(transparent)]
    LegacyRating(#[from] RatingV4Error),
    #[error(transparent)]
    RateCard(#[from] RateCardV3Error),
    #[error(transparent)]
    Schedule(#[from] PricingScheduleError),
}

#[cfg(test)]
mod tests;
