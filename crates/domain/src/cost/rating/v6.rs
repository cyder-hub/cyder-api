//! Valuation is independent of wallet eligibility. One frozen price produces
//! the same original amount in every accounting mode; wallet FX is retained
//! separately for admission and settlement and never changes valuation status.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Serialize, Serializer};
use thiserror::Error;

use super::{
    v4::{
        CostFactStatusV4, CostIssueCodeV4, CostIssueV4, CostLineV4, CurrencySubtotalV4,
        FrozenFxConversionV2, FrozenPricingAdjustmentV2, FrozenRateCardV2, MAX_COST_COMPONENTS_V4,
        MAX_COST_ISSUES_V4, RatingV4Error, calculate_component_price,
    },
    v5::{FrozenRateCardAny, FrozenScheduleSelectionV1, RatingV5Error},
};
use crate::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    cost::{
        accounting::AccountingMode,
        rate_card::{CurrencyCode, v2::SelectedPriceProfileV2, v3::SelectedPriceProfileV3},
    },
    model::BillingScene,
    usage::v2::{
        RequestUsageFact, UsageComponentIdentity, UsageComponentRole, UsageFactApplicability,
    },
};

pub const RATING_CONTEXT_V5_SCHEMA_VERSION: u16 = 5;
pub const COST_FACT_V6_SCHEMA_VERSION: u16 = 6;
pub const RATING_ENGINE_V6_VERSION: u16 = 6;
pub const RATING_INPUT_V6_DIGEST_DOMAIN: &str = "rating.input.v6";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FrozenAccountingProfileV1 {
    pub profile_id: i64,
    pub profile_version_id: i64,
    pub model_id: i64,
    pub scene: BillingScene,
    pub accounting_mode: AccountingMode,
    pub rate_card_id: Option<i64>,
}

