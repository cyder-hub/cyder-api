use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Timelike, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::usage::UsageMeter;

use super::{
    ChargeTrigger, CurrencyCode, MULTIPLIER_SCALE, PriceBandCandidate, PriceItemCandidate,
    PublishedVersionSnapshot, RequestOutcome, TouWindowCandidate, applicable_input_token_meters,
    applicable_meters,
};

pub const MAX_PROMOTION_MULTIPLIER_PPM: i64 = MULTIPLIER_SCALE;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PricingUsageValue(Option<i64>);

impl PricingUsageValue {
    pub const fn unavailable() -> Self {
        Self(None)
    }

    pub fn known(quantity: i64) -> Result<Self, PricingInputError> {
        if quantity < 0 {
            return Err(PricingInputError::NegativeUsageQuantity);
        }
        Ok(Self(Some(quantity)))
    }

    pub const fn quantity(self) -> Option<i64> {
        self.0
    }

    pub const fn is_available(self) -> bool {
        self.0.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricingUsage {
    values: [PricingUsageValue; UsageMeter::ALL.len()],
}

impl PricingUsage {
    pub const fn all_unavailable() -> Self {
        Self {
            values: [PricingUsageValue::unavailable(); UsageMeter::ALL.len()],
        }
    }

    pub const fn all_known_zero() -> Self {
        Self {
            values: [PricingUsageValue(Some(0)); UsageMeter::ALL.len()],
        }
    }

    pub fn set_known(&mut self, meter: UsageMeter, quantity: i64) -> Result<(), PricingInputError> {
        self.values[meter.index()] = PricingUsageValue::known(quantity)?;
        Ok(())
    }

    pub fn set_unavailable(&mut self, meter: UsageMeter) {
        self.values[meter.index()] = PricingUsageValue::unavailable();
    }

    pub const fn get(&self, meter: UsageMeter) -> PricingUsageValue {
        self.values[meter.index()]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricingInput {
    usage: PricingUsage,
    pricing_at: i64,
    request_outcome: RequestOutcome,
    promotion_multiplier_ppm: i64,
}

impl PricingInput {
    pub fn try_new(
        usage: PricingUsage,
        pricing_at: i64,
        request_outcome: RequestOutcome,
        promotion_multiplier_ppm: i64,
    ) -> Result<Self, PricingInputError> {
        if pricing_at < 0 || DateTime::<Utc>::from_timestamp_millis(pricing_at).is_none() {
            return Err(PricingInputError::InvalidPricingAt);
        }
        if !(0..=MAX_PROMOTION_MULTIPLIER_PPM).contains(&promotion_multiplier_ppm) {
            return Err(PricingInputError::InvalidPromotionMultiplier);
        }
        Ok(Self {
            usage,
            pricing_at,
            request_outcome,
            promotion_multiplier_ppm,
        })
    }

    pub fn usage(&self) -> &PricingUsage {
        &self.usage
    }

    pub const fn pricing_at(&self) -> i64 {
        self.pricing_at
    }

    pub const fn request_outcome(&self) -> RequestOutcome {
        self.request_outcome
    }

    pub const fn promotion_multiplier_ppm(&self) -> i64 {
        self.promotion_multiplier_ppm
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum PricingInputError {
    #[error("usage quantity must be non-negative")]
    NegativeUsageQuantity,
    #[error("pricing_at must be a representable non-negative UTC millisecond timestamp")]
    InvalidPricingAt,
    #[error("promotion multiplier must be between zero and one million ppm")]
    InvalidPromotionMultiplier,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingCoverageMode {
    RequestOnly,
    UsageAware,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PricingIssueKind {
    MissingPrice,
    MissingUsage,
    TierBasisUnavailable,
    Overflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OverflowStage {
    TierBasis,
    UsageTimesAmount,
    TouMultiplier,
    PromotionMultiplier,
    DenominatorQuantity,
    DenominatorScale,
    RoundedAmount,
    TotalAmount,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingIssue {
    pub kind: PricingIssueKind,
    pub meter: Option<UsageMeter>,
    pub overflow_stage: Option<OverflowStage>,
}

impl PricingIssue {
    fn gap(kind: PricingIssueKind, meter: UsageMeter) -> Self {
        Self {
            kind,
            meter: Some(meter),
            overflow_stage: None,
        }
    }

    fn overflow(meter: Option<UsageMeter>, stage: OverflowStage) -> Self {
        Self {
            kind: PricingIssueKind::Overflow,
            meter,
            overflow_stage: Some(stage),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedPriceBand {
    pub min_total_input_tokens: i64,
    pub is_tier: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TouMatch {
    pub weekday: i16,
    pub start_minute: i16,
    pub end_minute: i16,
    pub multiplier_ppm: i64,
}

impl From<&TouWindowCandidate> for TouMatch {
    fn from(window: &TouWindowCandidate) -> Self {
        Self {
            weekday: window.weekday,
            start_minute: window.start_minute,
            end_minute: window.end_minute,
            multiplier_ppm: window.multiplier_ppm,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingFormulaTerms {
    pub usage_quantity: i64,
    pub quoted_amount_picos: i64,
    pub pricing_quantity: i64,
    pub tou_multiplier_ppm: i64,
    pub promotion_multiplier_ppm: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingLine {
    pub meter: UsageMeter,
    pub observed_usage_quantity: Option<i64>,
    pub charge_trigger: Option<ChargeTrigger>,
    pub trigger_matched: Option<bool>,
    pub formula: Option<PricingFormulaTerms>,
    pub amount_picos: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingResult {
    pub rate_card_id: i64,
    pub version_id: i64,
    pub version_number: i64,
    pub currency: CurrencyCode,
    pub pricing_at: i64,
    pub coverage: PricingCoverageMode,
    pub complete: bool,
    pub tier_basis_total_input_tokens: Option<i64>,
    pub selected_band: Option<SelectedPriceBand>,
    pub matched_tou: Option<TouMatch>,
    pub tou_multiplier_ppm: i64,
    pub promotion_multiplier_ppm: i64,
    pub lines: Vec<PricingLine>,
    /// Sum of successfully formed pricing lines while the subtotal itself stays
    /// representable. This remains available when gaps or failures prevent a total.
    pub known_subtotal_amount_picos: Option<i64>,
    pub total_amount_picos: Option<i64>,
    pub issues: Vec<PricingIssue>,
}

/// Backward-compatible R7.3 Preview projection. The rating-only known subtotal
/// remains an internal kernel output and is not added to the Manager DTO.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PricingPreviewResult {
    pub rate_card_id: i64,
    pub version_id: i64,
    pub version_number: i64,
    pub currency: CurrencyCode,
    pub pricing_at: i64,
    pub coverage: PricingCoverageMode,
    pub complete: bool,
    pub tier_basis_total_input_tokens: Option<i64>,
    pub selected_band: Option<SelectedPriceBand>,
    pub matched_tou: Option<TouMatch>,
    pub tou_multiplier_ppm: i64,
    pub promotion_multiplier_ppm: i64,
    pub lines: Vec<PricingLine>,
    pub total_amount_picos: Option<i64>,
    pub issues: Vec<PricingIssue>,
}

impl From<PricingResult> for PricingPreviewResult {
    fn from(result: PricingResult) -> Self {
        Self {
            rate_card_id: result.rate_card_id,
            version_id: result.version_id,
            version_number: result.version_number,
            currency: result.currency,
            pricing_at: result.pricing_at,
            coverage: result.coverage,
            complete: result.complete,
            tier_basis_total_input_tokens: result.tier_basis_total_input_tokens,
            selected_band: result.selected_band,
            matched_tou: result.matched_tou,
            tou_multiplier_ppm: result.tou_multiplier_ppm,
            promotion_multiplier_ppm: result.promotion_multiplier_ppm,
            lines: result.lines,
            total_amount_picos: result.total_amount_picos,
            issues: result.issues,
        }
    }
}

pub fn price(snapshot: &PublishedVersionSnapshot, input: &PricingInput) -> PricingPreviewResult {
    price_for_rating(snapshot, input).into()
}

pub fn price_for_rating(
    snapshot: &PublishedVersionSnapshot,
    input: &PricingInput,
) -> PricingResult {
    let config = snapshot.config().config();
    let base = config
        .base
        .as_ref()
        .expect("validated published Rate Card always has a base band");
    let coverage = coverage_mode(base);
    let (matched_tou, tou_multiplier_ppm) = match_tou(config, input.pricing_at);
    let mut result = PricingResult {
        rate_card_id: snapshot.rate_card_id(),
        version_id: snapshot.version_id(),
        version_number: snapshot.version_number().get(),
        currency: snapshot.currency().clone(),
        pricing_at: input.pricing_at,
        coverage,
        complete: false,
        tier_basis_total_input_tokens: None,
        selected_band: None,
        matched_tou,
        tou_multiplier_ppm,
        promotion_multiplier_ppm: input.promotion_multiplier_ppm,
        lines: Vec::new(),
        known_subtotal_amount_picos: None,
        total_amount_picos: None,
        issues: Vec::new(),
    };

    let Some((selected_band, tier_basis)) = select_band(snapshot, input, &mut result.issues) else {
        return result;
    };
    result.tier_basis_total_input_tokens = tier_basis;
    result.selected_band = Some(SelectedPriceBand {
        min_total_input_tokens: selected_band.min_total_input_tokens,
        is_tier: selected_band.min_total_input_tokens > 0,
    });

    if coverage == PricingCoverageMode::UsageAware {
        collect_missing_prices(snapshot, selected_band, input, &mut result.issues);
    }

    for item in &selected_band.items {
        result.lines.push(price_line(
            item,
            input,
            tou_multiplier_ppm,
            &mut result.issues,
        ));
    }

    let mut subtotal = 0_i64;
    let mut has_successful_line = false;
    for line in &result.lines {
        let Some(amount) = line.amount_picos else {
            continue;
        };
        has_successful_line = true;
        let Some(next) = subtotal.checked_add(amount) else {
            result
                .issues
                .push(PricingIssue::overflow(None, OverflowStage::TotalAmount));
            break;
        };
        subtotal = next;
        result.known_subtotal_amount_picos = Some(subtotal);
    }
    if has_successful_line && result.known_subtotal_amount_picos.is_none() {
        result.known_subtotal_amount_picos = Some(0);
    }
    if result.issues.is_empty() {
        if let Some(total) = result.known_subtotal_amount_picos {
            result.total_amount_picos = Some(total);
            result.complete = true;
        }
    }
    result
}

fn coverage_mode(base: &PriceBandCandidate) -> PricingCoverageMode {
    if base
        .items
        .iter()
        .any(|item| item.meter != UsageMeter::RequestCount)
    {
        PricingCoverageMode::UsageAware
    } else {
        PricingCoverageMode::RequestOnly
    }
}

fn select_band<'a>(
    snapshot: &'a PublishedVersionSnapshot,
    input: &PricingInput,
    issues: &mut Vec<PricingIssue>,
) -> Option<(&'a PriceBandCandidate, Option<i64>)> {
    let config = snapshot.config().config();
    let base = config.base.as_ref()?;
    if config.tiers.is_empty() {
        return Some((base, None));
    }

    let mut total = 0_i128;
    for meter in applicable_input_token_meters(snapshot.model_kind()) {
        let Some(quantity) = input.usage.get(*meter).quantity() else {
            issues.push(PricingIssue::gap(
                PricingIssueKind::TierBasisUnavailable,
                *meter,
            ));
            continue;
        };
        let Some(next) = total.checked_add(i128::from(quantity)) else {
            issues.push(PricingIssue::overflow(
                Some(*meter),
                OverflowStage::TierBasis,
            ));
            continue;
        };
        total = next;
    }
    if !issues.is_empty() {
        return None;
    }
    let Ok(total) = i64::try_from(total) else {
        issues.push(PricingIssue::overflow(None, OverflowStage::TierBasis));
        return None;
    };

    let selected = config
        .tiers
        .iter()
        .rev()
        .find(|tier| tier.min_total_input_tokens <= total)
        .unwrap_or(base);
    Some((selected, Some(total)))
}

fn collect_missing_prices(
    snapshot: &PublishedVersionSnapshot,
    selected_band: &PriceBandCandidate,
    input: &PricingInput,
    issues: &mut Vec<PricingIssue>,
) {
    let priced = selected_band
        .items
        .iter()
        .map(|item| (item.meter, item))
        .collect::<BTreeMap<_, _>>();
    let applicable = applicable_meters(snapshot.model_kind());
    for meter in applicable {
        if *meter == UsageMeter::RequestCount || priced.contains_key(meter) {
            continue;
        }
        let usage = input.usage.get(*meter);
        if usage.quantity().is_some_and(|quantity| quantity > 0) {
            issues.push(PricingIssue::gap(PricingIssueKind::MissingPrice, *meter));
        }
    }
}

fn price_line(
    item: &PriceItemCandidate,
    input: &PricingInput,
    tou_multiplier_ppm: i64,
    issues: &mut Vec<PricingIssue>,
) -> PricingLine {
    let usage = input.usage.get(item.meter);
    let trigger_matched = item
        .charge_trigger
        .map(|trigger| trigger_matches(trigger, input.request_outcome));
    let charge_quantity = if trigger_matched == Some(false) {
        Some(0)
    } else {
        usage.quantity()
    };
    let Some(charge_quantity) = charge_quantity else {
        issues.push(PricingIssue::gap(
            PricingIssueKind::MissingUsage,
            item.meter,
        ));
        return PricingLine {
            meter: item.meter,
            observed_usage_quantity: usage.quantity(),
            charge_trigger: item.charge_trigger,
            trigger_matched,
            formula: None,
            amount_picos: None,
        };
    };
    let formula = PricingFormulaTerms {
        usage_quantity: charge_quantity,
        quoted_amount_picos: item.amount_picos,
        pricing_quantity: item.pricing_quantity,
        tou_multiplier_ppm,
        promotion_multiplier_ppm: input.promotion_multiplier_ppm,
    };
    let amount_picos = match calculate_line(formula) {
        Ok(amount) => Some(amount),
        Err(stage) => {
            issues.push(PricingIssue::overflow(Some(item.meter), stage));
            None
        }
    };
    PricingLine {
        meter: item.meter,
        observed_usage_quantity: usage.quantity(),
        charge_trigger: item.charge_trigger,
        trigger_matched,
        formula: Some(formula),
        amount_picos,
    }
}

fn trigger_matches(trigger: ChargeTrigger, outcome: RequestOutcome) -> bool {
    match (trigger, outcome) {
        (ChargeTrigger::UpstreamSuccess, RequestOutcome::UpstreamSuccess)
        | (ChargeTrigger::UpstreamDispatched, _) => true,
        (ChargeTrigger::UpstreamSuccess, RequestOutcome::UpstreamDispatchedOnly) => false,
    }
}

fn match_tou(config: &super::RateCardConfigCandidate, pricing_at: i64) -> (Option<TouMatch>, i64) {
    let timestamp = DateTime::<Utc>::from_timestamp_millis(pricing_at)
        .expect("PricingInput validates pricing_at");
    let weekday = timestamp.weekday().number_from_monday() as i16;
    let minute = (timestamp.hour() * 60 + timestamp.minute()) as i16;
    let matched = config.tou_windows.iter().find(|window| {
        window.weekday == weekday && window.start_minute <= minute && minute < window.end_minute
    });
    match matched {
        Some(window) => (Some(window.into()), window.multiplier_ppm),
        None => (None, MULTIPLIER_SCALE),
    }
}

fn calculate_line(formula: PricingFormulaTerms) -> Result<i64, OverflowStage> {
    let numerator = i128::from(formula.usage_quantity)
        .checked_mul(i128::from(formula.quoted_amount_picos))
        .ok_or(OverflowStage::UsageTimesAmount)?
        .checked_mul(i128::from(formula.tou_multiplier_ppm))
        .ok_or(OverflowStage::TouMultiplier)?
        .checked_mul(i128::from(formula.promotion_multiplier_ppm))
        .ok_or(OverflowStage::PromotionMultiplier)?;
    let denominator = i128::from(formula.pricing_quantity)
        .checked_mul(i128::from(MULTIPLIER_SCALE))
        .ok_or(OverflowStage::DenominatorQuantity)?
        .checked_mul(i128::from(MULTIPLIER_SCALE))
        .ok_or(OverflowStage::DenominatorScale)?;
    let rounded = round_half_up(numerator, denominator).ok_or(OverflowStage::RoundedAmount)?;
    i64::try_from(rounded).map_err(|_| OverflowStage::RoundedAmount)
}

fn round_half_up(numerator: i128, denominator: i128) -> Option<i128> {
    debug_assert!(numerator >= 0);
    debug_assert!(denominator > 0);
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let half_ceiling = denominator / 2 + denominator % 2;
    if remainder >= half_ceiling {
        quotient.checked_add(1)
    } else {
        Some(quotient)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::{
        cost::rate_card::{
            PriceBandCandidate, RateCardConfigCandidate, TouWindowCandidate,
            ValidatedPublishedConfig,
        },
        schema::enum_def::ModelKind,
    };

    const MONDAY_0100: i64 = 1_777_856_400_000;

    fn item(
        meter: UsageMeter,
        amount_picos: i64,
        pricing_quantity: i64,
        charge_trigger: Option<ChargeTrigger>,
    ) -> PriceItemCandidate {
        PriceItemCandidate {
            meter,
            amount_picos,
            pricing_quantity,
            charge_trigger,
        }
    }

    fn band(threshold: i64, items: Vec<PriceItemCandidate>) -> PriceBandCandidate {
        PriceBandCandidate {
            min_total_input_tokens: threshold,
            items,
        }
    }

    fn snapshot(
        model_kind: ModelKind,
        base: PriceBandCandidate,
        tiers: Vec<PriceBandCandidate>,
        tou_windows: Vec<TouWindowCandidate>,
    ) -> PublishedVersionSnapshot {
        let candidate = RateCardConfigCandidate {
            effective_from: Some(MONDAY_0100),
            base: Some(base),
            tiers,
            tou_windows,
        };
        let config = ValidatedPublishedConfig::try_new(model_kind, candidate).unwrap();
        PublishedVersionSnapshot::try_new(
            1,
            11,
            3,
            0,
            model_kind,
            CurrencyCode::parse("USD").unwrap(),
            MONDAY_0100,
            config,
        )
        .unwrap()
    }

    fn input(
        usage: PricingUsage,
        pricing_at: i64,
        outcome: RequestOutcome,
        promotion_multiplier_ppm: i64,
    ) -> PricingInput {
        PricingInput::try_new(usage, pricing_at, outcome, promotion_multiplier_ppm).unwrap()
    }

    fn complete_token_snapshot(amount: i64, quantity: i64) -> PublishedVersionSnapshot {
        snapshot(
            ModelKind::Embedding,
            band(
                0,
                vec![item(UsageMeter::TokenUncachedInput, amount, quantity, None)],
            ),
            Vec::new(),
            Vec::new(),
        )
    }

    fn has_issue(
        result: &PricingPreviewResult,
        kind: PricingIssueKind,
        meter: Option<UsageMeter>,
        stage: Option<OverflowStage>,
    ) -> bool {
        result.issues.iter().any(|issue| {
            issue.kind == kind && issue.meter == meter && issue.overflow_stage == stage
        })
    }

    #[test]
    fn frozen_monday_timestamp_matches_test_contract() {
        let timestamp = Utc
            .with_ymd_and_hms(2026, 5, 4, 1, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(MONDAY_0100, timestamp);
    }

    #[test]
    fn half_up_covers_below_exact_and_above_half_without_addition_overflow() {
        assert_eq!(round_half_up(4, 10), Some(0));
        assert_eq!(round_half_up(5, 10), Some(1));
        assert_eq!(round_half_up(6, 10), Some(1));
        assert_eq!(round_half_up(1, 3), Some(0));
        assert_eq!(round_half_up(2, 3), Some(1));
        assert_eq!(round_half_up(i128::MAX - 1, i128::MAX), Some(1));
    }

    #[test]
    fn formula_applies_tou_then_named_promotion_and_rounds_only_once() {
        let snapshot = snapshot(
            ModelKind::Embedding,
            band(0, vec![item(UsageMeter::TokenUncachedInput, 1, 2, None)]),
            Vec::new(),
            vec![TouWindowCandidate {
                weekday: 1,
                start_minute: 60,
                end_minute: 120,
                multiplier_ppm: 1_500_000,
            }],
        );
        let mut usage = PricingUsage::all_known_zero();
        usage.set_known(UsageMeter::TokenUncachedInput, 1).unwrap();
        let result = price(
            &snapshot,
            &input(usage, MONDAY_0100, RequestOutcome::UpstreamSuccess, 500_000),
        );
        assert!(result.complete);
        assert_eq!(result.total_amount_picos, Some(0));
        assert_eq!(result.tou_multiplier_ppm, 1_500_000);
        assert_eq!(result.promotion_multiplier_ppm, 500_000);
        assert_eq!(result.lines[0].formula.unwrap().usage_quantity, 1);
    }

    #[test]
    fn preview_adapter_keeps_r73_shape_while_rating_receives_known_subtotal() {
        let snapshot = complete_token_snapshot(3, 1);
        let mut usage = PricingUsage::all_known_zero();
        usage.set_known(UsageMeter::TokenUncachedInput, 2).unwrap();
        let input = input(
            usage,
            MONDAY_0100,
            RequestOutcome::UpstreamSuccess,
            MULTIPLIER_SCALE,
        );
        let detailed = price_for_rating(&snapshot, &input);
        let preview = price(&snapshot, &input);

        assert_eq!(detailed.known_subtotal_amount_picos, Some(6));
        assert_eq!(preview.total_amount_picos, Some(6));
        assert!(
            serde_json::to_value(preview)
                .unwrap()
                .get("known_subtotal_amount_picos")
                .is_none(),
            "the R7.3 Manager Preview DTO must not gain a rating-only field"
        );
    }

    #[test]
    fn request_triggers_distinguish_success_from_dispatched_only() {
        for trigger in [
            ChargeTrigger::UpstreamSuccess,
            ChargeTrigger::UpstreamDispatched,
        ] {
            let snapshot = snapshot(
                ModelKind::Embedding,
                band(0, vec![item(UsageMeter::RequestCount, 9, 1, Some(trigger))]),
                Vec::new(),
                Vec::new(),
            );
            let mut usage = PricingUsage::all_known_zero();
            usage.set_known(UsageMeter::RequestCount, 1).unwrap();
            let success = price(
                &snapshot,
                &input(
                    usage.clone(),
                    MONDAY_0100,
                    RequestOutcome::UpstreamSuccess,
                    MULTIPLIER_SCALE,
                ),
            );
            assert_eq!(success.total_amount_picos, Some(9));
            let dispatched = price(
                &snapshot,
                &input(
                    usage,
                    MONDAY_0100,
                    RequestOutcome::UpstreamDispatchedOnly,
                    MULTIPLIER_SCALE,
                ),
            );
            assert_eq!(
                dispatched.total_amount_picos,
                Some(if trigger == ChargeTrigger::UpstreamDispatched {
                    9
                } else {
                    0
                })
            );
        }
    }

    #[test]
    fn untriggered_request_fee_does_not_require_available_request_usage() {
        let snapshot = snapshot(
            ModelKind::Rerank,
            band(
                0,
                vec![item(
                    UsageMeter::RequestCount,
                    9,
                    1,
                    Some(ChargeTrigger::UpstreamSuccess),
                )],
            ),
            Vec::new(),
            Vec::new(),
        );
        let result = price(
            &snapshot,
            &input(
                PricingUsage::all_unavailable(),
                MONDAY_0100,
                RequestOutcome::UpstreamDispatchedOnly,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(result.complete);
        assert_eq!(result.coverage, PricingCoverageMode::RequestOnly);
        assert_eq!(result.total_amount_picos, Some(0));
    }

    #[test]
    fn request_only_scope_ignores_unpriced_usage_meters() {
        let snapshot = snapshot(
            ModelKind::Chat,
            band(
                0,
                vec![item(
                    UsageMeter::RequestCount,
                    7,
                    1,
                    Some(ChargeTrigger::UpstreamDispatched),
                )],
            ),
            Vec::new(),
            Vec::new(),
        );
        let mut usage = PricingUsage::all_known_zero();
        usage
            .set_known(UsageMeter::TokenUncachedInput, i64::MAX)
            .unwrap();
        usage
            .set_known(UsageMeter::ImageOutputCount, i64::MAX)
            .unwrap();
        usage.set_known(UsageMeter::RequestCount, 1).unwrap();
        let result = price(
            &snapshot,
            &input(
                usage,
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(result.complete);
        assert_eq!(result.total_amount_picos, Some(7));
        assert!(result.issues.is_empty());
    }

    #[test]
    fn usage_aware_scope_reports_positive_unpriced_applicable_usage() {
        let snapshot = complete_token_snapshot(1, 1);
        let mut usage = PricingUsage::all_known_zero();
        usage.set_known(UsageMeter::ImageInputCount, 2).unwrap();
        let result = price(
            &snapshot,
            &input(
                usage,
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(!result.complete);
        assert_eq!(result.total_amount_picos, None);
        assert!(has_issue(
            &result,
            PricingIssueKind::MissingPrice,
            Some(UsageMeter::ImageInputCount),
            None,
        ));
    }

    #[test]
    fn usage_aware_chat_scope_allows_unpriced_zero_cache_usage() {
        let snapshot = snapshot(
            ModelKind::Chat,
            band(
                0,
                vec![
                    item(UsageMeter::TokenUncachedInput, 2, 1, None),
                    item(UsageMeter::TokenOutput, 3, 1, None),
                ],
            ),
            Vec::new(),
            Vec::new(),
        );
        let mut usage = PricingUsage::all_known_zero();
        usage.set_known(UsageMeter::TokenUncachedInput, 4).unwrap();
        usage.set_known(UsageMeter::TokenOutput, 5).unwrap();

        let result = price(
            &snapshot,
            &input(
                usage,
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );

        assert!(result.complete, "unexpected issues: {:?}", result.issues);
        assert_eq!(result.total_amount_picos, Some(23));
        assert!(!has_issue(
            &result,
            PricingIssueKind::MissingPrice,
            Some(UsageMeter::TokenCacheWrite),
            None,
        ));
        assert!(!has_issue(
            &result,
            PricingIssueKind::MissingPrice,
            Some(UsageMeter::TokenCacheRead),
            None,
        ));
    }

    #[test]
    fn pure_image_sample_does_not_require_prices_for_known_zero_token_meters() {
        let image_only = snapshot(
            ModelKind::Chat,
            band(0, vec![item(UsageMeter::ImageInputCount, 5, 1, None)]),
            Vec::new(),
            Vec::new(),
        );
        let mut usage = PricingUsage::all_known_zero();
        usage.set_known(UsageMeter::ImageInputCount, 1).unwrap();
        let result = price(
            &image_only,
            &input(
                usage.clone(),
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(result.complete);
        assert_eq!(result.total_amount_picos, Some(5));
        for meter in UsageMeter::TOKEN_METERS {
            assert!(!has_issue(
                &result,
                PricingIssueKind::MissingPrice,
                Some(meter),
                None,
            ));
        }
    }

    #[test]
    fn configured_price_with_unavailable_usage_reports_missing_usage() {
        let snapshot = complete_token_snapshot(1, 1);
        let result = price(
            &snapshot,
            &input(
                PricingUsage::all_unavailable(),
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(has_issue(
            &result,
            PricingIssueKind::MissingUsage,
            Some(UsageMeter::TokenUncachedInput),
            None,
        ));
        assert_eq!(result.lines[0].formula, None);
        assert_eq!(result.total_amount_picos, None);
    }

    #[test]
    fn explicit_zero_price_covers_known_positive_usage() {
        let snapshot = complete_token_snapshot(0, i64::MAX);
        let mut usage = PricingUsage::all_known_zero();
        usage
            .set_known(UsageMeter::TokenUncachedInput, i64::MAX)
            .unwrap();
        let result = price(
            &snapshot,
            &input(
                usage,
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(result.complete);
        assert_eq!(result.total_amount_picos, Some(0));
    }

    #[test]
    fn tier_selection_covers_below_equal_and_highest_matching_threshold() {
        let base_item = item(UsageMeter::TokenUncachedInput, 100, 1, None);
        let snapshot = snapshot(
            ModelKind::Embedding,
            band(0, vec![base_item.clone()]),
            vec![
                band(10, vec![item(UsageMeter::TokenUncachedInput, 90, 1, None)]),
                band(20, vec![item(UsageMeter::TokenUncachedInput, 80, 1, None)]),
            ],
            Vec::new(),
        );
        for (quantity, threshold, amount) in [(9, 0, 900), (10, 10, 900), (25, 20, 2_000)] {
            let mut usage = PricingUsage::all_known_zero();
            usage
                .set_known(UsageMeter::TokenUncachedInput, quantity)
                .unwrap();
            let result = price(
                &snapshot,
                &input(
                    usage,
                    MONDAY_0100,
                    RequestOutcome::UpstreamSuccess,
                    MULTIPLIER_SCALE,
                ),
            );
            assert_eq!(
                result.selected_band.unwrap().min_total_input_tokens,
                threshold
            );
            assert_eq!(result.tier_basis_total_input_tokens, Some(quantity));
            assert_eq!(result.total_amount_picos, Some(amount));
        }
    }

    #[test]
    fn tier_basis_unavailable_never_falls_back_to_base() {
        let snapshot = snapshot(
            ModelKind::Embedding,
            band(0, vec![item(UsageMeter::TokenUncachedInput, 100, 1, None)]),
            vec![band(
                10,
                vec![item(UsageMeter::TokenUncachedInput, 90, 1, None)],
            )],
            Vec::new(),
        );
        let result = price(
            &snapshot,
            &input(
                PricingUsage::all_unavailable(),
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert_eq!(result.selected_band, None);
        assert!(result.lines.is_empty());
        assert!(has_issue(
            &result,
            PricingIssueKind::TierBasisUnavailable,
            Some(UsageMeter::TokenUncachedInput),
            None,
        ));
    }

    #[test]
    fn tier_basis_checked_sum_reports_overflow() {
        let items = UsageMeter::INPUT_TOKEN_METERS
            .into_iter()
            .map(|meter| item(meter, 1, 1, None))
            .collect::<Vec<_>>();
        let snapshot = snapshot(
            ModelKind::Chat,
            band(0, items.clone()),
            vec![band(1, items)],
            Vec::new(),
        );
        let mut usage = PricingUsage::all_known_zero();
        for meter in UsageMeter::INPUT_TOKEN_METERS {
            usage.set_known(meter, i64::MAX).unwrap();
        }
        let result = price(
            &snapshot,
            &input(
                usage,
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(has_issue(
            &result,
            PricingIssueKind::Overflow,
            None,
            Some(OverflowStage::TierBasis),
        ));
        assert_eq!(result.selected_band, None);
    }

    #[test]
    fn tou_matching_is_utc_start_inclusive_end_exclusive_and_defaults_to_one() {
        let snapshot = snapshot(
            ModelKind::Embedding,
            band(0, vec![item(UsageMeter::TokenUncachedInput, 10, 1, None)]),
            Vec::new(),
            vec![
                TouWindowCandidate {
                    weekday: 1,
                    start_minute: 60,
                    end_minute: 120,
                    multiplier_ppm: 0,
                },
                TouWindowCandidate {
                    weekday: 1,
                    start_minute: 120,
                    end_minute: 180,
                    multiplier_ppm: 10_000_000,
                },
            ],
        );
        let mut usage = PricingUsage::all_known_zero();
        usage.set_known(UsageMeter::TokenUncachedInput, 1).unwrap();
        for (minute_offset, multiplier, total) in [
            (0, 0, 0),
            (59, 0, 0),
            (60, 10_000_000, 100),
            (120, MULTIPLIER_SCALE, 10),
        ] {
            let result = price(
                &snapshot,
                &input(
                    usage.clone(),
                    MONDAY_0100 + minute_offset * 60_000,
                    RequestOutcome::UpstreamSuccess,
                    MULTIPLIER_SCALE,
                ),
            );
            assert_eq!(result.tou_multiplier_ppm, multiplier);
            assert_eq!(result.total_amount_picos, Some(total));
        }
    }

    #[test]
    fn numerator_multiplication_overflow_is_structured_and_has_no_total() {
        let snapshot = snapshot(
            ModelKind::Embedding,
            band(
                0,
                vec![item(UsageMeter::TokenUncachedInput, i64::MAX, 1, None)],
            ),
            Vec::new(),
            vec![TouWindowCandidate {
                weekday: 1,
                start_minute: 60,
                end_minute: 120,
                multiplier_ppm: 10_000_000,
            }],
        );
        let mut usage = PricingUsage::all_known_zero();
        usage
            .set_known(UsageMeter::TokenUncachedInput, i64::MAX)
            .unwrap();
        let result = price(
            &snapshot,
            &input(
                usage,
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(has_issue(
            &result,
            PricingIssueKind::Overflow,
            Some(UsageMeter::TokenUncachedInput),
            Some(OverflowStage::TouMultiplier),
        ));
        assert_eq!(result.lines[0].amount_picos, None);
        assert_eq!(result.total_amount_picos, None);
    }

    #[test]
    fn promotion_multiplication_overflow_is_distinguished_from_tou_overflow() {
        let snapshot = snapshot(
            ModelKind::Embedding,
            band(
                0,
                vec![item(
                    UsageMeter::TokenUncachedInput,
                    10_000_000_000_000,
                    1,
                    None,
                )],
            ),
            Vec::new(),
            vec![TouWindowCandidate {
                weekday: 1,
                start_minute: 60,
                end_minute: 120,
                multiplier_ppm: MULTIPLIER_SCALE,
            }],
        );
        let mut usage = PricingUsage::all_known_zero();
        usage
            .set_known(UsageMeter::TokenUncachedInput, 20_000_000_000_000)
            .unwrap();
        let result = price(
            &snapshot,
            &input(
                usage,
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(has_issue(
            &result,
            PricingIssueKind::Overflow,
            Some(UsageMeter::TokenUncachedInput),
            Some(OverflowStage::PromotionMultiplier),
        ));
    }

    #[test]
    fn rounded_line_and_total_i64_overflows_are_distinct() {
        let line_snapshot = complete_token_snapshot(i64::MAX, 1);
        let mut usage = PricingUsage::all_known_zero();
        usage.set_known(UsageMeter::TokenUncachedInput, 2).unwrap();
        let line = price(
            &line_snapshot,
            &input(
                usage,
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(has_issue(
            &line,
            PricingIssueKind::Overflow,
            Some(UsageMeter::TokenUncachedInput),
            Some(OverflowStage::RoundedAmount),
        ));

        let total_snapshot = snapshot(
            ModelKind::Chat,
            band(
                0,
                UsageMeter::TOKEN_METERS
                    .into_iter()
                    .map(|meter| {
                        item(
                            meter,
                            if matches!(
                                meter,
                                UsageMeter::TokenUncachedInput | UsageMeter::TokenOutput
                            ) {
                                i64::MAX
                            } else {
                                0
                            },
                            1,
                            None,
                        )
                    })
                    .collect(),
            ),
            Vec::new(),
            Vec::new(),
        );
        let mut usage = PricingUsage::all_known_zero();
        usage.set_known(UsageMeter::TokenUncachedInput, 1).unwrap();
        usage.set_known(UsageMeter::TokenOutput, 1).unwrap();
        let total = price(
            &total_snapshot,
            &input(
                usage,
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert!(has_issue(
            &total,
            PricingIssueKind::Overflow,
            None,
            Some(OverflowStage::TotalAmount),
        ));
        assert_eq!(total.total_amount_picos, None);
        let detailed = price_for_rating(
            &total_snapshot,
            &input(
                {
                    let mut usage = PricingUsage::all_known_zero();
                    usage.set_known(UsageMeter::TokenUncachedInput, 1).unwrap();
                    usage.set_known(UsageMeter::TokenOutput, 1).unwrap();
                    usage
                },
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
        );
        assert_eq!(detailed.known_subtotal_amount_picos, Some(i64::MAX));
    }

    #[test]
    fn pricing_inputs_reject_negative_or_unrepresentable_values() {
        assert_eq!(
            PricingUsageValue::known(-1),
            Err(PricingInputError::NegativeUsageQuantity)
        );
        assert_eq!(
            PricingInput::try_new(
                PricingUsage::all_known_zero(),
                -1,
                RequestOutcome::UpstreamSuccess,
                MULTIPLIER_SCALE,
            ),
            Err(PricingInputError::InvalidPricingAt)
        );
        assert_eq!(
            PricingInput::try_new(
                PricingUsage::all_known_zero(),
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                -1,
            ),
            Err(PricingInputError::InvalidPromotionMultiplier)
        );
        assert_eq!(
            PricingInput::try_new(
                PricingUsage::all_known_zero(),
                MONDAY_0100,
                RequestOutcome::UpstreamSuccess,
                MAX_PROMOTION_MULTIPLIER_PPM + 1,
            ),
            Err(PricingInputError::InvalidPromotionMultiplier)
        );
    }
}
