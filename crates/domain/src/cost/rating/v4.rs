//! Multi-component RatingContext V3 and CostFact V4.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use thiserror::Error;

use crate::{
    canonical::{CanonicalJsonCodec, ContentDigest, MAX_CANONICAL_JSON_DEPTH},
    cost::{
        checked_divide_half_up,
        rate_card::{
            CurrencyCode,
            v2::{
                PriceSelectionError, PriceSelectorV2, SelectedUnitPriceSourceV2,
                ValidatedPricingPayloadV2,
            },
        },
    },
    enums::BillingMode,
    fx::FxRatio,
    model::BillingScene,
    usage::v2::{
        IMAGE_OUTPUT_FINAL, ImageResultFact, RequestUsageFact, TOKEN_INPUT_TOTAL,
        UsageAccountingRole, UsageCache, UsageComponentIdentity, UsageComponentRole,
        UsageFactApplicability, UsageQuantity, UsageQuantityKey, UsageQuantityValue,
    },
};

pub const RATING_CONTEXT_V3_SCHEMA_VERSION: u16 = 3;
pub const COST_FACT_V4_SCHEMA_VERSION: u16 = 4;
pub const RATING_ENGINE_V4_VERSION: u16 = 4;
pub const RATING_INPUT_V4_DIGEST_DOMAIN: &str = "rating.input.v4";
pub const MAX_COST_COMPONENTS_V4: usize = 8;
pub const MAX_COST_LINES_V4: usize = 256;
pub const MAX_COST_ISSUES_V4: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrozenRateCardV2 {
    pub rate_card_id: i64,
    pub rate_card_version_id: i64,
    pub rate_card_version_no: i64,
    pub effective_from: i64,
    pub currency: CurrencyCode,
    pub pricing: ValidatedPricingPayloadV2,
}