impl FrozenAccountingProfileV1 {
    pub fn validate_for(&self, identity: &UsageComponentIdentity) -> Result<(), RatingV6Error> {
        if self.profile_id <= 0
            || self.profile_version_id <= 0
            || self.model_id != identity.model_id
            || self.scene != identity.scene
            || self.rate_card_id.is_some_and(|id| id <= 0)
        {
            return Err(RatingV6Error::InvalidProfile);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingUnavailableReason {
    MissingBinding,
    MissingEffectiveRateCardVersion,
    RateCardUnavailable,
    InvalidRateCard,
    BillingSceneMismatch,
    ScheduleUnavailable,
    MissingEffectiveScheduleVersion,
    PricingAdjustmentUnavailable,
    LookupTimeout,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenValuationPrice {
    pub rate_card: FrozenRateCardAny,
    pub adjustment: Option<FrozenPricingAdjustmentV2>,
    pub dispatch_price_issues: Vec<KnownDispatchPriceIssueV1>,
}

/// A known request specification can have no price even when the card itself
/// loaded successfully. Retain both the real card and the typed failure, so
/// non-wallet calls can proceed without erasing independently priceable usage.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct KnownDispatchPriceIssueV1 {
    pub fact: crate::cost::preflight::KnownDispatchPriceFactV3,
    pub reason: crate::cost::rate_card::v2::PriceSelectionError,
}

/// This projection includes original Pricing V2/V3 canonical bytes, not the
/// temporary V2 standard profile used by the shared arithmetic.
#[derive(Serialize)]
struct PriceWire<'a> {
    schema_version: u16,
    rate_card_id: i64,
    version_id: i64,
    version_no: i64,
    effective_from: i64,
    currency: &'a CurrencyCode,
    pricing_canonical: &'a str,
    pricing_digest: String,
    schedule: Option<&'a FrozenScheduleSelectionV1>,
    adjustment: Option<FrozenPricingAdjustmentV2>,
    #[serde(skip_serializing_if = "<[KnownDispatchPriceIssueV1]>::is_empty")]
    dispatch_price_issues: &'a [KnownDispatchPriceIssueV1],
}

impl Serialize for FrozenValuationPrice {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let wire = match &self.rate_card {
            FrozenRateCardAny::V2(card) => PriceWire {
                schema_version: 2,
                rate_card_id: card.rate_card_id,
                version_id: card.rate_card_version_id,
                version_no: card.rate_card_version_no,
                effective_from: card.effective_from,
                currency: &card.currency,
                pricing_canonical: card.pricing.canonical(),
                pricing_digest: card.pricing.digest().to_hex(),
                schedule: None,
                adjustment: self.adjustment,
                dispatch_price_issues: &self.dispatch_price_issues,
            },
            FrozenRateCardAny::V3(card) => PriceWire {
                schema_version: 3,
                rate_card_id: card.rate_card_id(),
                version_id: card.rate_card_version_id(),
                version_no: card.rate_card_version_no(),
                effective_from: card.effective_from(),
                currency: card.currency(),
                pricing_canonical: card.pricing().canonical(),
                pricing_digest: card.pricing().digest().to_hex(),
                schedule: card.schedule(),
                adjustment: self.adjustment,
                dispatch_price_issues: &self.dispatch_price_issues,
            },
        };
        wire.serialize(serializer)
    }
}

impl FrozenValuationPrice {
    pub fn rate_card_id(&self) -> i64 {
        match &self.rate_card {
            FrozenRateCardAny::V2(v) => v.rate_card_id,
            FrozenRateCardAny::V3(v) => v.rate_card_id(),
        }
    }
    pub fn version_id(&self) -> i64 {
        match &self.rate_card {
            FrozenRateCardAny::V2(v) => v.rate_card_version_id,
            FrozenRateCardAny::V3(v) => v.rate_card_version_id(),
        }
    }
    pub const fn schema_version(&self) -> u16 {
        match &self.rate_card {
            FrozenRateCardAny::V2(_) => 2,
            FrozenRateCardAny::V3(_) => 3,
        }
    }
    pub fn currency(&self) -> &CurrencyCode {
        match &self.rate_card {
            FrozenRateCardAny::V2(v) => &v.currency,
            FrozenRateCardAny::V3(v) => v.currency(),
        }
    }
    pub fn schedule(&self) -> Option<&FrozenScheduleSelectionV1> {
        match &self.rate_card {
            FrozenRateCardAny::V2(_) => None,
            FrozenRateCardAny::V3(v) => v.schedule(),
        }
    }
    pub fn selected_profile(
        &self,
        pricing_at: i64,
    ) -> Result<SelectedPriceProfileV3, RatingV6Error> {
        Ok(match &self.rate_card {
            FrozenRateCardAny::V2(card) => match card
                .pricing
                .profile_at(pricing_at)
                .map_err(|_| RatingV6Error::InvalidPrice)?
                .0
            {
                SelectedPriceProfileV2::Standard => SelectedPriceProfileV3::Standard,
                SelectedPriceProfileV2::PeriodicAlternate => {
                    SelectedPriceProfileV3::PeriodicAlternate
                }
            },
            FrozenRateCardAny::V3(card) => card.selected_profile()?,
        })
    }
    pub(crate) fn calculation_card(
        &self,
        identity: &UsageComponentIdentity,
        pricing_at: i64,
    ) -> Result<FrozenRateCardV2, RatingV6Error> {
        let card = self
            .rate_card
            .selected_v2_card(identity.scene, pricing_at)?;
        if card.rate_card_id <= 0
            || card.rate_card_version_id <= 0
            || card.rate_card_version_no <= 0
            || card.effective_from < 0
            || card.effective_from > pricing_at
            || card.pricing.scene() != identity.scene
        {
            return Err(RatingV6Error::InvalidPrice);
        }
        if let Some(adjustment) = self.adjustment {
            FrozenPricingAdjustmentV2::try_new(
                adjustment.adjustment_id,
                adjustment.model_id,
                adjustment.factor_ppm,
            )?;
            if adjustment.model_id != identity.model_id {
                return Err(RatingV6Error::InvalidPrice);
            }
        }
        Ok(card)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", content = "value", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FrozenComponentPricingV1 {
    Ready(FrozenValuationPrice),
    Unavailable(PricingUnavailableReason),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComponentRatingContextV5 {
    pub identity: UsageComponentIdentity,
    pub profile: FrozenAccountingProfileV1,
    pub pricing: FrozenComponentPricingV1,
    pub wallet_fx: Option<FrozenFxConversionV2>,
}

impl ComponentRatingContextV5 {
    pub const fn accounting_mode(&self) -> AccountingMode {
        self.profile.accounting_mode
    }
    pub const fn valuation_ready(&self) -> bool {
        matches!(self.pricing, FrozenComponentPricingV1::Ready(_))
    }
    pub fn wallet_admission_ready(&self) -> bool {
        !self.accounting_mode().requires_wallet()
            || (matches!(&self.pricing, FrozenComponentPricingV1::Ready(price) if price.dispatch_price_issues.is_empty())
                && self
                    .wallet_fx
                    .as_ref()
                    .is_some_and(FrozenFxConversionV2::is_resolved))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RatingContextV5 {
    schema_version: u16,
    request_id: String,
    pricing_at: i64,
    account_currency: Option<CurrencyCode>,
    components: Vec<ComponentRatingContextV5>,
}

impl RatingContextV5 {
    pub fn try_new(
        request_id: impl Into<String>,
        pricing_at: i64,
        account_currency: Option<CurrencyCode>,
        mut components: Vec<ComponentRatingContextV5>,
    ) -> Result<Self, RatingV6Error> {
        let request_id = request_id.into();
        if request_id.is_empty()
            || request_id.len() > 128
            || pricing_at < 0
            || components.is_empty()
            || components.len() > MAX_COST_COMPONENTS_V4
        {
            return Err(RatingV6Error::InvalidContext);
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
            .map_err(|_| RatingV6Error::InvalidContext)?;
            if !ids.insert(i.component_id) {
                return Err(RatingV6Error::InvalidContext);
            }
            primary += usize::from(i.role == UsageComponentRole::Primary);
            component.profile.validate_for(i)?;
            match &component.pricing {
                FrozenComponentPricingV1::Ready(price) => {
                    let card = price.calculation_card(i, pricing_at)?;
                    if price.dispatch_price_issues.len() > MAX_COST_ISSUES_V4 {
                        return Err(RatingV6Error::IssueLimitExceeded);
                    }
                    let mut selectors = BTreeSet::new();
                    for issue in &price.dispatch_price_issues {
                        let fact = &issue.fact;
                        if fact.component_id != i.component_id
                            || !selectors.insert(fact.selector)
                            || card
                                .pricing
                                .select_price_for_dispatch(
                                    pricing_at,
                                    fact.selector,
                                    fact.tier_basis_quantity,
                                    fact.image_spec.as_ref(),
                                )
                                .err()
                                != Some(issue.reason)
                        {
                            return Err(RatingV6Error::InvalidPrice);
                        }
                    }
                    if component.profile.rate_card_id != Some(price.rate_card_id()) {
                        return Err(RatingV6Error::InvalidProfile);
                    }
                    if let Some(fx) = &component.wallet_fx {
                        if !component.accounting_mode().requires_wallet() {
                            return Err(RatingV6Error::InvalidWalletContext);
                        }
                        let target = account_currency
                            .as_ref()
                            .ok_or(RatingV6Error::InvalidWalletContext)?;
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
                                return Err(RatingV6Error::InvalidWalletContext);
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
                FrozenComponentPricingV1::Unavailable(reason) => {
                    if component.wallet_fx.is_some()
                        || ((*reason == PricingUnavailableReason::MissingBinding)
                            != component.profile.rate_card_id.is_none())
                    {
                        return Err(RatingV6Error::InvalidPrice);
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
            return Err(RatingV6Error::InvalidContext);
        }
        Ok(Self {
            schema_version: RATING_CONTEXT_V5_SCHEMA_VERSION,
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
    pub fn components(&self) -> &[ComponentRatingContextV5] {
        &self.components
    }
    pub fn component(&self, id: u16) -> Option<&ComponentRatingContextV5> {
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
            .all(ComponentRatingContextV5::wallet_admission_ready)
    }

    pub fn fingerprint(&self) -> Result<String, RatingV6Error> {
        let canonical = CanonicalJsonCodec::try_new(32 * 1024 * 1024, MAX_CANONICAL_JSON_DEPTH)
            .map_err(|_| RatingV6Error::CanonicalEncoding)?
            .encode(self)
            .map_err(|_| RatingV6Error::CanonicalEncoding)?;
        ContentDigest::compute(
            "rating.context.v5",
            u32::from(RATING_CONTEXT_V5_SCHEMA_VERSION),
            &canonical,
        )
        .map(|digest| digest.to_hex())
        .map_err(|_| RatingV6Error::CanonicalEncoding)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostComponentStatusV6 {
    Rated,
    PartiallyRated,
    Unrated,
    RatingFailed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostIssueV6 {
    PriceUnavailable {
        component_id: u16,
        reason: PricingUnavailableReason,
    },
    Calculation(CostIssueV4),
    KnownDispatchPriceUnavailable(KnownDispatchPriceIssueV1),
}

impl CostIssueV6 {
    pub const fn component_id(&self) -> u16 {
        match self {
            Self::PriceUnavailable { component_id, .. } => *component_id,
            Self::Calculation(v) => v.component_id,
            Self::KnownDispatchPriceUnavailable(v) => v.fact.component_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostComponentV6 {
    pub component_id: u16,
    pub role: UsageComponentRole,
    pub scene: BillingScene,
    pub model_id: i64,
    pub model_version_id: i64,
    pub profile: FrozenAccountingProfileV1,
    pub status: CostComponentStatusV6,
    pub currency: Option<CurrencyCode>,
    pub pre_adjustment_amount_picos: Option<i64>,
    pub adjustment_factor_ppm: Option<i64>,
    pub adjusted_amount_picos: Option<i64>,
    pub rate_card_id: Option<i64>,
    pub rate_card_version_id: Option<i64>,
    pub rate_card_schema_version: Option<u16>,
    pub price_profile: Option<SelectedPriceProfileV3>,
    pub schedule: Option<FrozenScheduleSelectionV1>,
    pub lines: Vec<CostLineV4>,
    pub issues: Vec<CostIssueV6>,
}

impl CostComponentV6 {
    pub const fn accounting_mode(&self) -> AccountingMode {
        self.profile.accounting_mode
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactV6 {
    schema_version: u16,
    engine_version: u16,
    request_id: String,
    pricing_at: i64,
    status: CostFactStatusV4,
    components: Vec<CostComponentV6>,
    original_currency_subtotals: Vec<CurrencySubtotalV4>,
    issues: Vec<CostIssueV6>,
    input_digest: String,
    rating_context_digest: String,
}

impl CostFactV6 {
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
    pub fn components(&self) -> &[CostComponentV6] {
        &self.components
    }
    pub fn original_currency_subtotals(&self) -> &[CurrencySubtotalV4] {
        &self.original_currency_subtotals
    }
    pub fn issues(&self) -> &[CostIssueV6] {
        &self.issues
    }
    pub fn input_digest(&self) -> &str {
        &self.input_digest
    }
    pub fn rating_context_digest(&self) -> &str {
        &self.rating_context_digest
    }
}

pub fn rate_cost_fact_v6(
    usage: &RequestUsageFact,
    context: &RatingContextV5,
) -> Result<CostFactV6, RatingV6Error> {
    let applicable = usage.applicability() != UsageFactApplicability::NotApplicable;
    let mut components = Vec::new();
    let mut issues = Vec::new();
    let mut subtotals = BTreeMap::<CurrencyCode, i64>::new();
    if applicable {
        if usage.components().len() != context.components.len() {
            return Err(RatingV6Error::ComponentMismatch);
        }
        for component in &context.components {
            let observed = usage
                .components()
                .iter()
                .find(|v| v.identity() == &component.identity)
                .ok_or(RatingV6Error::ComponentMismatch)?;
            let identity = &component.identity;
            let mut cost = CostComponentV6 {
                component_id: identity.component_id,
                role: identity.role,
                scene: identity.scene,
                model_id: identity.model_id,
                model_version_id: identity.model_version_id,
                profile: component.profile.clone(),
                status: CostComponentStatusV6::Unrated,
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
                FrozenComponentPricingV1::Unavailable(reason) => {
                    cost.issues.push(CostIssueV6::PriceUnavailable {
                        component_id: identity.component_id,
                        reason: *reason,
                    })
                }
                FrozenComponentPricingV1::Ready(price) => {
                    let card = price.calculation_card(identity, context.pricing_at)?;
                    let calculation = calculate_component_price(
                        identity,
                        observed,
                        context.pricing_at,
                        &card,
                        price.adjustment,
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
                        CostComponentStatusV6::RatingFailed
                    } else if complete {
                        CostComponentStatusV6::Rated
                    } else if cost.adjusted_amount_picos.is_some() {
                        CostComponentStatusV6::PartiallyRated
                    } else {
                        CostComponentStatusV6::Unrated
                    };
                    cost.lines = calculation.lines;
                    cost.issues = calculation
                        .issues
                        .into_iter()
                        .map(CostIssueV6::Calculation)
                        .collect();
                    cost.issues.extend(
                        price
                            .dispatch_price_issues
                            .iter()
                            .cloned()
                            .map(CostIssueV6::KnownDispatchPriceUnavailable),
                    );
                }
            }
            if let (Some(currency), Some(amount)) = (&cost.currency, cost.adjusted_amount_picos) {
                let total = subtotals.entry(currency.clone()).or_default();
                *total = total
                    .checked_add(amount)
                    .ok_or(RatingV6Error::ArithmeticOverflow)?;
            }
            if issues.len() + cost.issues.len() > MAX_COST_ISSUES_V4 {
                return Err(RatingV6Error::IssueLimitExceeded);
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
        .any(|c| c.status == CostComponentStatusV6::RatingFailed)
    {
        CostFactStatusV4::RatingFailed
    } else {
        CostFactStatusV4::Unrated
    };
    #[derive(Serialize)]
    struct Input<'a> {
        engine_version: u16,
        usage: &'a RequestUsageFact,
        context: &'a RatingContextV5,
    }
    let canonical = CanonicalJsonCodec::try_new(32 * 1024 * 1024, MAX_CANONICAL_JSON_DEPTH)
        .map_err(|_| RatingV6Error::CanonicalEncoding)?
        .encode(&Input {
            engine_version: RATING_ENGINE_V6_VERSION,
            usage,
            context,
        })
        .map_err(|_| RatingV6Error::CanonicalEncoding)?;
    let digest = ContentDigest::compute(
        RATING_INPUT_V6_DIGEST_DOMAIN,
        u32::from(RATING_ENGINE_V6_VERSION),
        &canonical,
    )
    .map_err(|_| RatingV6Error::CanonicalEncoding)?;
    Ok(CostFactV6 {
        schema_version: COST_FACT_V6_SCHEMA_VERSION,
        engine_version: RATING_ENGINE_V6_VERSION,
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

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RatingV6Error {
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
    Price(#[from] RatingV5Error),
}

#[cfg(test)]
pub(crate) mod tests;
