//! Pricing V4 capture contracts for RatingContext V6 / CostFact V7.
pub use super::v6::{CostComponentStatusV6 as CostComponentStatusV7, CostIssueV6 as CostIssueV7};
use super::{
    v4::{
        CostFactStatusV4, CostIssueCodeV4, CostIssueV4, CostLineV4, CurrencySubtotalV4,
        FrozenFxConversionV2, FrozenPricingAdjustmentV2, MAX_COST_COMPONENTS_V4,
        MAX_COST_ISSUES_V4, RatingV4Error,
    },
    v6::{FrozenAccountingProfileV1, KnownDispatchPriceIssueV1, PricingUnavailableReason},
};
use crate::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    cost::accounting::AccountingMode,
    usage::v2::{
        RequestUsageFact, UsageComponentIdentity, UsageComponentRole, UsageFactApplicability,
    },
};
use crate::{
    cost::{
        pricing_schedule::{MatchReasonV1, PricingScheduleError, v2::PricingScheduleVersionV2},
        rate_card::{
            CurrencyCode,
            v4::{SelectedPriceProfileV4, ValidatedPricingPayloadV4},
        },
    },
    model::BillingScene,
};
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

pub const RATING_CONTEXT_V6_SCHEMA_VERSION: u16 = 6;
pub const COST_FACT_V7_SCHEMA_VERSION: u16 = 7;
pub const RATING_ENGINE_V7_VERSION: u16 = 7;
pub const RATING_INPUT_V7_DIGEST_DOMAIN: &str = "rating.input.v7";

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RatingV7Error {
    #[error("frozen V4 Rate Card identity, scene or time is invalid")]
    InvalidRateCard,
    #[error("frozen V2 schedule identity, content or selection is invalid")]
    InvalidSchedule,
    #[error("invalid valuation context")]
    InvalidContext,
    #[error("invalid frozen accounting profile")]
    InvalidProfile,
    #[error("invalid frozen price")]
    InvalidPrice,
    #[error("invalid wallet context")]
    InvalidWalletContext,
    #[error("usage identities disagree with frozen context")]
    ComponentMismatch,
    #[error("valuation overflow")]
    ArithmeticOverflow,
    #[error("valuation issue limit exceeded")]
    IssueLimitExceeded,
    #[error("valuation canonical encoding failed")]
    CanonicalEncoding,
    #[error(transparent)]
    Calculation(#[from] RatingV4Error),
    #[error(transparent)]
    Profile(#[from] super::v6::RatingV6Error),
}
impl From<PricingScheduleError> for RatingV7Error {
    fn from(_: PricingScheduleError) -> Self {
        Self::InvalidSchedule
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FrozenScheduleSelectionV2 {
    pub schedule_id: i64,
    pub version_id: i64,
    pub effective_from: i64,
    pub pricing_at: i64,
    pub digest: String,
    pub matched: bool,
    pub reason: MatchReasonV1,
}
impl FrozenScheduleSelectionV2 {
    pub fn from_version(
        version: &PricingScheduleVersionV2,
        pricing_at: i64,
    ) -> Result<Self, RatingV7Error> {
        if pricing_at < 0 || version.cancelled_at.is_some() || version.effective_from > pricing_at {
            return Err(RatingV7Error::InvalidSchedule);
        }
        let preview = version.preview_at(pricing_at)?;
        Ok(Self {
            schedule_id: version.schedule_id,
            version_id: version.id,
            effective_from: version.effective_from,
            pricing_at,
            digest: version.payload_digest.to_hex(),
            matched: preview.matched,
            reason: preview.reason,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenRateCardV4 {
    rate_card_id: i64,
    version_id: i64,
    effective_from: i64,
    currency: CurrencyCode,
    pricing: ValidatedPricingPayloadV4,
    schedule: Option<FrozenScheduleSelectionV2>,
    pricing_at: i64,
}
impl FrozenRateCardV4 {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        rate_card_id: i64,
        version_id: i64,
        effective_from: i64,
        currency: CurrencyCode,
        pricing: ValidatedPricingPayloadV4,
        schedule_version: Option<&PricingScheduleVersionV2>,
        scene: BillingScene,
        pricing_at: i64,
    ) -> Result<Self, RatingV7Error> {
        if rate_card_id <= 0
            || version_id <= 0
            || effective_from < 0
            || effective_from > pricing_at
            || pricing.scene() != scene
        {
            return Err(RatingV7Error::InvalidRateCard);
        }
        let schedule = match (pricing.schedule_id(), schedule_version) {
            (Some(id), Some(version)) if id == version.schedule_id => Some(
                FrozenScheduleSelectionV2::from_version(version, pricing_at)?,
            ),
            (None, None) => None,
            _ => return Err(RatingV7Error::InvalidSchedule),
        };
        Ok(Self {
            rate_card_id,
            version_id,
            effective_from,
            currency,
            pricing,
            schedule,
            pricing_at,
        })
    }
    pub const fn rate_card_id(&self) -> i64 {
        self.rate_card_id
    }
    pub const fn version_id(&self) -> i64 {
        self.version_id
    }
    pub const fn effective_from(&self) -> i64 {
        self.effective_from
    }
    pub fn currency(&self) -> &CurrencyCode {
        &self.currency
    }
    pub fn pricing(&self) -> &ValidatedPricingPayloadV4 {
        &self.pricing
    }
    pub fn schedule(&self) -> Option<&FrozenScheduleSelectionV2> {
        self.schedule.as_ref()
    }
    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub fn selected_profile(&self) -> SelectedPriceProfileV4 {
        self.pricing
            .selected_profile(self.schedule.as_ref().map(|s| s.matched))
            .expect("validated frozen schedule binding")
            .0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenValuationPriceV2 {
    pub rate_card: FrozenRateCardV4,
    pub adjustment: Option<FrozenPricingAdjustmentV2>,
    pub dispatch_price_issues: Vec<KnownDispatchPriceIssueV1>,
}
impl Serialize for FrozenValuationPriceV2 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            schema_version: u16,
            rate_card_id: i64,
            version_id: i64,
            effective_from: i64,
            currency: &'a CurrencyCode,
            pricing_canonical: &'a str,
            pricing_digest: String,
            schedule_id: Option<i64>,
            schedule: Option<&'a FrozenScheduleSelectionV2>,
            adjustment: Option<FrozenPricingAdjustmentV2>,
            #[serde(skip_serializing_if = "<[KnownDispatchPriceIssueV1]>::is_empty")]
            dispatch_price_issues: &'a [KnownDispatchPriceIssueV1],
        }
        Wire {
            schema_version: 4,
            rate_card_id: self.rate_card_id(),
            version_id: self.version_id(),
            effective_from: self.rate_card.effective_from(),
            currency: self.currency(),
            pricing_canonical: self.rate_card.pricing().canonical(),
            pricing_digest: self.rate_card.pricing().digest().to_hex(),
            schedule_id: self.rate_card.pricing().schedule_id(),
            schedule: self.schedule(),
            adjustment: self.adjustment,
            dispatch_price_issues: &self.dispatch_price_issues,
        }
        .serialize(serializer)
    }
}
impl FrozenValuationPriceV2 {
    pub fn rate_card_id(&self) -> i64 {
        self.rate_card.rate_card_id()
    }
    pub fn version_id(&self) -> i64 {
        self.rate_card.version_id()
    }
    pub const fn schema_version(&self) -> u16 {
        4
    }
    pub fn currency(&self) -> &CurrencyCode {
        self.rate_card.currency()
    }
    pub fn schedule(&self) -> Option<&FrozenScheduleSelectionV2> {
        self.rate_card.schedule()
    }
    pub fn selected_profile(
        &self,
        pricing_at: i64,
    ) -> Result<SelectedPriceProfileV4, RatingV7Error> {
        if self.rate_card.pricing_at() != pricing_at {
            return Err(RatingV7Error::InvalidPrice);
        }
        Ok(self.rate_card.selected_profile())
    }
    pub fn profile(&self) -> &crate::cost::rate_card::v4::PriceProfileV4 {
        self.rate_card
            .pricing()
            .selected_profile(self.schedule().map(|s| s.matched))
            .expect("validated freeze")
            .1
    }
    fn validate_for(
        &self,
        identity: &UsageComponentIdentity,
        at: i64,
    ) -> Result<(), RatingV7Error> {
        if self.rate_card.pricing_at() != at || self.rate_card.pricing().scene() != identity.scene {
            return Err(RatingV7Error::InvalidPrice);
        }
        if let Some(a) = self.adjustment {
            FrozenPricingAdjustmentV2::try_new(a.adjustment_id, a.model_id, a.factor_ppm)?;
            if a.model_id != identity.model_id {
                return Err(RatingV7Error::InvalidPrice);
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "value", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FrozenComponentPricingV2 {
    Ready(FrozenValuationPriceV2),
    Unavailable(PricingUnavailableReason),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComponentRatingContextV6 {
    pub identity: UsageComponentIdentity,
    pub profile: FrozenAccountingProfileV1,
    pub pricing: FrozenComponentPricingV2,
    pub wallet_fx: Option<FrozenFxConversionV2>,
}

impl ComponentRatingContextV6 {
    pub const fn accounting_mode(&self) -> AccountingMode {
        self.profile.accounting_mode
    }
    pub const fn valuation_ready(&self) -> bool {
        matches!(self.pricing, FrozenComponentPricingV2::Ready(_))
    }
    pub fn wallet_admission_ready(&self) -> bool {
        !self.accounting_mode().requires_wallet()
            || (matches!(&self.pricing, FrozenComponentPricingV2::Ready(price) if price.dispatch_price_issues.is_empty())
                && self
                    .wallet_fx
                    .as_ref()
                    .is_some_and(FrozenFxConversionV2::is_resolved))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RatingContextV6 {
    schema_version: u16,
    request_id: String,
    pricing_at: i64,
    account_currency: Option<CurrencyCode>,
    components: Vec<ComponentRatingContextV6>,
}

impl RatingContextV6 {
    pub fn try_new(
        request_id: impl Into<String>,
        pricing_at: i64,
        account_currency: Option<CurrencyCode>,
        mut components: Vec<ComponentRatingContextV6>,
    ) -> Result<Self, RatingV7Error> {
        let request_id = request_id.into();
        if request_id.is_empty()
            || request_id.len() > 128
            || pricing_at < 0
            || components.is_empty()
            || components.len() > MAX_COST_COMPONENTS_V4
        {
            return Err(RatingV7Error::InvalidContext);
        }
        components.sort_by_key(|v| v.identity.component_id);
        let mut ids = BTreeSet::new();
        let mut fx_facts = BTreeMap::new();
        let mut primary = 0;
        for component in &components {
            let i = &component.identity;
            UsageComponentIdentity::new(
                i.component_id,
                i.role,
                i.scene,
                i.provider_id,
                i.model_id,
                i.model_version_id,
                i.public_name.as_str(),
                i.upstream_model_name.as_str(),
            )
            .map_err(|_| RatingV7Error::InvalidContext)?;
            if !ids.insert(i.component_id) {
                return Err(RatingV7Error::InvalidContext);
            }
            primary += usize::from(i.role == UsageComponentRole::Primary);
            component.profile.validate_for(i)?;
            match &component.pricing {
                FrozenComponentPricingV2::Ready(price) => {
                    price.validate_for(i, pricing_at)?;
                    if price.dispatch_price_issues.len() > MAX_COST_ISSUES_V4 {
                        return Err(RatingV7Error::IssueLimitExceeded);
                    }
                    let mut selectors = BTreeSet::new();
                    for issue in &price.dispatch_price_issues {
                        let fact = &issue.fact;
                        if fact.component_id != i.component_id
                            || !selectors.insert(fact.selector)
                            || price
                                .profile()
                                .select_price_for_dispatch(
                                    fact.selector,
                                    fact.tier_basis_quantity,
                                    fact.image_spec.as_ref(),
                                )
                                .err()
                                != Some(issue.reason)
                        {
                            return Err(RatingV7Error::InvalidPrice);
                        }
                    }
                    if component.profile.rate_card_id != Some(price.rate_card_id()) {
                        return Err(RatingV7Error::InvalidProfile);
                    }
                    if let Some(fx) = &component.wallet_fx {
                        if !component.accounting_mode().requires_wallet() {
                            return Err(RatingV7Error::InvalidWalletContext);
                        }
                        let target = account_currency
                            .as_ref()
                            .ok_or(RatingV7Error::InvalidWalletContext)?;
                        fx.validate_for(price.currency(), target, pricing_at)?;
                        if let FrozenFxConversionV2::Rate {
                            fx_rate_fact_id,
                            base_currency,
                            quote_currency,
                            ratio,
                            observed_at,
                        } = fx
                        {
                            FrozenFxConversionV2::rate(
                                *fx_rate_fact_id,
                                base_currency.clone(),
                                quote_currency.clone(),
                                *ratio,
                                *observed_at,
                            )?;
                            if fx_facts
                                .insert(*fx_rate_fact_id, fx.clone())
                                .is_some_and(|old| old != *fx)
                            {
                                return Err(RatingV7Error::InvalidWalletContext);
                            }
                        }
                        if let FrozenFxConversionV2::Missing {
                            base_currency,
                            quote_currency,
                        } = fx
                        {
                            FrozenFxConversionV2::missing(
                                base_currency.clone(),
                                quote_currency.clone(),
                            )?;
                        }
                    }
                }
                FrozenComponentPricingV2::Unavailable(reason) => {
                    if component.wallet_fx.is_some()
                        || ((*reason == PricingUnavailableReason::MissingBinding)
                            != component.profile.rate_card_id.is_none())
                    {
                        return Err(RatingV7Error::InvalidPrice);
                    }
                }
            }
        }
        if primary != 1
            || (account_currency.is_some()
                && !components
                    .iter()
                    .any(|v| v.accounting_mode().requires_wallet()))
        {
            return Err(RatingV7Error::InvalidContext);
        }
        Ok(Self {
            schema_version: RATING_CONTEXT_V6_SCHEMA_VERSION,
            request_id,
            pricing_at,
            account_currency,
            components,
        })
    }
    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }
    pub fn request_id(&self) -> &str {
        &self.request_id
    }
    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }
    pub fn account_currency(&self) -> Option<&CurrencyCode> {
        self.account_currency.as_ref()
    }
    pub fn components(&self) -> &[ComponentRatingContextV6] {
        &self.components
    }
    pub fn component(&self, id: u16) -> Option<&ComponentRatingContextV6> {
        self.components
            .iter()
            .find(|v| v.identity.component_id == id)
    }
    pub fn requires_wallet(&self) -> bool {
        self.components
            .iter()
            .any(|v| v.accounting_mode().requires_wallet())
    }
    pub fn is_dispatch_ready(&self) -> bool {
        self.components
            .iter()
            .all(ComponentRatingContextV6::wallet_admission_ready)
    }

    pub fn fingerprint(&self) -> Result<String, RatingV7Error> {
        let canonical = CanonicalJsonCodec::try_new(32 * 1024 * 1024, MAX_CANONICAL_JSON_DEPTH)
            .map_err(|_| RatingV7Error::CanonicalEncoding)?
            .encode(self)
            .map_err(|_| RatingV7Error::CanonicalEncoding)?;
        ContentDigest::compute(
            "rating.context.v6",
            u32::from(RATING_CONTEXT_V6_SCHEMA_VERSION),
            &canonical,
        )
        .map(|digest| digest.to_hex())
        .map_err(|_| RatingV7Error::CanonicalEncoding)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostComponentV7 {
    pub component_id: u16,
    pub role: UsageComponentRole,
    pub scene: BillingScene,
    pub model_id: i64,
    pub model_version_id: i64,
    pub profile: FrozenAccountingProfileV1,
    pub status: CostComponentStatusV7,
    pub currency: Option<CurrencyCode>,
    pub pre_adjustment_amount_picos: Option<i64>,
    pub adjustment_factor_ppm: Option<i64>,
    pub adjusted_amount_picos: Option<i64>,
    pub rate_card_id: Option<i64>,
    pub rate_card_version_id: Option<i64>,
    pub rate_card_schema_version: Option<u16>,
    pub price_profile: Option<SelectedPriceProfileV4>,
    pub schedule: Option<FrozenScheduleSelectionV2>,
    pub lines: Vec<CostLineV4>,
    pub issues: Vec<CostIssueV7>,
}

impl CostComponentV7 {
    pub const fn accounting_mode(&self) -> AccountingMode {
        self.profile.accounting_mode
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactV7 {
    schema_version: u16,
    engine_version: u16,
    request_id: String,
    pricing_at: i64,
    status: CostFactStatusV4,
    components: Vec<CostComponentV7>,
    original_currency_subtotals: Vec<CurrencySubtotalV4>,
    issues: Vec<CostIssueV7>,
    input_digest: String,
    rating_context_digest: String,
}

impl CostFactV7 {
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
    pub fn components(&self) -> &[CostComponentV7] {
        &self.components
    }
    pub fn original_currency_subtotals(&self) -> &[CurrencySubtotalV4] {
        &self.original_currency_subtotals
    }
    pub fn issues(&self) -> &[CostIssueV7] {
        &self.issues
    }
    pub fn input_digest(&self) -> &str {
        &self.input_digest
    }
    pub fn rating_context_digest(&self) -> &str {
        &self.rating_context_digest
    }
}

pub fn rate_cost_fact_v7(
    usage: &RequestUsageFact,
    context: &RatingContextV6,
) -> Result<CostFactV7, RatingV7Error> {
    let applicable = usage.applicability() != UsageFactApplicability::NotApplicable;
    let mut components = Vec::new();
    let mut issues = Vec::new();
    let mut subtotals = BTreeMap::<CurrencyCode, i64>::new();
    if applicable {
        if usage.components().len() != context.components.len() {
            return Err(RatingV7Error::ComponentMismatch);
        }
        for component in &context.components {
            let observed = usage
                .components()
                .iter()
                .find(|v| v.identity() == &component.identity)
                .ok_or(RatingV7Error::ComponentMismatch)?;
            let identity = &component.identity;
            let mut cost = CostComponentV7 {
                component_id: identity.component_id,
                role: identity.role,
                scene: identity.scene,
                model_id: identity.model_id,
                model_version_id: identity.model_version_id,
                profile: component.profile.clone(),
                status: CostComponentStatusV7::Unrated,
                currency: None,
                pre_adjustment_amount_picos: None,
                adjustment_factor_ppm: None,
                adjusted_amount_picos: None,
                rate_card_id: None,
                rate_card_version_id: None,
                rate_card_schema_version: None,
                price_profile: None,
                schedule: None,
                lines: vec![],
                issues: vec![],
            };
            match &component.pricing {
                FrozenComponentPricingV2::Unavailable(reason) => {
                    cost.issues.push(CostIssueV7::PriceUnavailable {
                        component_id: identity.component_id,
                        reason: *reason,
                    })
                }
                FrozenComponentPricingV2::Ready(price) => {
                    price.validate_for(identity, context.pricing_at)?;
                    let images = observed
                        .image_results()
                        .iter()
                        .map(|r| crate::cost::price_calculation::PriceCalculationImage {
                            final_output: r.class == crate::usage::v2::ImageResultClass::Final,
                            upstream_produced: r.upstream_produced,
                            spec: r.spec.as_ref(),
                            native_id: Some(r.identity.native_id.as_str()),
                        })
                        .collect::<Vec<_>>();
                    let calculation = crate::cost::price_calculation::v4::calculate_price_v4(
                        crate::cost::price_calculation::v4::PriceCalculationInputV4 {
                            currency: price.currency(),
                            pricing: price.rate_card.pricing(),
                            schedule_match: price.schedule().map(|s| s.matched),
                            scene: identity.scene,
                            primary: identity.role == UsageComponentRole::Primary,
                            quantities: observed.quantities(),
                            image_results: &images,
                            pricing_at: context.pricing_at,
                            adjustment_factor_ppm: price.adjustment.map(|a| a.factor_ppm),
                        },
                    )?;
                    let overflowed = calculation.overflowed
                        || calculation
                            .issues
                            .iter()
                            .any(|issue| issue.code == CostIssueCodeV4::Overflow);
                    let complete =
                        calculation.issues.is_empty() && price.dispatch_price_issues.is_empty();
                    let all_unknown = overflowed || (calculation.lines.is_empty() && !complete);
                    cost.currency = Some(price.currency().clone());
                    cost.pre_adjustment_amount_picos = if all_unknown {
                        None
                    } else {
                        calculation.pre_adjustment_amount_picos
                    };
                    cost.adjusted_amount_picos = if all_unknown {
                        None
                    } else {
                        calculation.adjusted_amount_picos
                    };
                    cost.adjustment_factor_ppm = price.adjustment.map(|v| v.factor_ppm);
                    cost.rate_card_id = Some(price.rate_card_id());
                    cost.rate_card_version_id = Some(price.version_id());
                    cost.rate_card_schema_version = Some(price.schema_version());
                    cost.price_profile = Some(price.selected_profile(context.pricing_at)?);
                    cost.schedule = price.schedule().cloned();
                    cost.status = if overflowed {
                        CostComponentStatusV7::RatingFailed
                    } else if complete {
                        CostComponentStatusV7::Rated
                    } else if cost.adjusted_amount_picos.is_some() {
                        CostComponentStatusV7::PartiallyRated
                    } else {
                        CostComponentStatusV7::Unrated
                    };
                    cost.lines = calculation.lines;
                    cost.issues = calculation
                        .issues
                        .into_iter()
                        .map(|i| {
                            CostIssueV7::Calculation(CostIssueV4 {
                                component_id: identity.component_id,
                                code: i.code,
                                selector: i.selector,
                            })
                        })
                        .collect();
                    cost.issues.extend(
                        price
                            .dispatch_price_issues
                            .iter()
                            .cloned()
                            .map(CostIssueV7::KnownDispatchPriceUnavailable),
                    );
                }
            }
            if let (Some(currency), Some(amount)) = (&cost.currency, cost.adjusted_amount_picos) {
                let total = subtotals.entry(currency.clone()).or_default();
                *total = total
                    .checked_add(amount)
                    .ok_or(RatingV7Error::ArithmeticOverflow)?;
            }
            if issues.len() + cost.issues.len() > MAX_COST_ISSUES_V4 {
                return Err(RatingV7Error::IssueLimitExceeded);
            }
            issues.extend(cost.issues.iter().cloned());
            components.push(cost);
        }
    }
    let status = if !applicable {
        CostFactStatusV4::NotBillable
    } else if issues.is_empty() {
        CostFactStatusV4::Rated
    } else if components.iter().any(|c| c.adjusted_amount_picos.is_some()) {
        CostFactStatusV4::PartiallyRated
    } else if components
        .iter()
        .any(|c| c.status == CostComponentStatusV7::RatingFailed)
    {
        CostFactStatusV4::RatingFailed
    } else {
        CostFactStatusV4::Unrated
    };
    #[derive(Serialize)]
    struct Input<'a> {
        engine_version: u16,
        usage: &'a RequestUsageFact,
        context: &'a RatingContextV6,
    }
    let canonical = CanonicalJsonCodec::try_new(32 * 1024 * 1024, MAX_CANONICAL_JSON_DEPTH)
        .map_err(|_| RatingV7Error::CanonicalEncoding)?
        .encode(&Input {
            engine_version: RATING_ENGINE_V7_VERSION,
            usage,
            context,
        })
        .map_err(|_| RatingV7Error::CanonicalEncoding)?;
    let digest = ContentDigest::compute(
        RATING_INPUT_V7_DIGEST_DOMAIN,
        u32::from(RATING_ENGINE_V7_VERSION),
        &canonical,
    )
    .map_err(|_| RatingV7Error::CanonicalEncoding)?;
    Ok(CostFactV7 {
        schema_version: COST_FACT_V7_SCHEMA_VERSION,
        engine_version: RATING_ENGINE_V7_VERSION,
        request_id: context.request_id.clone(),
        pricing_at: context.pricing_at,
        status,
        components,
        original_currency_subtotals: subtotals
            .into_iter()
            .map(|(currency, amount_picos)| CurrencySubtotalV4 {
                currency,
                amount_picos,
            })
            .collect(),
        issues,
        input_digest: digest.to_hex(),
        rating_context_digest: context.fingerprint()?,
    })
}

#[cfg(test)]
pub(crate) mod tests;