impl FrozenRateCardV2 {
    pub fn try_new(
        rate_card_id: i64,
        rate_card_version_id: i64,
        rate_card_version_no: i64,
        effective_from: i64,
        currency: CurrencyCode,
        pricing: ValidatedPricingPayloadV2,
        scene: BillingScene,
    ) -> Result<Self, RatingV4Error> {
        if rate_card_id <= 0
            || rate_card_version_id <= 0
            || rate_card_version_no <= 0
            || effective_from < 0
            || pricing.scene() != scene
        {
            return Err(RatingV4Error::InvalidRateCard);
        }
        Ok(Self {
            rate_card_id,
            rate_card_version_id,
            rate_card_version_no,
            effective_from,
            currency,
            pricing,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct FrozenPricingAdjustmentV2 {
    pub adjustment_id: i64,
    pub model_id: i64,
    pub factor_ppm: i64,
}

impl FrozenPricingAdjustmentV2 {
    pub fn try_new(
        adjustment_id: i64,
        model_id: i64,
        factor_ppm: i64,
    ) -> Result<Self, RatingV4Error> {
        if adjustment_id <= 0 || model_id <= 0 || !(0..=10_000_000).contains(&factor_ppm) {
            return Err(RatingV4Error::InvalidAdjustment);
        }
        Ok(Self {
            adjustment_id,
            model_id,
            factor_ppm,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FrozenFxConversionV2 {
    Identity {
        currency: CurrencyCode,
    },
    Rate {
        fx_rate_fact_id: i64,
        base_currency: CurrencyCode,
        quote_currency: CurrencyCode,
        ratio: FxRatio,
        observed_at: i64,
    },
    Missing {
        base_currency: CurrencyCode,
        quote_currency: CurrencyCode,
    },
}

impl FrozenFxConversionV2 {
    pub fn identity(currency: CurrencyCode) -> Self {
        Self::Identity { currency }
    }

    pub fn rate(
        fx_rate_fact_id: i64,
        base_currency: CurrencyCode,
        quote_currency: CurrencyCode,
        ratio: FxRatio,
        observed_at: i64,
    ) -> Result<Self, RatingV4Error> {
        if fx_rate_fact_id <= 0 || observed_at < 0 || base_currency == quote_currency {
            return Err(RatingV4Error::InvalidFx);
        }
        Ok(Self::Rate {
            fx_rate_fact_id,
            base_currency,
            quote_currency,
            ratio,
            observed_at,
        })
    }

    pub fn missing(
        base_currency: CurrencyCode,
        quote_currency: CurrencyCode,
    ) -> Result<Self, RatingV4Error> {
        if base_currency == quote_currency {
            return Err(RatingV4Error::InvalidFx);
        }
        Ok(Self::Missing {
            base_currency,
            quote_currency,
        })
    }

    pub fn validate_for(
        &self,
        source: &CurrencyCode,
        target: &CurrencyCode,
        pricing_at: i64,
    ) -> Result<(), RatingV4Error> {
        match self {
            Self::Identity { currency } if currency == source && currency == target => Ok(()),
            Self::Rate {
                base_currency,
                quote_currency,
                observed_at,
                ..
            } if base_currency == source
                && quote_currency == target
                && *observed_at <= pricing_at =>
            {
                Ok(())
            }
            Self::Missing {
                base_currency,
                quote_currency,
            } if base_currency == source && quote_currency == target => Ok(()),
            _ => Err(RatingV4Error::InvalidFx),
        }
    }

    pub const fn is_resolved(&self) -> bool {
        !matches!(self, Self::Missing { .. })
    }

    pub fn convert_picos(&self, amount_picos: i64) -> Result<Option<i64>, RatingV4Error> {
        match self {
            Self::Identity { .. } => Ok(Some(amount_picos)),
            Self::Rate { ratio, .. } => ratio
                .convert_picos(amount_picos)
                .map(Some)
                .map_err(|_| RatingV4Error::ArithmeticOverflow),
            Self::Missing { .. } => Ok(None),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComponentBillingContextV3 {
    Free {
        retained_rate_card_id: Option<i64>,
        retained_rate_card_version_id: Option<i64>,
    },
    Metered {
        rate_card: Option<FrozenRateCardV2>,
        adjustment: Option<FrozenPricingAdjustmentV2>,
    },
}

impl ComponentBillingContextV3 {
    pub const fn mode(&self) -> BillingMode {
        match self {
            Self::Free { .. } => BillingMode::Free,
            Self::Metered { .. } => BillingMode::Metered,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentRatingContextV3 {
    pub identity: UsageComponentIdentity,
    pub billing: ComponentBillingContextV3,
    pub fx: Option<FrozenFxConversionV2>,
}

impl ComponentRatingContextV3 {
    pub fn try_new(
        identity: UsageComponentIdentity,
        billing: ComponentBillingContextV3,
        fx: Option<FrozenFxConversionV2>,
        account_currency: &CurrencyCode,
        pricing_at: i64,
    ) -> Result<Self, RatingV4Error> {
        match &billing {
            ComponentBillingContextV3::Free {
                retained_rate_card_id,
                retained_rate_card_version_id,
            } => {
                if retained_rate_card_id.is_some() != retained_rate_card_version_id.is_some()
                    || retained_rate_card_id.is_some_and(|id| id <= 0)
                    || retained_rate_card_version_id.is_some_and(|id| id <= 0)
                    || fx.is_some()
                {
                    return Err(RatingV4Error::InvalidBillingContext);
                }
            }
            ComponentBillingContextV3::Metered {
                rate_card,
                adjustment,
            } => {
                if adjustment.is_some_and(|value| value.model_id != identity.model_id) {
                    return Err(RatingV4Error::InvalidAdjustment);
                }
                match rate_card {
                    Some(rate_card) => {
                        if rate_card.pricing.scene() != identity.scene {
                            return Err(RatingV4Error::InvalidRateCard);
                        }
                        if rate_card.effective_from > pricing_at {
                            return Err(RatingV4Error::InvalidRateCard);
                        }
                        let fx = fx.as_ref().ok_or(RatingV4Error::InvalidFx)?;
                        fx.validate_for(&rate_card.currency, account_currency, pricing_at)?;
                    }
                    None if fx.is_none() && adjustment.is_none() => {}
                    None => return Err(RatingV4Error::InvalidBillingContext),
                }
            }
        }
        Ok(Self {
            identity,
            billing,
            fx,
        })
    }

    pub fn is_dispatch_ready(&self) -> bool {
        match (&self.billing, &self.fx) {
            (ComponentBillingContextV3::Free { .. }, None) => true,
            (
                ComponentBillingContextV3::Metered {
                    rate_card: Some(_), ..
                },
                Some(fx),
            ) => fx.is_resolved(),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RatingContextV3 {
    schema_version: u16,
    request_id: String,
    pricing_at: i64,
    account_currency: CurrencyCode,
    components: Vec<ComponentRatingContextV3>,
}

impl RatingContextV3 {
    pub fn try_new(
        request_id: impl Into<String>,
        pricing_at: i64,
        account_currency: CurrencyCode,
        mut components: Vec<ComponentRatingContextV3>,
    ) -> Result<Self, RatingV4Error> {
        let request_id = request_id.into();
        if request_id.is_empty()
            || request_id.len() > 128
            || pricing_at < 0
            || components.is_empty()
            || components.len() > MAX_COST_COMPONENTS_V4
        {
            return Err(RatingV4Error::InvalidContext);
        }
        components.sort_by_key(|component| component.identity.component_id);
        for component in &components {
            let rebuilt = ComponentRatingContextV3::try_new(
                component.identity.clone(),
                component.billing.clone(),
                component.fx.clone(),
                &account_currency,
                pricing_at,
            )?;
            if rebuilt != *component {
                return Err(RatingV4Error::InvalidContext);
            }
        }
        let mut ids = BTreeSet::new();
        let primary_count = components
            .iter()
            .filter(|component| component.identity.role == UsageComponentRole::Primary)
            .count();
        if primary_count != 1
            || components
                .iter()
                .any(|component| !ids.insert(component.identity.component_id))
        {
            return Err(RatingV4Error::InvalidContext);
        }
        let mut fx_facts = BTreeMap::new();
        for component in &components {
            if let Some(FrozenFxConversionV2::Rate {
                fx_rate_fact_id,
                base_currency,
                quote_currency,
                ratio,
                ..
            }) = &component.fx
            {
                let signature = (base_currency.clone(), quote_currency.clone(), *ratio);
                if fx_facts
                    .insert(*fx_rate_fact_id, signature.clone())
                    .is_some_and(|existing| existing != signature)
                {
                    return Err(RatingV4Error::InvalidFx);
                }
            }
        }
        Ok(Self {
            schema_version: RATING_CONTEXT_V3_SCHEMA_VERSION,
            request_id,
            pricing_at,
            account_currency,
            components,
        })
    }

    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }

    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }

    pub fn account_currency(&self) -> &CurrencyCode {
        &self.account_currency
    }

    pub fn components(&self) -> &[ComponentRatingContextV3] {
        &self.components
    }

    pub fn is_dispatch_ready(&self) -> bool {
        self.components
            .iter()
            .all(ComponentRatingContextV3::is_dispatch_ready)
    }

    pub fn component(&self, component_id: u16) -> Option<&ComponentRatingContextV3> {
        self.components
            .iter()
            .find(|component| component.identity.component_id == component_id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostFactStatusV4 {
    Rated,
    PartiallyRated,
    Unrated,
    RatingFailed,
    NotBillable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostComponentStatusV4 {
    Rated,
    PartiallyRated,
    Unrated,
    RatingFailed,
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostIssueCodeV4 {
    ComponentMismatch,
    MissingBinding,
    MissingUsage,
    MissingPrice,
    UnknownSpec,
    UnmatchedSpec,
    TierBasisUnknown,
    ImageQuantityConflict,
    MissingFx,
    Overflow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostIssueV4 {
    pub component_id: u16,
    pub code: CostIssueCodeV4,
    pub selector: Option<PriceSelectorV2>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostLineV4 {
    pub ordinal: u16,
    pub selector: PriceSelectorV2,
    pub quantity: u64,
    pub unit_amount_picos: i64,
    pub pricing_quantity: i64,
    pub amount_picos: i64,
    pub price_source: SelectedUnitPriceSourceV2,
    pub image_result_native_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostComponentV4 {
    pub component_id: u16,
    pub role: UsageComponentRole,
    pub scene: BillingScene,
    pub model_id: i64,
    pub model_version_id: i64,
    pub billing_mode: BillingMode,
    pub status: CostComponentStatusV4,
    pub currency: Option<CurrencyCode>,
    pub pre_adjustment_amount_picos: Option<i64>,
    pub adjustment_factor_ppm: Option<i64>,
    pub adjusted_amount_picos: Option<i64>,
    pub lines: Vec<CostLineV4>,
    pub issues: Vec<CostIssueV4>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CurrencySubtotalV4 {
    pub currency: CurrencyCode,
    pub amount_picos: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactV4 {
    schema_version: u16,
    engine_version: u16,
    request_id: String,
    pricing_at: i64,
    status: CostFactStatusV4,
    components: Vec<CostComponentV4>,
    original_currency_subtotals: Vec<CurrencySubtotalV4>,
    issues: Vec<CostIssueV4>,
    input_digest: String,
}

impl CostFactV4 {
    pub const fn schema_version(&self) -> u16 {
        self.schema_version
    }

    pub const fn engine_version(&self) -> u16 {
        self.engine_version
    }

    pub const fn status(&self) -> CostFactStatusV4 {
        self.status
    }

    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }

    pub fn components(&self) -> &[CostComponentV4] {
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
        matches!(
            self.status,
            CostFactStatusV4::PartiallyRated
                | CostFactStatusV4::Unrated
                | CostFactStatusV4::RatingFailed
        )
    }
}

pub fn rate_cost_fact_v4(
    usage: &RequestUsageFact,
    context: &RatingContextV3,
) -> Result<CostFactV4, RatingV4Error> {
    if usage.applicability() == UsageFactApplicability::NotApplicable {
        return Ok(CostFactV4 {
            schema_version: COST_FACT_V4_SCHEMA_VERSION,
            engine_version: RATING_ENGINE_V4_VERSION,
            request_id: context.request_id.clone(),
            pricing_at: context.pricing_at,
            status: CostFactStatusV4::NotBillable,
            components: Vec::new(),
            original_currency_subtotals: Vec::new(),
            issues: Vec::new(),
            input_digest: rating_input_digest(usage, context)?.to_hex(),
        });
    }
    let mut components = Vec::with_capacity(context.components.len());
    let mut all_issues = Vec::new();
    let mut subtotals = BTreeMap::<CurrencyCode, i64>::new();
    let mut any_metered = false;
    let mut any_known_metered = false;
    let mut any_overflow = false;

    for component_context in &context.components {
        let usage_component = usage.components().iter().find(|component| {
            component.identity().component_id == component_context.identity.component_id
        });
        let component = rate_component(component_context, usage_component, context.pricing_at)?;
        any_metered |= component.billing_mode == BillingMode::Metered;
        any_known_metered |= component.billing_mode == BillingMode::Metered
            && component.adjusted_amount_picos.is_some();
        any_overflow |= component
            .issues
            .iter()
            .any(|issue| issue.code == CostIssueCodeV4::Overflow);
        if let (Some(currency), Some(amount)) =
            (component.currency.clone(), component.adjusted_amount_picos)
        {
            let current = subtotals.get(&currency).copied().unwrap_or_default();
            let total = current
                .checked_add(amount)
                .ok_or(RatingV4Error::ArithmeticOverflow)?;
            subtotals.insert(currency, total);
        }
        if all_issues.len() + component.issues.len() > MAX_COST_ISSUES_V4 {
            return Err(RatingV4Error::IssueLimitExceeded);
        }
        all_issues.extend(component.issues.iter().cloned());
        components.push(component);
    }
    if usage.components().len() != context.components.len() {
        return Err(RatingV4Error::ComponentMismatch);
    }
    let status = if !any_metered {
        CostFactStatusV4::NotBillable
    } else if all_issues.is_empty() {
        CostFactStatusV4::Rated
    } else if any_known_metered {
        CostFactStatusV4::PartiallyRated
    } else if any_overflow {
        CostFactStatusV4::RatingFailed
    } else {
        CostFactStatusV4::Unrated
    };
    let original_currency_subtotals = subtotals
        .into_iter()
        .map(|(currency, amount_picos)| CurrencySubtotalV4 {
            currency,
            amount_picos,
        })
        .collect();
    Ok(CostFactV4 {
        schema_version: COST_FACT_V4_SCHEMA_VERSION,
        engine_version: RATING_ENGINE_V4_VERSION,
        request_id: context.request_id.clone(),
        pricing_at: context.pricing_at,
        status,
        components,
        original_currency_subtotals,
        issues: all_issues,
        input_digest: rating_input_digest(usage, context)?.to_hex(),
    })
}

fn rate_component(
    context: &ComponentRatingContextV3,
    usage: Option<&crate::usage::v2::UsageComponent>,
    pricing_at: i64,
) -> Result<CostComponentV4, RatingV4Error> {
    let mut issues = Vec::new();
    let Some(usage) = usage.filter(|usage| usage.identity() == &context.identity) else {
        issues.push(issue(
            context.identity.component_id,
            CostIssueCodeV4::ComponentMismatch,
            None,
        ));
        return Ok(unrated_component(context, issues));
    };
    match &context.billing {
        ComponentBillingContextV3::Free { .. } => Ok(CostComponentV4 {
            component_id: context.identity.component_id,
            role: context.identity.role,
            scene: context.identity.scene,
            model_id: context.identity.model_id,
            model_version_id: context.identity.model_version_id,
            billing_mode: BillingMode::Free,
            status: CostComponentStatusV4::Free,
            currency: None,
            pre_adjustment_amount_picos: Some(0),
            adjustment_factor_ppm: None,
            adjusted_amount_picos: Some(0),
            lines: Vec::new(),
            issues,
        }),
        ComponentBillingContextV3::Metered {
            rate_card: None, ..
        } => {
            issues.push(issue(
                context.identity.component_id,
                CostIssueCodeV4::MissingBinding,
                None,
            ));
            Ok(unrated_component(context, issues))
        }
        ComponentBillingContextV3::Metered {
            rate_card: Some(rate_card),
            adjustment,
        } => {
            let ComponentPriceCalculation {
                pre_adjustment_amount_picos,
                adjusted_amount_picos,
                lines,
                mut issues,
                overflowed,
            } = calculate_component_price(
                &context.identity,
                usage,
                pricing_at,
                rate_card,
                *adjustment,
            )?;
            if context.fx.as_ref().is_some_and(|fx| !fx.is_resolved()) {
                issues.push(issue(
                    context.identity.component_id,
                    CostIssueCodeV4::MissingFx,
                    None,
                ));
            }
            deduplicate_issues(&mut issues);
            let status = if overflowed {
                CostComponentStatusV4::RatingFailed
            } else if issues.is_empty() {
                CostComponentStatusV4::Rated
            } else if adjusted_amount_picos.is_some() {
                CostComponentStatusV4::PartiallyRated
            } else {
                CostComponentStatusV4::Unrated
            };
            Ok(CostComponentV4 {
                component_id: context.identity.component_id,
                role: context.identity.role,
                scene: context.identity.scene,
                model_id: context.identity.model_id,
                model_version_id: context.identity.model_version_id,
                billing_mode: BillingMode::Metered,
                status,
                currency: Some(rate_card.currency.clone()),
                pre_adjustment_amount_picos,
                adjustment_factor_ppm: adjustment.map(|value| value.factor_ppm),
                adjusted_amount_picos,
                lines,
                issues,
            })
        }
    }
}

/// Pure valuation arithmetic shared with V6. It has no BillingMode, account
/// currency or FX input; the retained V4 caller adds its historical FX issue
/// only after this calculation returns.
pub(super) struct ComponentPriceCalculation {
    pub pre_adjustment_amount_picos: Option<i64>,
    pub adjusted_amount_picos: Option<i64>,
    pub lines: Vec<CostLineV4>,
    pub issues: Vec<CostIssueV4>,
    pub overflowed: bool,
}

pub(super) fn calculate_component_price(
    identity: &UsageComponentIdentity,
    usage: &crate::usage::v2::UsageComponent,
    pricing_at: i64,
    rate_card: &FrozenRateCardV2,
    adjustment: Option<FrozenPricingAdjustmentV2>,
) -> Result<ComponentPriceCalculation, RatingV4Error> {
    let mut issues = Vec::new();
    let basis_key = rate_card
        .pricing
        .tier_basis_at(pricing_at)
        .map_err(map_selection_error)?;
    let basis_quantity = basis_key.and_then(|key| tier_basis_quantity(usage.quantities(), key));
    if basis_key.is_some() && basis_quantity.is_none() {
        issues.push(issue(
            identity.component_id,
            CostIssueCodeV4::TierBasisUnknown,
            basis_key.map(|key| PriceSelectorV2::Usage { key }),
        ));
    }
    let mut lines = Vec::new();
    for quantity in usage
        .quantities()
        .iter()
        .filter(|quantity| quantity.accounting_role == UsageAccountingRole::Chargeable)
    {
        rate_quantity(
            identity.component_id,
            &rate_card.pricing,
            pricing_at,
            basis_quantity,
            quantity,
            usage.image_results(),
            &mut lines,
            &mut issues,
        )?;
    }
    if identity.role == UsageComponentRole::Primary {
        match rate_card.pricing.selected_items(pricing_at, basis_quantity) {
            Ok(items)
                if items
                    .iter()
                    .any(|item| item.selector == PriceSelectorV2::RequestCount) =>
            {
                rate_known_quantity(
                    &rate_card.pricing,
                    pricing_at,
                    PriceSelectorV2::RequestCount,
                    1,
                    basis_quantity,
                    None,
                    None,
                    &mut lines,
                    &mut issues,
                    identity.component_id,
                )?;
            }
            Ok(_) => {}
            Err(error) => push_selection_issue(&mut issues, identity.component_id, None, error),
        }
    }
    if lines.len() > MAX_COST_LINES_V4 {
        return Err(RatingV4Error::LineLimitExceeded);
    }
    let pre_adjustment = checked_line_sum(&lines);
    let (pre_adjustment_amount_picos, adjusted_amount_picos, overflowed) = match pre_adjustment {
        Ok(amount) => {
            let factor = adjustment
                .map(|value| value.factor_ppm)
                .unwrap_or(1_000_000);
            match apply_factor(amount, factor) {
                Ok(adjusted) => (Some(amount), Some(adjusted), false),
                Err(_) => (Some(amount), None, true),
            }
        }
        Err(_) => (None, None, true),
    };
    if overflowed {
        issues.push(issue(
            identity.component_id,
            CostIssueCodeV4::Overflow,
            None,
        ));
    }
    deduplicate_issues(&mut issues);
    Ok(ComponentPriceCalculation {
        pre_adjustment_amount_picos,
        adjusted_amount_picos,
        lines,
        issues,
        overflowed,
    })
}

#[allow(clippy::too_many_arguments)]
fn rate_quantity(
    component_id: u16,
    pricing: &ValidatedPricingPayloadV2,
    pricing_at: i64,
    basis_quantity: Option<u64>,
    quantity: &UsageQuantity,
    image_results: &[ImageResultFact],
    lines: &mut Vec<CostLineV4>,
    issues: &mut Vec<CostIssueV4>,
) -> Result<(), RatingV4Error> {
    let selector = PriceSelectorV2::Usage { key: quantity.key };
    let UsageQuantityValue::Known { quantity, .. } = quantity.value else {
        if matches!(quantity.value, UsageQuantityValue::Unknown { .. }) {
            issues.push(issue(
                component_id,
                CostIssueCodeV4::MissingUsage,
                Some(selector),
            ));
        }
        return Ok(());
    };
    if quantity == 0 {
        // A known zero quantity cannot add a charge, even when its selector
        // has no price in the current Rate Card.
        return Ok(());
    }
    if selector
        == (PriceSelectorV2::Usage {
            key: IMAGE_OUTPUT_FINAL,
        })
    {
        match pricing.select_price(pricing_at, selector, basis_quantity, None) {
            Ok(_) => {
                return rate_known_quantity(
                    pricing,
                    pricing_at,
                    selector,
                    quantity,
                    basis_quantity,
                    None,
                    None,
                    lines,
                    issues,
                    component_id,
                );
            }
            Err(PriceSelectionError::UnknownSpec) => {
                let final_results = image_results
                    .iter()
                    .filter(|result| {
                        result.class == crate::usage::v2::ImageResultClass::Final
                            && result.upstream_produced
                    })
                    .collect::<Vec<_>>();
                if usize::try_from(quantity).ok() != Some(final_results.len()) {
                    issues.push(issue(
                        component_id,
                        CostIssueCodeV4::ImageQuantityConflict,
                        Some(selector),
                    ));
                }
                for result in final_results {
                    rate_known_quantity(
                        pricing,
                        pricing_at,
                        selector,
                        1,
                        basis_quantity,
                        result.spec.as_ref(),
                        Some(result.identity.native_id.as_str()),
                        lines,
                        issues,
                        component_id,
                    )?;
                }
                return Ok(());
            }
            Err(error) => {
                push_selection_issue(issues, component_id, Some(selector), error);
                return Ok(());
            }
        }
    }
    rate_known_quantity(
        pricing,
        pricing_at,
        selector,
        quantity,
        basis_quantity,
        None,
        None,
        lines,
        issues,
        component_id,
    )
}

#[allow(clippy::too_many_arguments)]
fn rate_known_quantity(
    pricing: &ValidatedPricingPayloadV2,
    pricing_at: i64,
    selector: PriceSelectorV2,
    quantity: u64,
    basis_quantity: Option<u64>,
    image_spec: Option<&crate::usage::v2::ImageSpec>,
    image_result_native_id: Option<&str>,
    lines: &mut Vec<CostLineV4>,
    issues: &mut Vec<CostIssueV4>,
    component_id: u16,
) -> Result<(), RatingV4Error> {
    let selected = match pricing.select_price(pricing_at, selector, basis_quantity, image_spec) {
        Ok(selected) => selected,
        Err(error) => {
            push_selection_issue(issues, component_id, Some(selector), error);
            return Ok(());
        }
    };
    let amount = calculate_line_amount(selected.amount_picos, quantity, selected.pricing_quantity);
    let amount_picos = match amount {
        Ok(value) => value,
        Err(_) => {
            issues.push(issue(
                component_id,
                CostIssueCodeV4::Overflow,
                Some(selector),
            ));
            return Ok(());
        }
    };
    let ordinal = u16::try_from(lines.len()).map_err(|_| RatingV4Error::LineLimitExceeded)?;
    lines.push(CostLineV4 {
        ordinal,
        selector,
        quantity,
        unit_amount_picos: selected.amount_picos,
        pricing_quantity: selected.pricing_quantity,
        amount_picos,
        price_source: selected.source,
        image_result_native_id: image_result_native_id.map(str::to_owned),
    });
    Ok(())
}

fn calculate_line_amount(
    unit_amount_picos: i64,
    quantity: u64,
    pricing_quantity: i64,
) -> Result<i64, RatingV4Error> {
    if unit_amount_picos < 0 || pricing_quantity <= 0 || quantity > i64::MAX as u64 {
        return Err(RatingV4Error::ArithmeticOverflow);
    }
    let numerator = i128::from(unit_amount_picos)
        .checked_mul(i128::from(quantity))
        .ok_or(RatingV4Error::ArithmeticOverflow)?;
    checked_divide_half_up(numerator, i128::from(pricing_quantity))
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(RatingV4Error::ArithmeticOverflow)
}

fn apply_factor(amount_picos: i64, factor_ppm: i64) -> Result<i64, RatingV4Error> {
    if amount_picos < 0 || !(0..=10_000_000).contains(&factor_ppm) {
        return Err(RatingV4Error::ArithmeticOverflow);
    }
    let numerator = i128::from(amount_picos)
        .checked_mul(i128::from(factor_ppm))
        .ok_or(RatingV4Error::ArithmeticOverflow)?;
    checked_divide_half_up(numerator, 1_000_000)
        .and_then(|value| i64::try_from(value).ok())
        .ok_or(RatingV4Error::ArithmeticOverflow)
}

fn checked_line_sum(lines: &[CostLineV4]) -> Result<i64, RatingV4Error> {
    lines.iter().try_fold(0_i64, |sum, line| {
        sum.checked_add(line.amount_picos)
            .ok_or(RatingV4Error::ArithmeticOverflow)
    })
}

fn known_quantity(quantities: &[UsageQuantity], key: UsageQuantityKey) -> Option<u64> {
    quantities
        .iter()
        .find(|quantity| quantity.key == key)
        .and_then(|quantity| quantity.value.quantity())
}

fn tier_basis_quantity(quantities: &[UsageQuantity], key: UsageQuantityKey) -> Option<u64> {
    if let Some(quantity) = quantities.iter().find(|quantity| quantity.key == key) {
        return quantity.value.quantity();
    }
    if key != TOKEN_INPUT_TOTAL {
        return None;
    }

    let mut applicable = false;
    let mut total = 0_u64;
    for cache in [UsageCache::Uncached, UsageCache::Read, UsageCache::Write] {
        let partition = UsageQuantityKey {
            cache,
            ..TOKEN_INPUT_TOTAL
        };
        let Some(quantity) = quantities.iter().find(|quantity| quantity.key == partition) else {
            continue;
        };
        match quantity.value {
            UsageQuantityValue::Known { quantity, .. } => {
                applicable = true;
                total = total.checked_add(quantity)?;
            }
            UsageQuantityValue::Unknown { .. } => return None,
            UsageQuantityValue::NotApplicable => {}
        }
    }
    applicable.then_some(total)
}

fn issue(
    component_id: u16,
    code: CostIssueCodeV4,
    selector: Option<PriceSelectorV2>,
) -> CostIssueV4 {
    CostIssueV4 {
        component_id,
        code,
        selector,
    }
}

fn push_selection_issue(
    issues: &mut Vec<CostIssueV4>,
    component_id: u16,
    selector: Option<PriceSelectorV2>,
    error: PriceSelectionError,
) {
    let code = match error {
        PriceSelectionError::UnknownTierBasis => CostIssueCodeV4::TierBasisUnknown,
        PriceSelectionError::MissingPrice => CostIssueCodeV4::MissingPrice,
        PriceSelectionError::UnknownSpec => CostIssueCodeV4::UnknownSpec,
        PriceSelectionError::UnmatchedSpec => CostIssueCodeV4::UnmatchedSpec,
        PriceSelectionError::InvalidTimestamp => CostIssueCodeV4::MissingPrice,
    };
    issues.push(issue(component_id, code, selector));
}

fn map_selection_error(error: PriceSelectionError) -> RatingV4Error {
    match error {
        PriceSelectionError::InvalidTimestamp => RatingV4Error::InvalidContext,
        _ => RatingV4Error::InvalidRateCard,
    }
}

fn deduplicate_issues(issues: &mut Vec<CostIssueV4>) {
    issues.sort_by_key(|issue| (issue.component_id, issue.code, issue.selector));
    issues.dedup();
}

fn unrated_component(
    context: &ComponentRatingContextV3,
    issues: Vec<CostIssueV4>,
) -> CostComponentV4 {
    CostComponentV4 {
        component_id: context.identity.component_id,
        role: context.identity.role,
        scene: context.identity.scene,
        model_id: context.identity.model_id,
        model_version_id: context.identity.model_version_id,
        billing_mode: context.billing.mode(),
        status: CostComponentStatusV4::Unrated,
        currency: None,
        pre_adjustment_amount_picos: None,
        adjustment_factor_ppm: None,
        adjusted_amount_picos: None,
        lines: Vec::new(),
        issues,
    }
}

fn rating_input_digest(
    usage: &RequestUsageFact,
    context: &RatingContextV3,
) -> Result<ContentDigest, RatingV4Error> {
    #[derive(Serialize)]
    struct ComponentProjection<'a> {
        identity: &'a UsageComponentIdentity,
        billing_mode: BillingMode,
        rate_card_id: Option<i64>,
        rate_card_version_id: Option<i64>,
        rate_card_version_no: Option<i64>,
        rate_card_effective_from: Option<i64>,
        rate_card_currency: Option<&'a CurrencyCode>,
        pricing_digest: Option<String>,
        adjustment: Option<FrozenPricingAdjustmentV2>,
        fx: &'a Option<FrozenFxConversionV2>,
    }
    #[derive(Serialize)]
    struct Projection<'a> {
        schema_version: u16,
        request_id: &'a str,
        pricing_at: i64,
        account_currency: &'a CurrencyCode,
        usage_digest: String,
        components: Vec<ComponentProjection<'a>>,
    }
    let usage_bytes = usage
        .canonical_json()
        .map_err(|_| RatingV4Error::Fingerprint)?;
    let usage_canonical = CanonicalJsonCodec::try_new(
        crate::usage::v2::MAX_REQUEST_USAGE_FACT_BYTES,
        MAX_CANONICAL_JSON_DEPTH,
    )
    .map_err(|_| RatingV4Error::Fingerprint)?
    .canonicalize(&usage_bytes)
    .map_err(|_| RatingV4Error::Fingerprint)?;
    let usage_digest = ContentDigest::compute("usage.fact.v2", 2, &usage_canonical)
        .map_err(|_| RatingV4Error::Fingerprint)?;
    let components = context
        .components
        .iter()
        .map(|component| {
            let (
                rate_card_id,
                rate_card_version_id,
                rate_card_version_no,
                rate_card_effective_from,
                rate_card_currency,
                pricing_digest,
                adjustment,
            ) = match &component.billing {
                ComponentBillingContextV3::Free {
                    retained_rate_card_id,
                    retained_rate_card_version_id,
                } => (
                    *retained_rate_card_id,
                    *retained_rate_card_version_id,
                    None,
                    None,
                    None,
                    None,
                    None,
                ),
                ComponentBillingContextV3::Metered {
                    rate_card,
                    adjustment,
                } => (
                    rate_card.as_ref().map(|value| value.rate_card_id),
                    rate_card.as_ref().map(|value| value.rate_card_version_id),
                    rate_card.as_ref().map(|value| value.rate_card_version_no),
                    rate_card.as_ref().map(|value| value.effective_from),
                    rate_card.as_ref().map(|value| &value.currency),
                    rate_card
                        .as_ref()
                        .map(|value| value.pricing.digest().to_hex()),
                    *adjustment,
                ),
            };
            ComponentProjection {
                identity: &component.identity,
                billing_mode: component.billing.mode(),
                rate_card_id,
                rate_card_version_id,
                rate_card_version_no,
                rate_card_effective_from,
                rate_card_currency,
                pricing_digest,
                adjustment,
                fx: &component.fx,
            }
        })
        .collect();
    let projection = Projection {
        schema_version: context.schema_version,
        request_id: &context.request_id,
        pricing_at: context.pricing_at,
        account_currency: &context.account_currency,
        usage_digest: usage_digest.to_hex(),
        components,
    };
    let canonical = CanonicalJsonCodec::try_new(1024 * 1024, MAX_CANONICAL_JSON_DEPTH)
        .map_err(|_| RatingV4Error::Fingerprint)?
        .encode(&projection)
        .map_err(|_| RatingV4Error::Fingerprint)?;
    ContentDigest::compute(RATING_INPUT_V4_DIGEST_DOMAIN, 4, &canonical)
        .map_err(|_| RatingV4Error::Fingerprint)
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RatingV4Error {
    #[error("RatingContext V3 is invalid")]
    InvalidContext,
    #[error("component billing context is invalid")]
    InvalidBillingContext,
    #[error("frozen Rate Card is invalid")]
    InvalidRateCard,
    #[error("frozen Pricing Adjustment is invalid")]
    InvalidAdjustment,
    #[error("frozen FX conversion is invalid")]
    InvalidFx,
    #[error("Usage and RatingContext component graphs disagree")]
    ComponentMismatch,
    #[error("rating arithmetic overflow")]
    ArithmeticOverflow,
    #[error("CostFact V4 line limit exceeded")]
    LineLimitExceeded,
    #[error("CostFact V4 issue limit exceeded")]
    IssueLimitExceeded,
    #[error("rating input fingerprint failed")]
    Fingerprint,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::rate_card::v2::{
            PriceBandV2, PriceItemV2, PriceProfileV2, PricingPayloadV2, UnitPriceV2,
        },
        credit::settlement_v2::TerminalCreditSettlementDraftV2,
        enums::{AccountCurrency, CreditSettlementStatus, CreditTransactionKind},
        usage::v2::{
            RequestUsageObservation, TOKEN_INPUT_STANDARD, TOKEN_INPUT_TOTAL,
            TOKEN_OUTPUT_STANDARD, UsageComponentObservation, UsageDirection, UsageFactFinality,
            UsageMeasure, UsageModality, UsageObservationScope, UsageObservationSemantics,
            UsageProducerProfileV2, UsagePurpose, UsageQuantitySource, UsageUnknownReason,
        },
    };

    const REFERENCE_IMAGE_INPUT: UsageQuantityKey = UsageQuantityKey {
        measure: UsageMeasure::Image,
        direction: UsageDirection::Input,
        modality: UsageModality::Image,
        cache: UsageCache::NotApplicable,
        purpose: UsagePurpose::ReferenceImage,
        scope: UsageObservationScope::Component,
    };

    fn currency(value: &str) -> CurrencyCode {
        CurrencyCode::parse(value).unwrap()
    }

    fn primary_identity() -> UsageComponentIdentity {
        UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            10,
            20,
            30,
            "main",
            "native-main",
        )
        .unwrap()
    }

    fn tool_identity() -> UsageComponentIdentity {
        UsageComponentIdentity::new(
            2,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            10,
            21,
            31,
            "tool",
            "native-tool",
        )
        .unwrap()
    }

    fn usage_fact(tool_quantity: Option<u64>, reverse: bool) -> RequestUsageFact {
        usage_fact_with_reference_image(tool_quantity, reverse, None)
    }

    fn usage_fact_with_reference_image(
        tool_quantity: Option<u64>,
        reverse: bool,
        reference_image_quantity: Option<u64>,
    ) -> RequestUsageFact {
        let mut primary = UsageComponentObservation::new(
            primary_identity(),
            UsageProducerProfileV2::OpenAiConversation,
        )
        .unwrap();
        primary
            .observe_quantity(
                TOKEN_INPUT_STANDARD,
                0,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::Absolute,
            )
            .unwrap();
        primary
            .observe_quantity(
                TOKEN_OUTPUT_STANDARD,
                3,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        if let Some(quantity) = reference_image_quantity {
            primary
                .observe_quantity(
                    REFERENCE_IMAGE_INPUT,
                    quantity,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::Absolute,
                )
                .unwrap();
        }
        let mut tool = UsageComponentObservation::new(
            tool_identity(),
            UsageProducerProfileV2::HostedImageTool,
        )
        .unwrap();
        if let Some(quantity) = tool_quantity {
            tool.observe_quantity(
                IMAGE_OUTPUT_FINAL,
                quantity,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        } else {
            tool.observe_terminal();
        }
        let mut request = RequestUsageObservation::default();
        if reverse {
            request.add_component(tool).unwrap();
            request.add_component(primary).unwrap();
        } else {
            request.add_component(primary).unwrap();
            request.add_component(tool).unwrap();
        }
        request.freeze(UsageFactFinality::Final).unwrap()
    }

    fn pricing(
        scene: BillingScene,
        items: &[(UsageQuantityKey, i64, i64)],
    ) -> ValidatedPricingPayloadV2 {
        ValidatedPricingPayloadV2::try_new(
            scene,
            PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: None,
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: items
                            .iter()
                            .map(|(key, amount_picos, pricing_quantity)| PriceItemV2 {
                                selector: PriceSelectorV2::Usage { key: *key },
                                unit_price: UnitPriceV2::Flat {
                                    amount_picos: *amount_picos,
                                    pricing_quantity: *pricing_quantity,
                                },
                                charge_trigger: None,
                            })
                            .collect(),
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        )
        .unwrap()
    }

    #[test]
    fn total_input_tier_basis_sums_cache_partitions_and_fails_closed() {
        let quantity = |cache, value| UsageQuantity {
            key: UsageQuantityKey {
                cache,
                ..TOKEN_INPUT_TOTAL
            },
            value,
            accounting_role: UsageAccountingRole::Chargeable,
        };
        let known = |quantity| UsageQuantityValue::Known {
            quantity,
            source: UsageQuantitySource::ProviderReported,
        };
        let quantities = vec![
            quantity(UsageCache::Uncached, known(60)),
            quantity(UsageCache::Read, known(30)),
            quantity(UsageCache::Write, known(20)),
        ];
        let basis = tier_basis_quantity(&quantities, TOKEN_INPUT_TOTAL);
        assert_eq!(basis, Some(110));

        let tiered = ValidatedPricingPayloadV2::try_new(
            BillingScene::Conversation,
            PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: Some(TOKEN_INPUT_TOTAL),
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: vec![PriceItemV2 {
                            selector: PriceSelectorV2::Usage {
                                key: TOKEN_INPUT_STANDARD,
                            },
                            unit_price: UnitPriceV2::Flat {
                                amount_picos: 1,
                                pricing_quantity: 1,
                            },
                            charge_trigger: None,
                        }],
                    },
                    tiers: vec![PriceBandV2 {
                        min_basis_quantity: 100,
                        items: vec![PriceItemV2 {
                            selector: PriceSelectorV2::Usage {
                                key: TOKEN_INPUT_STANDARD,
                            },
                            unit_price: UnitPriceV2::Flat {
                                amount_picos: 2,
                                pricing_quantity: 1,
                            },
                            charge_trigger: None,
                        }],
                    }],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        assert_eq!(
            tiered
                .select_price(
                    0,
                    PriceSelectorV2::Usage {
                        key: TOKEN_INPUT_STANDARD,
                    },
                    basis,
                    None,
                )
                .unwrap()
                .amount_picos,
            2
        );

        let unknown = vec![
            quantity(UsageCache::Uncached, known(60)),
            quantity(
                UsageCache::Read,
                UsageQuantityValue::Unknown {
                    reason: UsageUnknownReason::NotObserved,
                },
            ),
        ];
        assert_eq!(tier_basis_quantity(&unknown, TOKEN_INPUT_TOTAL), None);
    }

    fn main_rate_card() -> FrozenRateCardV2 {
        FrozenRateCardV2::try_new(
            100,
            101,
            1,
            0,
            currency("USD"),
            pricing(
                BillingScene::Conversation,
                &[(TOKEN_INPUT_STANDARD, 0, 1), (TOKEN_OUTPUT_STANDARD, 5, 2)],
            ),
            BillingScene::Conversation,
        )
        .unwrap()
    }

    fn tool_rate_card() -> FrozenRateCardV2 {
        FrozenRateCardV2::try_new(
            200,
            201,
            1,
            0,
            currency("EUR"),
            pricing(BillingScene::HostedImageTool, &[(IMAGE_OUTPUT_FINAL, 3, 2)]),
            BillingScene::HostedImageTool,
        )
        .unwrap()
    }

    fn context(
        main_metered: bool,
        tool_metered: bool,
        missing_tool_fx: bool,
        reverse: bool,
    ) -> RatingContextV3 {
        let cny = currency("CNY");
        let main = if main_metered {
            ComponentRatingContextV3::try_new(
                primary_identity(),
                ComponentBillingContextV3::Metered {
                    rate_card: Some(main_rate_card()),
                    adjustment: Some(FrozenPricingAdjustmentV2::try_new(300, 20, 500_000).unwrap()),
                },
                Some(
                    FrozenFxConversionV2::rate(
                        400,
                        currency("USD"),
                        cny.clone(),
                        FxRatio::try_new(7, 1).unwrap(),
                        90,
                    )
                    .unwrap(),
                ),
                &cny,
                100,
            )
            .unwrap()
        } else {
            ComponentRatingContextV3::try_new(
                primary_identity(),
                ComponentBillingContextV3::Free {
                    retained_rate_card_id: Some(100),
                    retained_rate_card_version_id: Some(101),
                },
                None,
                &cny,
                100,
            )
            .unwrap()
        };
        let tool = if tool_metered {
            let fx = if missing_tool_fx {
                FrozenFxConversionV2::missing(currency("EUR"), cny.clone()).unwrap()
            } else {
                FrozenFxConversionV2::rate(
                    401,
                    currency("EUR"),
                    cny.clone(),
                    FxRatio::try_new(15, 2).unwrap(),
                    90,
                )
                .unwrap()
            };
            ComponentRatingContextV3::try_new(
                tool_identity(),
                ComponentBillingContextV3::Metered {
                    rate_card: Some(tool_rate_card()),
                    adjustment: Some(
                        FrozenPricingAdjustmentV2::try_new(301, 21, 1_500_000).unwrap(),
                    ),
                },
                Some(fx),
                &cny,
                100,
            )
            .unwrap()
        } else {
            ComponentRatingContextV3::try_new(
                tool_identity(),
                ComponentBillingContextV3::Free {
                    retained_rate_card_id: Some(200),
                    retained_rate_card_version_id: Some(201),
                },
                None,
                &cny,
                100,
            )
            .unwrap()
        };
        RatingContextV3::try_new(
            "request-1",
            100,
            cny,
            if reverse {
                vec![tool, main]
            } else {
                vec![main, tool]
            },
        )
        .unwrap()
    }

    #[test]
    fn hand_calculated_multi_currency_rounding_and_single_settlement_are_exact() {
        let usage = usage_fact(Some(1), false);
        let context = context(true, true, false, false);
        assert!(context.is_dispatch_ready());
        let cost = rate_cost_fact_v4(&usage, &context).unwrap();
        assert_eq!(cost.status(), CostFactStatusV4::Rated);
        assert_eq!(cost.components()[0].pre_adjustment_amount_picos, Some(8));
        assert_eq!(cost.components()[0].adjusted_amount_picos, Some(4));
        assert_eq!(cost.components()[1].pre_adjustment_amount_picos, Some(2));
        assert_eq!(cost.components()[1].adjusted_amount_picos, Some(3));
        assert_eq!(
            cost.original_currency_subtotals(),
            [
                CurrencySubtotalV4 {
                    currency: currency("EUR"),
                    amount_picos: 3,
                },
                CurrencySubtotalV4 {
                    currency: currency("USD"),
                    amount_picos: 4,
                },
            ]
        );
        let settlement = TerminalCreditSettlementDraftV2::from_cost_fact(
            7,
            8,
            AccountCurrency::Cny,
            &cost,
            &context,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            settlement.settlement.status,
            CreditSettlementStatus::Settled
        );
        assert_eq!(settlement.settlement.converted_amount_picos, Some(51));
        assert_eq!(settlement.projection.consumed_amount_delta_picos, 51);
        assert_eq!(settlement.projection.unknown_exposure_delta, 0);
        assert_eq!(
            settlement.transaction,
            Some(crate::credit::CreditTransactionDraft {
                kind: CreditTransactionKind::CostDebit,
                amount_picos: -51,
            })
        );
    }

    #[test]
    fn four_free_metered_combinations_keep_component_ownership() {
        for (main_metered, tool_metered, status, settled) in [
            (false, false, CostFactStatusV4::NotBillable, None),
            (true, false, CostFactStatusV4::Rated, Some(28)),
            (false, true, CostFactStatusV4::Rated, Some(23)),
            (true, true, CostFactStatusV4::Rated, Some(51)),
        ] {
            let usage = usage_fact(Some(1), false);
            let context = context(main_metered, tool_metered, false, false);
            let cost = rate_cost_fact_v4(&usage, &context).unwrap();
            assert_eq!(cost.status(), status);
            let settlement = TerminalCreditSettlementDraftV2::from_cost_fact(
                7,
                8,
                AccountCurrency::Cny,
                &cost,
                &context,
            )
            .unwrap();
            assert_eq!(
                settlement.map(|value| value.settlement.converted_amount_picos.unwrap()),
                settled
            );
        }
    }

    #[test]
    fn component_order_does_not_change_cost_or_fingerprint() {
        let forward_usage = usage_fact(Some(1), false);
        let reverse_usage = usage_fact(Some(1), true);
        let forward =
            rate_cost_fact_v4(&forward_usage, &context(true, true, false, false)).unwrap();
        let reverse = rate_cost_fact_v4(&reverse_usage, &context(true, true, false, true)).unwrap();
        assert_eq!(forward, reverse);
        assert_eq!(forward.input_digest().len(), 64);

        let mut changed_context = context(true, true, false, false);
        let ComponentBillingContextV3::Metered {
            rate_card: Some(rate_card),
            ..
        } = &mut changed_context.components[0].billing
        else {
            unreachable!()
        };
        rate_card.pricing = pricing(
            BillingScene::Conversation,
            &[(TOKEN_INPUT_STANDARD, 0, 1), (TOKEN_OUTPUT_STANDARD, 6, 2)],
        );
        let changed = rate_cost_fact_v4(&forward_usage, &changed_context).unwrap();
        assert_ne!(forward.input_digest(), changed.input_digest());
    }

    #[test]
    fn unknown_tool_usage_settles_known_amount_and_adds_exposure_once() {
        let usage = usage_fact(None, false);
        let context = context(true, true, false, false);
        let cost = rate_cost_fact_v4(&usage, &context).unwrap();
        assert_eq!(cost.status(), CostFactStatusV4::PartiallyRated);
        assert!(
            cost.issues()
                .iter()
                .any(|issue| issue.code == CostIssueCodeV4::MissingUsage)
        );
        let settlement = TerminalCreditSettlementDraftV2::from_cost_fact(
            7,
            8,
            AccountCurrency::Cny,
            &cost,
            &context,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            settlement.settlement.status,
            CreditSettlementStatus::PartiallySettled
        );
        assert_eq!(settlement.settlement.converted_amount_picos, Some(28));
        assert_eq!(settlement.projection.unknown_exposure_delta, 1);
        assert_eq!(settlement.transaction.unwrap().amount_picos, -28);
    }

    #[test]
    fn missing_fx_is_not_dispatch_ready_and_does_not_zero_unknown_conversion() {
        let usage = usage_fact(Some(1), false);
        let context = context(true, true, true, false);
        assert!(!context.is_dispatch_ready());
        let cost = rate_cost_fact_v4(&usage, &context).unwrap();
        assert_eq!(cost.status(), CostFactStatusV4::PartiallyRated);
        let settlement = TerminalCreditSettlementDraftV2::from_cost_fact(
            7,
            8,
            AccountCurrency::Cny,
            &cost,
            &context,
        )
        .unwrap()
        .unwrap();
        assert_eq!(settlement.settlement.converted_amount_picos, Some(28));
        assert_eq!(settlement.projection.unknown_exposure_delta, 1);
        assert_eq!(
            settlement.settlement.components[1].issue,
            Some(crate::credit::settlement_v2::CreditSettlementIssueCodeV2::MissingFx)
        );
    }

    #[test]
    fn known_zero_tool_use_is_settled_without_debit_or_exposure() {
        let usage = usage_fact(Some(0), false);
        let context = context(false, true, false, false);
        let cost = rate_cost_fact_v4(&usage, &context).unwrap();
        assert_eq!(cost.status(), CostFactStatusV4::Rated);
        let settlement = TerminalCreditSettlementDraftV2::from_cost_fact(
            7,
            8,
            AccountCurrency::Cny,
            &cost,
            &context,
        )
        .unwrap()
        .unwrap();
        assert_eq!(settlement.settlement.converted_amount_picos, Some(0));
        assert_eq!(settlement.projection.unknown_exposure_delta, 0);
        assert!(settlement.transaction.is_none());
    }

    #[test]
    fn unpriced_zero_reference_images_and_absent_request_price_do_not_make_cost_incomplete() {
        let context = context(true, false, false, false);
        let zero_usage = usage_fact_with_reference_image(Some(0), false, Some(0));
        let zero_cost = rate_cost_fact_v4(&zero_usage, &context).unwrap();
        assert_eq!(zero_cost.status(), CostFactStatusV4::Rated);
        assert!(zero_cost.issues().is_empty());
        assert_eq!(zero_cost.components()[0].adjusted_amount_picos, Some(4));
        assert!(zero_cost.components()[0].lines.iter().all(|line| {
            line.selector != PriceSelectorV2::RequestCount
                && line.selector
                    != PriceSelectorV2::Usage {
                        key: REFERENCE_IMAGE_INPUT,
                    }
        }));
        let settlement = TerminalCreditSettlementDraftV2::from_cost_fact(
            7,
            8,
            AccountCurrency::Cny,
            &zero_cost,
            &context,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            settlement.settlement.status,
            CreditSettlementStatus::Settled
        );
        assert_eq!(settlement.projection.unknown_exposure_delta, 0);

        let one_image_usage = usage_fact_with_reference_image(Some(0), false, Some(1));
        let one_image_cost = rate_cost_fact_v4(&one_image_usage, &context).unwrap();
        assert_eq!(one_image_cost.status(), CostFactStatusV4::PartiallyRated);
        assert!(one_image_cost.issues().iter().any(|issue| {
            issue.code == CostIssueCodeV4::MissingPrice
                && issue.selector
                    == Some(PriceSelectorV2::Usage {
                        key: REFERENCE_IMAGE_INPUT,
                    })
        }));
    }

    #[test]
    fn missing_price_and_fx_overflow_are_distinct_typed_failures() {
        let cny = currency("CNY");
        let missing_price_card = FrozenRateCardV2::try_new(
            100,
            101,
            1,
            0,
            currency("USD"),
            pricing(BillingScene::Conversation, &[(TOKEN_INPUT_STANDARD, 0, 1)]),
            BillingScene::Conversation,
        )
        .unwrap();
        let primary = ComponentRatingContextV3::try_new(
            primary_identity(),
            ComponentBillingContextV3::Metered {
                rate_card: Some(missing_price_card),
                adjustment: None,
            },
            Some(
                FrozenFxConversionV2::rate(
                    400,
                    currency("USD"),
                    cny.clone(),
                    FxRatio::try_new(7, 1).unwrap(),
                    90,
                )
                .unwrap(),
            ),
            &cny,
            100,
        )
        .unwrap();
        let tool = ComponentRatingContextV3::try_new(
            tool_identity(),
            ComponentBillingContextV3::Free {
                retained_rate_card_id: None,
                retained_rate_card_version_id: None,
            },
            None,
            &cny,
            100,
        )
        .unwrap();
        let missing_context =
            RatingContextV3::try_new("request-1", 100, cny.clone(), vec![primary, tool]).unwrap();
        let missing_cost =
            rate_cost_fact_v4(&usage_fact(Some(0), false), &missing_context).unwrap();
        assert!(
            missing_cost
                .issues()
                .iter()
                .any(|issue| issue.code == CostIssueCodeV4::MissingPrice)
        );

        let mut overflow_context = context(true, false, false, false);
        overflow_context.components[0].fx = Some(
            FrozenFxConversionV2::rate(
                999,
                currency("USD"),
                cny,
                FxRatio::try_new(i64::MAX, 1).unwrap(),
                90,
            )
            .unwrap(),
        );
        let overflow_cost =
            rate_cost_fact_v4(&usage_fact(Some(0), false), &overflow_context).unwrap();
        let settlement = TerminalCreditSettlementDraftV2::from_cost_fact(
            7,
            8,
            AccountCurrency::Cny,
            &overflow_cost,
            &overflow_context,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            settlement.settlement.status,
            CreditSettlementStatus::Unsettled
        );
        assert_eq!(settlement.projection.unknown_exposure_delta, 1);
        assert!(settlement.transaction.is_none());
        assert_eq!(
            settlement.settlement.components[0].issue,
            Some(crate::credit::settlement_v2::CreditSettlementIssueCodeV2::FxOverflow)
        );
    }

    #[test]
    fn owner_and_identity_fx_contracts_fail_closed() {
        let cny = currency("CNY");
        assert_eq!(
            ComponentRatingContextV3::try_new(
                primary_identity(),
                ComponentBillingContextV3::Metered {
                    rate_card: Some(main_rate_card()),
                    adjustment: Some(
                        FrozenPricingAdjustmentV2::try_new(300, 999, 1_000_000).unwrap()
                    ),
                },
                Some(FrozenFxConversionV2::identity(currency("USD"))),
                &cny,
                100,
            ),
            Err(RatingV4Error::InvalidAdjustment)
        );
        assert!(
            ComponentRatingContextV3::try_new(
                primary_identity(),
                ComponentBillingContextV3::Metered {
                    rate_card: Some(main_rate_card()),
                    adjustment: None,
                },
                Some(FrozenFxConversionV2::identity(currency("USD"))),
                &cny,
                100,
            )
            .is_err()
        );

        let duplicate = context(true, false, false, false);
        assert!(
            RatingContextV3::try_new(
                "request-1",
                100,
                cny,
                vec![
                    duplicate.components[0].clone(),
                    duplicate.components[0].clone()
                ]
            )
            .is_err()
        );

        let mut duplicate_fx = context(true, true, false, false);
        duplicate_fx.components[1].fx = Some(
            FrozenFxConversionV2::rate(
                400,
                currency("EUR"),
                currency("CNY"),
                FxRatio::try_new(15, 2).unwrap(),
                90,
            )
            .unwrap(),
        );
        assert_eq!(
            RatingContextV3::try_new("request-1", 100, currency("CNY"), duplicate_fx.components),
            Err(RatingV4Error::InvalidFx)
        );
    }

    #[test]
    fn line_overflow_is_typed_and_never_clamped() {
        let overflow_card = FrozenRateCardV2::try_new(
            100,
            101,
            1,
            0,
            currency("CNY"),
            pricing(
                BillingScene::Conversation,
                &[
                    (TOKEN_INPUT_STANDARD, 0, 1),
                    (TOKEN_OUTPUT_STANDARD, i64::MAX, 1),
                ],
            ),
            BillingScene::Conversation,
        )
        .unwrap();
        let cny = currency("CNY");
        let primary = ComponentRatingContextV3::try_new(
            primary_identity(),
            ComponentBillingContextV3::Metered {
                rate_card: Some(overflow_card),
                adjustment: None,
            },
            Some(FrozenFxConversionV2::identity(cny.clone())),
            &cny,
            100,
        )
        .unwrap();
        let tool = ComponentRatingContextV3::try_new(
            tool_identity(),
            ComponentBillingContextV3::Free {
                retained_rate_card_id: None,
                retained_rate_card_version_id: None,
            },
            None,
            &cny,
            100,
        )
        .unwrap();
        let context = RatingContextV3::try_new("request-1", 100, cny, vec![primary, tool]).unwrap();
        let cost = rate_cost_fact_v4(&usage_fact(Some(0), false), &context).unwrap();
        assert!(
            cost.issues()
                .iter()
                .any(|issue| issue.code == CostIssueCodeV4::Overflow)
        );
        assert!(
            cost.components()[0]
                .lines
                .iter()
                .all(|line| line.amount_picos >= 0)
        );
        let settlement = TerminalCreditSettlementDraftV2::from_cost_fact(
            7,
            8,
            AccountCurrency::Cny,
            &cost,
            &context,
        )
        .unwrap()
        .unwrap();
        assert!(matches!(
            settlement.settlement.components[0].fx,
            crate::credit::settlement_v2::SettlementFxEvidenceV2::Identity
        ));
        assert_eq!(settlement.projection.unknown_exposure_delta, 1);
    }
}
