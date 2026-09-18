use thiserror::Error;

use crate::enums::{BillingMode, CostNonBillableReason};
use crate::{
    cost::rate_card::{ChargeTrigger, PriceBandV1},
    usage::{UsageBillability, UsageFact, UsageFinality, UsageMeter, UsageValue},
};

use super::{
    CostFactDraft, CostFactIssue, CostFactLine, CostFactValidationError, MoneyPicos,
    RatingContextSnapshot, RatingContextState, RatingFingerprint, RatingFingerprintError,
    RatingFingerprintInput, RatingIssueCode, RatingRequestOutcome, RatingStatus,
    SelectedPriceProfile, rating_input_fingerprint,
};

const ADJUSTMENT_SCALE_PPM: i64 = 1_000_000;

pub struct RatingEngineInput<'a> {
    pub request_outcome: RatingRequestOutcome,
    pub usage: &'a UsageFact,
    pub context: Option<&'a RatingContextSnapshot>,
}

#[derive(Debug, Error)]
pub enum RatingEngineError {
    #[error("billable usage requires a frozen RatingContext")]
    MissingBillableContext,
    #[error(transparent)]
    Fingerprint(#[from] RatingFingerprintError),
    #[error(transparent)]
    InvalidCostFact(#[from] CostFactValidationError),
}

pub fn rate_model_free_cost_fact(
    usage: &UsageFact,
    request_outcome: RatingRequestOutcome,
) -> Result<CostFactDraft, RatingEngineError> {
    let fingerprint = rating_input_fingerprint(RatingFingerprintInput::for_current_engine(
        Some(usage),
        request_outcome,
        None,
    ))?;
    CostFactDraft::try_new_with_billing(
        BillingMode::Free,
        Some(CostNonBillableReason::ModelFree),
        RatingStatus::NotBillable,
        None,
        None,
        None,
        Vec::new(),
        Vec::new(),
        fingerprint,
    )
    .map_err(Into::into)
}

pub fn rate_cost_fact(input: RatingEngineInput<'_>) -> Result<CostFactDraft, RatingEngineError> {
    if input.usage.billability() == UsageBillability::NotBillable {
        let fingerprint = rating_input_fingerprint(RatingFingerprintInput::for_current_engine(
            Some(input.usage),
            input.request_outcome,
            None,
        ))?;
        return CostFactDraft::try_new(
            RatingStatus::NotBillable,
            None,
            None,
            None,
            Vec::new(),
            Vec::new(),
            fingerprint,
        )
        .map_err(Into::into);
    }

    let context = input
        .context
        .ok_or(RatingEngineError::MissingBillableContext)?;
    let fingerprint = rating_input_fingerprint(RatingFingerprintInput::for_current_engine(
        Some(input.usage),
        input.request_outcome,
        Some(context),
    ))?;

    match context.state() {
        RatingContextState::MissingBinding => build_context_gap(
            context,
            fingerprint,
            RatingStatus::Unrated,
            RatingIssueCode::MissingBinding,
            "Model has no Rate Card binding",
        ),
        RatingContextState::MissingEffectiveVersion => build_context_gap(
            context,
            fingerprint,
            RatingStatus::Unrated,
            RatingIssueCode::MissingEffectiveVersion,
            "Rate Card has no effective Version at pricing_at",
        ),
        RatingContextState::ResolutionFailed => build_context_gap(
            context,
            fingerprint,
            RatingStatus::RatingFailed,
            RatingIssueCode::ContextResolutionFailed,
            "RatingContext resolution failed",
        ),
        RatingContextState::Resolved => rate_resolved(input, context, fingerprint),
    }
}

fn build_context_gap(
    context: &RatingContextSnapshot,
    fingerprint: RatingFingerprint,
    status: RatingStatus,
    code: RatingIssueCode,
    message: &'static str,
) -> Result<CostFactDraft, RatingEngineError> {
    let issue = CostFactIssue::try_new(0, code, None, None, None, None, Some(message.to_string()))?;
    CostFactDraft::try_new(
        status,
        Some(context.clone()),
        None,
        None,
        Vec::new(),
        vec![issue],
        fingerprint,
    )
    .map_err(Into::into)
}

fn rate_resolved(
    input: RatingEngineInput<'_>,
    context: &RatingContextSnapshot,
    fingerprint: RatingFingerprint,
) -> Result<CostFactDraft, RatingEngineError> {
    let Some(version) = context.version() else {
        return build_internal_failure(context, fingerprint, "resolved context has no Version");
    };
    let Some(profile) = context.price_profile() else {
        return build_internal_failure(context, fingerprint, "resolved context has no Profile");
    };
    let Some(selected_profile) = context.selected_profile() else {
        return build_internal_failure(
            context,
            fingerprint,
            "resolved context has no selected Profile",
        );
    };
    let totals = match input.usage.derived_totals() {
        Ok(totals) => totals,
        Err(_) => {
            return build_internal_failure(context, fingerprint, "Usage total arithmetic overflow");
        }
    };
    if !profile.tiers.is_empty() && totals.total_input_tokens.is_none() {
        let issue = CostFactIssue::try_new(
            0,
            RatingIssueCode::TierBasisUnavailable,
            None,
            None,
            None,
            None,
            Some("complete input-token usage is required to choose a price Band".to_string()),
        )?;
        return CostFactDraft::try_new(
            RatingStatus::Unrated,
            Some(context.clone()),
            None,
            None,
            Vec::new(),
            vec![issue],
            fingerprint,
        )
        .map_err(Into::into);
    }

    let (band_ordinal, band) = select_band(profile, totals.total_input_tokens.unwrap_or(0));
    let factor_ppm = context
        .adjustment()
        .map_or(ADJUSTMENT_SCALE_PPM, |adjustment| adjustment.factor_ppm());
    let currency = version.currency().clone();
    let mut lines = Vec::new();
    let mut pending_issues = Vec::new();
    let mut known_subtotal: i64 = 0;
    let mut technical_failure = false;

    for (price_item_ordinal, item) in band.items.iter().enumerate() {
        let value = input.usage.meters().get(item.meter);
        let (usage_quantity, usage_source) = match value {
            UsageValue::Known { quantity, source } => (quantity.get(), source),
            UsageValue::NotApplicable => continue,
            UsageValue::Unavailable => {
                pending_issues.push(PendingIssue::with_price_ref(
                    RatingIssueCode::MissingUsage,
                    Some(item.meter),
                    selected_profile,
                    band_ordinal,
                    price_item_ordinal,
                    "configured meter usage is unavailable",
                ));
                continue;
            }
        };
        let trigger_matched = item
            .charge_trigger
            .map(|trigger| request_trigger_matches(trigger, input.request_outcome));
        let charged_quantity = if trigger_matched == Some(false) {
            0
        } else {
            usage_quantity
        };
        let amounts = calculate_line_amounts(
            charged_quantity,
            item.amount_picos,
            item.pricing_quantity,
            factor_ppm,
        );
        let (unadjusted_amount_picos, amount_picos) = match amounts {
            Some(amounts) => amounts,
            None => {
                technical_failure = true;
                pending_issues.push(PendingIssue::with_price_ref(
                    RatingIssueCode::Overflow,
                    Some(item.meter),
                    selected_profile,
                    band_ordinal,
                    price_item_ordinal,
                    "pricing arithmetic overflow",
                ));
                continue;
            }
        };
        let Some(next_subtotal) = known_subtotal.checked_add(amount_picos) else {
            technical_failure = true;
            pending_issues.push(PendingIssue::with_price_ref(
                RatingIssueCode::Overflow,
                Some(item.meter),
                selected_profile,
                band_ordinal,
                price_item_ordinal,
                "pricing subtotal overflow",
            ));
            continue;
        };
        known_subtotal = next_subtotal;
        let line = CostFactLine {
            ordinal: i16::try_from(lines.len())
                .map_err(|_| CostFactValidationError::InvalidLineOrdinal)?,
            meter: item.meter,
            usage_quantity: Some(usage_quantity),
            usage_source: Some(usage_source),
            price_profile: selected_profile,
            band_ordinal: i16::try_from(band_ordinal)
                .map_err(|_| CostFactValidationError::InvalidLine)?,
            band_min_total_input_tokens: band.min_total_input_tokens,
            price_item_ordinal: i16::try_from(price_item_ordinal)
                .map_err(|_| CostFactValidationError::InvalidLine)?,
            quoted_amount_picos: item.amount_picos,
            pricing_quantity: item.pricing_quantity,
            charge_trigger: item.charge_trigger,
            trigger_matched,
            adjustment_factor_ppm: factor_ppm,
            currency: currency.clone(),
            unadjusted_amount_picos,
            amount_picos,
        };
        line.validate()?;
        lines.push(line);
    }

    for meter in UsageMeter::ALL {
        if band.items.iter().any(|item| item.meter == meter) {
            continue;
        }
        if let UsageValue::Known { quantity, .. } = input.usage.meters().get(meter)
            && quantity.get() > 0
        {
            pending_issues.push(PendingIssue::without_price_ref(
                RatingIssueCode::MissingPrice,
                Some(meter),
                "positive applicable usage has no configured price",
            ));
        }
    }

    let issues = pending_issues
        .into_iter()
        .enumerate()
        .map(|(ordinal, issue)| issue.finish(ordinal))
        .collect::<Result<Vec<_>, _>>()?;
    let complete = input.usage.finality() == UsageFinality::Final && issues.is_empty();
    let status = if technical_failure {
        RatingStatus::RatingFailed
    } else if complete {
        RatingStatus::Rated
    } else if lines.is_empty() {
        RatingStatus::Unrated
    } else {
        RatingStatus::PartiallyRated
    };
    let calculated = (status == RatingStatus::Rated)
        .then(|| MoneyPicos::try_new(currency.clone(), known_subtotal))
        .transpose()?;
    let known_subtotal = matches!(
        status,
        RatingStatus::PartiallyRated | RatingStatus::RatingFailed
    )
    .then(|| MoneyPicos::try_new(currency, known_subtotal))
    .transpose()?;

    CostFactDraft::try_new(
        status,
        Some(context.clone()),
        calculated,
        known_subtotal,
        lines,
        issues,
        fingerprint,
    )
    .map_err(Into::into)
}

fn select_band(
    profile: &crate::cost::rate_card::PriceProfileV1,
    total_input_tokens: i64,
) -> (usize, &PriceBandV1) {
    profile
        .tiers
        .iter()
        .enumerate()
        .rev()
        .find(|(_, band)| band.min_total_input_tokens <= total_input_tokens)
        .map_or((0, &profile.base), |(index, band)| (index + 1, band))
}

fn request_trigger_matches(trigger: ChargeTrigger, outcome: RatingRequestOutcome) -> bool {
    match trigger {
        ChargeTrigger::UpstreamSuccess => outcome == RatingRequestOutcome::Succeeded,
        ChargeTrigger::UpstreamDispatched => true,
    }
}

fn calculate_line_amounts(
    usage_quantity: i64,
    quoted_amount_picos: i64,
    pricing_quantity: i64,
    factor_ppm: i64,
) -> Option<(i64, i64)> {
    let raw = i128::from(usage_quantity).checked_mul(i128::from(quoted_amount_picos))?;
    let unadjusted = round_half_up(raw, i128::from(pricing_quantity))?;
    let adjusted_numerator = raw.checked_mul(i128::from(factor_ppm))?;
    let adjusted_denominator =
        i128::from(pricing_quantity).checked_mul(i128::from(ADJUSTMENT_SCALE_PPM))?;
    let adjusted = round_half_up(adjusted_numerator, adjusted_denominator)?;
    Some((
        i64::try_from(unadjusted).ok()?,
        i64::try_from(adjusted).ok()?,
    ))
}

fn round_half_up(numerator: i128, denominator: i128) -> Option<i128> {
    if numerator < 0 || denominator <= 0 {
        return None;
    }
    numerator
        .checked_add(denominator / 2)
        .map(|value| value / denominator)
}

fn build_internal_failure(
    context: &RatingContextSnapshot,
    fingerprint: RatingFingerprint,
    message: &'static str,
) -> Result<CostFactDraft, RatingEngineError> {
    let issue = CostFactIssue::try_new(
        0,
        RatingIssueCode::InternalRatingFailure,
        None,
        None,
        None,
        None,
        Some(message.to_string()),
    )?;
    CostFactDraft::try_new(
        RatingStatus::RatingFailed,
        Some(context.clone()),
        None,
        None,
        Vec::new(),
        vec![issue],
        fingerprint,
    )
    .map_err(Into::into)
}

struct PendingIssue {
    code: RatingIssueCode,
    meter: Option<UsageMeter>,
    price_profile: Option<SelectedPriceProfile>,
    band_ordinal: Option<i16>,
    price_item_ordinal: Option<i16>,
    safe_message: String,
}

impl PendingIssue {
    fn with_price_ref(
        code: RatingIssueCode,
        meter: Option<UsageMeter>,
        profile: SelectedPriceProfile,
        band_ordinal: usize,
        item_ordinal: usize,
        safe_message: &str,
    ) -> Self {
        Self {
            code,
            meter,
            price_profile: Some(profile),
            band_ordinal: i16::try_from(band_ordinal).ok(),
            price_item_ordinal: i16::try_from(item_ordinal).ok(),
            safe_message: safe_message.to_string(),
        }
    }

    fn without_price_ref(
        code: RatingIssueCode,
        meter: Option<UsageMeter>,
        safe_message: &str,
    ) -> Self {
        Self {
            code,
            meter,
            price_profile: None,
            band_ordinal: None,
            price_item_ordinal: None,
            safe_message: safe_message.to_string(),
        }
    }

    fn finish(self, ordinal: usize) -> Result<CostFactIssue, CostFactValidationError> {
        CostFactIssue::try_new(
            i16::try_from(ordinal).map_err(|_| CostFactValidationError::InvalidIssueOrdinal)?,
            self.code,
            self.meter,
            self.price_profile,
            self.band_ordinal,
            self.price_item_ordinal,
            Some(self.safe_message),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::{
            rate_card::{
                CurrencyCode, DaySelectorV1, PriceItemV1, PriceProfileV1, PricingAdjustmentV1,
                PricingPayloadV1, ScheduleWindowV1, ScheduledPricingV1, ValidatedPricingPayloadV1,
            },
            rating::history::{
                PricingAdjustmentSnapshot, RateCardBindingSnapshot, RateCardVersionSnapshot,
            },
        },
        enums::ModelKind,
        usage::{UsageDetail, UsageEvidenceSource, UsageObservation, UsageProducerProfile},
    };

    const MONDAY_0100: i64 = 1_777_856_400_000;

    fn item(meter: UsageMeter, amount_picos: i64, pricing_quantity: i64) -> PriceItemV1 {
        PriceItemV1 {
            meter,
            amount_picos,
            pricing_quantity,
            charge_trigger: (meter == UsageMeter::RequestCount)
                .then_some(ChargeTrigger::UpstreamDispatched),
        }
    }

    fn profile(mut items: Vec<PriceItemV1>) -> PriceProfileV1 {
        if !items
            .iter()
            .any(|item| item.meter == UsageMeter::RequestCount)
        {
            items.push(item(UsageMeter::RequestCount, 0, 1));
        }
        PriceProfileV1 {
            base: PriceBandV1 {
                min_total_input_tokens: 0,
                items,
            },
            tiers: Vec::new(),
        }
    }

    fn context(
        model_kind: ModelKind,
        pricing: PricingPayloadV1,
        factor_ppm: Option<i64>,
    ) -> RatingContextSnapshot {
        let validated = ValidatedPricingPayloadV1::try_new(model_kind, pricing).unwrap();
        let version = RateCardVersionSnapshot::try_new(
            9,
            10,
            1,
            model_kind,
            CurrencyCode::parse("USD").unwrap(),
            MONDAY_0100 - 1_000,
            validated,
        )
        .unwrap();
        let adjustment = factor_ppm.map(|factor_ppm| {
            let adjustment = PricingAdjustmentV1 {
                id: 20,
                model_id: 2,
                name: "test".to_string(),
                description: None,
                factor_ppm,
                starts_at: MONDAY_0100 - 1_000,
                ends_at: MONDAY_0100 + 1_000,
                stopped_at: None,
                created_at: MONDAY_0100 - 2_000,
            };
            PricingAdjustmentSnapshot::try_new(&adjustment, 2, MONDAY_0100).unwrap()
        });
        RatingContextSnapshot::try_new(
            MONDAY_0100,
            1,
            2,
            3,
            Some(RateCardBindingSnapshot::try_new(2, 4, 9).unwrap()),
            Some(version),
            adjustment,
            RatingContextState::Resolved,
        )
        .unwrap()
    }

    fn standard_context(
        model_kind: ModelKind,
        profile: PriceProfileV1,
        factor_ppm: Option<i64>,
    ) -> RatingContextSnapshot {
        context(
            model_kind,
            PricingPayloadV1 {
                standard: Some(profile),
                scheduled: None,
            },
            factor_ppm,
        )
    }

    fn usage(
        profile: UsageProducerProfile,
        finality: UsageFinality,
        missing: &[UsageMeter],
        quantities: &[(UsageMeter, i64)],
    ) -> UsageFact {
        let mut observation = UsageObservation::dispatched(profile);
        for meter in UsageMeter::ALL {
            if meter == UsageMeter::RequestCount
                || !profile.is_meter_applicable(meter)
                || missing.contains(&meter)
            {
                continue;
            }
            let quantity = quantities
                .iter()
                .find_map(|(candidate, quantity)| (*candidate == meter).then_some(*quantity))
                .unwrap_or(0);
            observation
                .observe_meter(meter, quantity, UsageEvidenceSource::ProviderReported)
                .unwrap();
        }
        for detail in UsageDetail::ALL {
            if profile.is_detail_applicable(detail) {
                observation
                    .observe_detail(detail, 0, UsageEvidenceSource::ProviderReported)
                    .unwrap();
            }
        }
        UsageFact::freeze(observation, finality).unwrap().fact
    }

    fn rate(usage: &UsageFact, context: &RatingContextSnapshot) -> CostFactDraft {
        rate_cost_fact(RatingEngineInput {
            request_outcome: RatingRequestOutcome::Succeeded,
            usage,
            context: Some(context),
        })
        .unwrap()
    }

    #[test]
    fn line_rounds_half_up_once_for_factor_boundaries() {
        let usage = usage(
            UsageProducerProfile::OpenAiEmbedding,
            UsageFinality::Final,
            &[],
            &[(UsageMeter::TokenUncachedInput, 1)],
        );
        for (factor, expected) in [(0, 0), (1, 0), (1_000_000, 1), (10_000_000, 5)] {
            let context = standard_context(
                ModelKind::Embedding,
                profile(vec![item(UsageMeter::TokenUncachedInput, 1, 2)]),
                Some(factor),
            );
            let fact = rate(&usage, &context);
            let line = fact
                .lines()
                .iter()
                .find(|line| line.meter == UsageMeter::TokenUncachedInput)
                .unwrap();
            assert_eq!(line.unadjusted_amount_picos, 1);
            assert_eq!(line.amount_picos, expected);
            assert_eq!(fact.calculated().unwrap().amount_picos, expected);
        }
    }

    #[test]
    fn selects_periodic_profile_and_crosses_band_at_complete_input_total() {
        let base = PriceBandV1 {
            min_total_input_tokens: 0,
            items: vec![
                item(UsageMeter::TokenUncachedInput, 1, 1),
                item(UsageMeter::RequestCount, 0, 1),
            ],
        };
        let tier = PriceBandV1 {
            min_total_input_tokens: 10,
            items: vec![
                item(UsageMeter::TokenUncachedInput, 4, 1),
                item(UsageMeter::RequestCount, 0, 1),
            ],
        };
        let default_profile = PriceProfileV1 {
            base: base.clone(),
            tiers: vec![tier],
        };
        let alternate_profile = PriceProfileV1 {
            base,
            tiers: vec![PriceBandV1 {
                min_total_input_tokens: 10,
                items: vec![
                    item(UsageMeter::TokenUncachedInput, 7, 1),
                    item(UsageMeter::RequestCount, 0, 1),
                ],
            }],
        };
        let context = context(
            ModelKind::Embedding,
            PricingPayloadV1 {
                standard: None,
                scheduled: Some(ScheduledPricingV1 {
                    default_profile,
                    alternate_profile,
                    timezone: "UTC".to_string(),
                    windows: vec![ScheduleWindowV1 {
                        day_selector: DaySelectorV1::EveryDay,
                        start_minute: 0,
                        end_minute: 1_440,
                    }],
                }),
            },
            None,
        );
        let usage = usage(
            UsageProducerProfile::OpenAiEmbedding,
            UsageFinality::Final,
            &[],
            &[(UsageMeter::TokenUncachedInput, 10)],
        );
        let fact = rate(&usage, &context);
        let line = fact
            .lines()
            .iter()
            .find(|line| line.meter == UsageMeter::TokenUncachedInput)
            .unwrap();
        assert_eq!(line.price_profile, SelectedPriceProfile::PeriodicAlternate);
        assert_eq!(line.band_ordinal, 1);
        assert_eq!(line.price_item_ordinal, 0);
        assert_eq!(line.amount_picos, 70);
        let encoded = crate::cost::rating::history::encode_cost_fact_detail(&fact).unwrap();
        let decoded = crate::cost::rating::history::decode_cost_fact_detail(
            crate::cost::rating::history::COST_FACT_DETAIL_SCHEMA_VERSION_V1,
            encoded.payload(),
            encoded.digest(),
        )
        .unwrap();
        let selected = decoded.selected_band().unwrap();
        assert_eq!(selected.profile, SelectedPriceProfile::PeriodicAlternate);
        assert_eq!(selected.band_ordinal, 1);
        assert_eq!(selected.band.items.len(), 2);
        assert_eq!(decoded.lines()[0].ordinal, 0);
    }

    #[test]
    fn unknown_usage_and_missing_price_preserve_known_subtotal_and_references() {
        let partial_usage = usage(
            UsageProducerProfile::OpenAiGeneration,
            UsageFinality::Final,
            &[UsageMeter::TokenOutput],
            &[(UsageMeter::TokenUncachedInput, 3)],
        );
        let context = standard_context(
            ModelKind::Chat,
            profile(vec![
                item(UsageMeter::TokenUncachedInput, 2, 1),
                item(UsageMeter::TokenOutput, 5, 1),
            ]),
            None,
        );
        let fact = rate(&partial_usage, &context);
        assert_eq!(fact.status(), RatingStatus::PartiallyRated);
        assert_eq!(fact.known_subtotal().unwrap().amount_picos, 6);
        let issue = fact
            .issues()
            .iter()
            .find(|issue| issue.code == RatingIssueCode::MissingUsage)
            .unwrap();
        assert_eq!(issue.price_profile, Some(SelectedPriceProfile::Standard));
        assert_eq!(issue.band_ordinal, Some(0));
        assert!(issue.price_item_ordinal.is_some());

        let unpriced_context = standard_context(
            ModelKind::Chat,
            profile(vec![item(UsageMeter::TokenUncachedInput, 2, 1)]),
            None,
        );
        let positive_output = usage(
            UsageProducerProfile::OpenAiGeneration,
            UsageFinality::Final,
            &[],
            &[(UsageMeter::TokenOutput, 1)],
        );
        let fact = rate(&positive_output, &unpriced_context);
        assert!(fact.issues().iter().any(|issue| {
            issue.code == RatingIssueCode::MissingPrice
                && issue.meter == Some(UsageMeter::TokenOutput)
        }));
    }

    #[test]
    fn arithmetic_overflow_is_a_typed_failed_fact() {
        let usage = usage(
            UsageProducerProfile::OpenAiEmbedding,
            UsageFinality::Final,
            &[],
            &[(UsageMeter::TokenUncachedInput, i64::MAX)],
        );
        let context = standard_context(
            ModelKind::Embedding,
            profile(vec![item(UsageMeter::TokenUncachedInput, i64::MAX, 1)]),
            Some(10_000_000),
        );
        let fact = rate(&usage, &context);
        assert_eq!(fact.status(), RatingStatus::RatingFailed);
        assert!(fact.calculated().is_none());
        assert_eq!(fact.known_subtotal().unwrap().amount_picos, 0);
        assert_eq!(fact.issues()[0].code, RatingIssueCode::Overflow);
    }

    #[test]
    fn context_gaps_and_non_billable_usage_keep_closed_shapes() {
        let billable = usage(
            UsageProducerProfile::OpenAiEmbedding,
            UsageFinality::Final,
            &[],
            &[],
        );
        let missing = RatingContextSnapshot::try_new(
            MONDAY_0100,
            1,
            2,
            3,
            None,
            None,
            None,
            RatingContextState::MissingBinding,
        )
        .unwrap();
        let fact = rate(&billable, &missing);
        assert_eq!(fact.status(), RatingStatus::Unrated);
        assert_eq!(fact.issues()[0].code, RatingIssueCode::MissingBinding);

        let count_tokens = usage(
            UsageProducerProfile::GeminiCountTokens,
            UsageFinality::Final,
            &[],
            &[],
        );
        let fact = rate_cost_fact(RatingEngineInput {
            request_outcome: RatingRequestOutcome::Succeeded,
            usage: &count_tokens,
            context: None,
        })
        .unwrap();
        assert_eq!(fact.status(), RatingStatus::NotBillable);
        assert!(fact.context().is_none());
    }
}
