use thiserror::Error;

use crate::schema::enum_def::{BillingMode, CostNonBillableReason};
use crate::{
    domain::cost::rate_card::{
        MULTIPLIER_SCALE, PricingInput, PricingIssue, PricingIssueKind, PricingResult,
        PricingUsage, PublishedVersionSnapshot, RequestOutcome, ValidatedPublishedConfig,
        price_for_rating,
    },
    domain::usage::{UsageBillability, UsageFact, UsageFinality, UsageMeter, UsageValue},
};

use super::{
    CostFactDraft, CostFactIssue, CostFactLine, CostFactValidationError, MoneyPicos,
    RatingContextSnapshot, RatingContextState, RatingFingerprintError, RatingFingerprintInput,
    RatingIssueCode, RatingRequestOutcome, RatingStatus, rating_input_fingerprint,
};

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
            "Rate Card has no effective Published Version at pricing_at",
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
    fingerprint: super::RatingFingerprint,
    status: RatingStatus,
    code: RatingIssueCode,
    message: &'static str,
) -> Result<CostFactDraft, RatingEngineError> {
    let issue = CostFactIssue::try_new(0, code, None, None, Some(message.to_string()))?;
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
    fingerprint: super::RatingFingerprint,
) -> Result<CostFactDraft, RatingEngineError> {
    let version = context
        .version()
        .expect("resolved RatingContext always contains a Version snapshot");
    let pricing_snapshot = match pricing_snapshot(version) {
        Ok(snapshot) => snapshot,
        Err(_) => {
            return build_internal_failure(
                context,
                fingerprint,
                "frozen Rate Card snapshot is invalid",
            );
        }
    };
    let pricing_usage = pricing_usage(input.usage);
    let promotion_multiplier_ppm = context
        .promotion()
        .map_or(MULTIPLIER_SCALE, |promotion| promotion.multiplier().ppm());
    let pricing_input = match PricingInput::try_new(
        pricing_usage,
        context.pricing_at(),
        pricing_request_outcome(input.request_outcome),
        promotion_multiplier_ppm,
    ) {
        Ok(input) => input,
        Err(_) => {
            return build_internal_failure(context, fingerprint, "frozen pricing input is invalid");
        }
    };
    let result = price_for_rating(&pricing_snapshot, &pricing_input);
    build_priced_fact(input, context, fingerprint, result)
}

fn pricing_snapshot(
    version: &super::RateCardVersionSnapshot,
) -> Result<PublishedVersionSnapshot, String> {
    let config = ValidatedPublishedConfig::try_new(version.model_kind(), version.config().clone())
        .map_err(|error| format!("invalid frozen Rate Card config: {error}"))?;
    PublishedVersionSnapshot::try_new(
        version.rate_card_id(),
        version.version_id(),
        version.version_number(),
        version.revision(),
        version.model_kind(),
        version.currency().clone(),
        version.effective_from(),
        config,
    )
    .map_err(|error| format!("invalid frozen Rate Card identity: {error}"))
}

fn pricing_usage(fact: &UsageFact) -> PricingUsage {
    let mut usage = PricingUsage::all_unavailable();
    for meter in UsageMeter::ALL {
        if let UsageValue::Known { quantity, .. } = fact.meters().get(meter) {
            usage
                .set_known(meter, quantity.get())
                .expect("UsageFact quantities are non-negative");
        }
    }
    usage
}

fn pricing_request_outcome(outcome: RatingRequestOutcome) -> RequestOutcome {
    match outcome {
        RatingRequestOutcome::Succeeded => RequestOutcome::UpstreamSuccess,
        RatingRequestOutcome::Failed
        | RatingRequestOutcome::Cancelled
        | RatingRequestOutcome::Indeterminate => RequestOutcome::UpstreamDispatchedOnly,
    }
}

fn build_internal_failure(
    context: &RatingContextSnapshot,
    fingerprint: super::RatingFingerprint,
    message: &'static str,
) -> Result<CostFactDraft, RatingEngineError> {
    let issue = CostFactIssue::try_new(
        0,
        RatingIssueCode::InternalRatingFailure,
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

fn build_priced_fact(
    input: RatingEngineInput<'_>,
    context: &RatingContextSnapshot,
    fingerprint: super::RatingFingerprint,
    result: PricingResult,
) -> Result<CostFactDraft, RatingEngineError> {
    let currency = result.currency.clone();
    let lines = cost_lines(input.usage, &result)?;
    let issues = result
        .issues
        .iter()
        .enumerate()
        .map(|(ordinal, issue)| cost_issue(ordinal, issue))
        .collect::<Result<Vec<_>, _>>()?;
    let technical_failure = result
        .issues
        .iter()
        .any(|issue| issue.kind == PricingIssueKind::Overflow);
    let status = if technical_failure {
        RatingStatus::RatingFailed
    } else if input.usage.finality() == UsageFinality::Final && result.complete {
        RatingStatus::Rated
    } else if lines.is_empty() {
        RatingStatus::Unrated
    } else {
        RatingStatus::PartiallyRated
    };
    let calculated = if status == RatingStatus::Rated {
        Some(MoneyPicos::try_new(
            currency.clone(),
            result
                .total_amount_picos
                .expect("complete pricing result contains a total"),
        )?)
    } else {
        None
    };
    let known_subtotal = if matches!(
        status,
        RatingStatus::PartiallyRated | RatingStatus::RatingFailed
    ) {
        result
            .known_subtotal_amount_picos
            .map(|amount| MoneyPicos::try_new(currency.clone(), amount))
            .transpose()?
    } else {
        None
    };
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

fn cost_lines(
    usage: &UsageFact,
    result: &PricingResult,
) -> Result<Vec<CostFactLine>, CostFactValidationError> {
    let Some(band) = result.selected_band else {
        debug_assert!(result.lines.iter().all(|line| line.amount_picos.is_none()));
        return Ok(Vec::new());
    };
    let mut lines = Vec::new();
    for line in &result.lines {
        let Some(amount_picos) = line.amount_picos else {
            continue;
        };
        let formula = line
            .formula
            .expect("a successful pricing line always has formula terms");
        let value = usage.meters().get(line.meter);
        let (usage_quantity, usage_source) = match value {
            UsageValue::Known { quantity, source } => (Some(quantity.get()), Some(source)),
            UsageValue::NotApplicable | UsageValue::Unavailable => (None, None),
        };
        let (tou_weekday, tou_start_minute, tou_end_minute) = match result.matched_tou {
            Some(window) => (
                Some(window.weekday),
                Some(window.start_minute),
                Some(window.end_minute),
            ),
            None => (None, None, None),
        };
        let persisted = CostFactLine {
            ordinal: i16::try_from(lines.len())
                .map_err(|_| CostFactValidationError::InvalidLineOrdinal)?,
            meter: line.meter,
            usage_quantity,
            usage_source,
            band_min_total_input_tokens: band.min_total_input_tokens,
            band_is_tier: band.is_tier,
            quoted_amount_picos: formula.quoted_amount_picos,
            pricing_quantity: formula.pricing_quantity,
            charge_trigger: line.charge_trigger,
            trigger_matched: line.trigger_matched,
            tou_weekday,
            tou_start_minute,
            tou_end_minute,
            tou_multiplier_ppm: formula.tou_multiplier_ppm,
            promotion_multiplier_ppm: formula.promotion_multiplier_ppm,
            currency: result.currency.clone(),
            amount_picos,
        };
        persisted.validate()?;
        lines.push(persisted);
    }
    Ok(lines)
}

fn cost_issue(
    ordinal: usize,
    issue: &PricingIssue,
) -> Result<CostFactIssue, CostFactValidationError> {
    let (code, message) = match issue.kind {
        PricingIssueKind::MissingUsage => (
            RatingIssueCode::MissingUsage,
            "configured meter usage is unavailable".to_string(),
        ),
        PricingIssueKind::MissingPrice => (
            RatingIssueCode::MissingPrice,
            "positive applicable usage has no configured price".to_string(),
        ),
        PricingIssueKind::TierBasisUnavailable => (
            RatingIssueCode::TierBasisUnavailable,
            "tier basis usage is unavailable".to_string(),
        ),
        PricingIssueKind::Overflow => (
            RatingIssueCode::Overflow,
            format!("pricing arithmetic overflow at {:?}", issue.overflow_stage),
        ),
    };
    CostFactIssue::try_new(
        i16::try_from(ordinal).map_err(|_| CostFactValidationError::InvalidIssueOrdinal)?,
        code,
        issue.meter,
        None,
        Some(message),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::cost::{
            promotion::{PromotionMultiplier, PromotionSnapshot, PromotionTarget},
            rate_card::{
                ChargeTrigger, CurrencyCode, PriceBandCandidate, PriceItemCandidate,
                RateCardConfigCandidate, TouWindowCandidate,
            },
            rating::{RateCardBindingSnapshot, RateCardVersionSnapshot},
        },
        domain::usage::{UsageDetail, UsageEvidenceSource, UsageObservation, UsageProducerProfile},
        schema::enum_def::ModelKind,
    };

    const MONDAY_0100: i64 = 1_777_856_400_000;

    fn item(
        meter: UsageMeter,
        amount_picos: i64,
        trigger: Option<ChargeTrigger>,
    ) -> PriceItemCandidate {
        PriceItemCandidate {
            meter,
            amount_picos,
            pricing_quantity: 1,
            charge_trigger: trigger,
        }
    }

    fn config(items: Vec<PriceItemCandidate>) -> RateCardConfigCandidate {
        RateCardConfigCandidate {
            effective_from: Some(MONDAY_0100 - 1_000),
            base: Some(PriceBandCandidate {
                min_total_input_tokens: 0,
                items,
            }),
            tiers: vec![],
            tou_windows: vec![],
        }
    }

    fn context(
        model_kind: ModelKind,
        config: RateCardConfigCandidate,
        promotion_ppm: Option<i64>,
    ) -> RatingContextSnapshot {
        let version = RateCardVersionSnapshot::try_new(
            9,
            10,
            1,
            2,
            model_kind,
            CurrencyCode::parse("USD").unwrap(),
            MONDAY_0100 - 1_000,
            config,
        )
        .unwrap();
        let promotion = promotion_ppm.map(|ppm| {
            PromotionSnapshot::try_new(
                20,
                3,
                PromotionTarget::model(2).unwrap(),
                PromotionMultiplier::from_ppm(ppm).unwrap(),
                MONDAY_0100 - 1_000,
                None,
                None,
                None,
            )
            .unwrap()
        });
        RatingContextSnapshot::try_new(
            MONDAY_0100,
            1,
            2,
            3,
            Some(RateCardBindingSnapshot::try_new(2, 4, 9).unwrap()),
            Some(version),
            promotion,
            RatingContextState::Resolved,
        )
        .unwrap()
    }

    fn unresolved_context(state: RatingContextState) -> RatingContextSnapshot {
        let binding = RateCardBindingSnapshot::try_new(2, 4, 9).unwrap();
        RatingContextSnapshot::try_new(
            MONDAY_0100,
            1,
            2,
            3,
            match state {
                RatingContextState::MissingBinding => None,
                RatingContextState::MissingEffectiveVersion
                | RatingContextState::ResolutionFailed => Some(binding),
                RatingContextState::Resolved => unreachable!(),
            },
            None,
            None,
            state,
        )
        .unwrap()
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
                .observe_meter(
                    meter,
                    quantity,
                    if meter == UsageMeter::ImageInputCount {
                        UsageEvidenceSource::DerivedExact
                    } else {
                        UsageEvidenceSource::ProviderReported
                    },
                )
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

    fn rate(
        usage: &UsageFact,
        context: Option<&RatingContextSnapshot>,
        outcome: RatingRequestOutcome,
    ) -> CostFactDraft {
        rate_cost_fact(RatingEngineInput {
            request_outcome: outcome,
            usage,
            context,
        })
        .unwrap()
    }

    #[test]
    fn final_rating_maps_all_seven_meters_tier_tou_and_promotion_once() {
        let quantities = [
            (UsageMeter::TokenUncachedInput, 10),
            (UsageMeter::TokenCacheWrite, 2),
            (UsageMeter::TokenCacheRead, 3),
            (UsageMeter::TokenOutput, 4),
            (UsageMeter::ImageInputCount, 1),
            (UsageMeter::ImageOutputCount, 1),
        ];
        let usage = usage(
            UsageProducerProfile::AnthropicGeneration,
            UsageFinality::Final,
            &[],
            &quantities,
        );
        let items = UsageMeter::ALL
            .into_iter()
            .map(|meter| {
                item(
                    meter,
                    1,
                    (meter == UsageMeter::RequestCount).then_some(ChargeTrigger::UpstreamSuccess),
                )
            })
            .collect::<Vec<_>>();
        let mut config = config(items.clone());
        config.tiers.push(PriceBandCandidate {
            min_total_input_tokens: 10,
            items,
        });
        config.tou_windows.push(TouWindowCandidate {
            weekday: 1,
            start_minute: 60,
            end_minute: 120,
            multiplier_ppm: 2_000_000,
        });
        let context = context(ModelKind::Chat, config, Some(500_000));
        let fact = rate(&usage, Some(&context), RatingRequestOutcome::Succeeded);

        assert_eq!(fact.status(), RatingStatus::Rated);
        assert_eq!(fact.calculated().unwrap().amount_picos, 22);
        assert!(fact.known_subtotal().is_none());
        assert_eq!(fact.lines().len(), UsageMeter::ALL.len());
        assert!(fact.issues().is_empty());
        for (ordinal, line) in fact.lines().iter().enumerate() {
            assert_eq!(usize::try_from(line.ordinal).unwrap(), ordinal);
            assert!(line.band_is_tier);
            assert_eq!(line.band_min_total_input_tokens, 10);
            assert_eq!(line.tou_multiplier_ppm, 2_000_000);
            assert_eq!(line.promotion_multiplier_ppm, 500_000);
            assert_eq!(line.tou_weekday, Some(1));
        }
        let request = fact
            .lines()
            .iter()
            .find(|line| line.meter == UsageMeter::RequestCount)
            .unwrap();
        assert_eq!(request.usage_quantity, Some(1));
        assert_eq!(
            request.usage_source,
            Some(UsageEvidenceSource::DerivedExact)
        );
        assert_eq!(request.trigger_matched, Some(true));
    }

    #[test]
    fn gaps_and_finality_map_to_partial_or_unrated_without_recalculation() {
        let partial_usage = usage(
            UsageProducerProfile::OpenAiGeneration,
            UsageFinality::Final,
            &[UsageMeter::TokenOutput],
            &[],
        );
        let partial_context = context(
            ModelKind::Chat,
            config(vec![
                item(
                    UsageMeter::RequestCount,
                    5,
                    Some(ChargeTrigger::UpstreamDispatched),
                ),
                item(UsageMeter::TokenOutput, 2, None),
            ]),
            None,
        );
        let partial = rate(
            &partial_usage,
            Some(&partial_context),
            RatingRequestOutcome::Failed,
        );
        assert_eq!(partial.status(), RatingStatus::PartiallyRated);
        assert_eq!(partial.known_subtotal().unwrap().amount_picos, 5);
        assert_eq!(partial.lines().len(), 1);
        assert_eq!(partial.issues()[0].code, RatingIssueCode::MissingUsage);

        let unrated_context = context(
            ModelKind::Chat,
            config(vec![item(UsageMeter::TokenOutput, 2, None)]),
            None,
        );
        let unrated = rate(
            &partial_usage,
            Some(&unrated_context),
            RatingRequestOutcome::Failed,
        );
        assert_eq!(unrated.status(), RatingStatus::Unrated);
        assert!(unrated.known_subtotal().is_none());
        assert!(unrated.lines().is_empty());

        let nonfinal_without_line = usage(
            UsageProducerProfile::OpenAiGeneration,
            UsageFinality::NonFinal,
            &[UsageMeter::TokenOutput],
            &[],
        );
        let nonfinal_without_line = rate(
            &nonfinal_without_line,
            Some(&unrated_context),
            RatingRequestOutcome::Indeterminate,
        );
        assert_eq!(nonfinal_without_line.status(), RatingStatus::Unrated);
        assert!(nonfinal_without_line.lines().is_empty());

        let nonfinal_usage = usage(
            UsageProducerProfile::OpenAiEmbedding,
            UsageFinality::NonFinal,
            &[],
            &[(UsageMeter::TokenUncachedInput, 3)],
        );
        let nonfinal_context = context(
            ModelKind::Embedding,
            config(vec![item(UsageMeter::TokenUncachedInput, 2, None)]),
            None,
        );
        let nonfinal = rate(
            &nonfinal_usage,
            Some(&nonfinal_context),
            RatingRequestOutcome::Cancelled,
        );
        assert_eq!(nonfinal.status(), RatingStatus::PartiallyRated);
        assert_eq!(nonfinal.known_subtotal().unwrap().amount_picos, 6);
        assert!(nonfinal.issues().is_empty());
    }

    #[test]
    fn positive_unpriced_usage_is_a_gap_but_known_zero_is_not() {
        let context = context(
            ModelKind::Chat,
            config(vec![item(UsageMeter::TokenUncachedInput, 2, None)]),
            None,
        );
        let positive = usage(
            UsageProducerProfile::OpenAiGeneration,
            UsageFinality::Final,
            &[],
            &[(UsageMeter::TokenOutput, 3)],
        );
        let positive = rate(&positive, Some(&context), RatingRequestOutcome::Succeeded);
        assert_eq!(positive.status(), RatingStatus::PartiallyRated);
        assert!(
            positive
                .issues()
                .iter()
                .any(|issue| issue.code == RatingIssueCode::MissingPrice
                    && issue.meter == Some(UsageMeter::TokenOutput))
        );

        let zero = usage(
            UsageProducerProfile::OpenAiGeneration,
            UsageFinality::Final,
            &[],
            &[],
        );
        let zero = rate(&zero, Some(&context), RatingRequestOutcome::Succeeded);
        assert_eq!(zero.status(), RatingStatus::Rated);
        assert!(zero.issues().is_empty());
    }

    #[test]
    fn arithmetic_failure_preserves_prior_line_and_known_subtotal() {
        let billable_usage = usage(
            UsageProducerProfile::OpenAiEmbedding,
            UsageFinality::Final,
            &[],
            &[(UsageMeter::TokenUncachedInput, i64::MAX)],
        );
        let context = context(
            ModelKind::Embedding,
            config(vec![
                item(
                    UsageMeter::RequestCount,
                    5,
                    Some(ChargeTrigger::UpstreamDispatched),
                ),
                item(UsageMeter::TokenUncachedInput, i64::MAX, None),
            ]),
            None,
        );
        let failed = rate(
            &billable_usage,
            Some(&context),
            RatingRequestOutcome::Cancelled,
        );
        assert_eq!(failed.status(), RatingStatus::RatingFailed);
        assert!(failed.calculated().is_none());
        assert_eq!(failed.known_subtotal().unwrap().amount_picos, 5);
        assert_eq!(failed.lines().len(), 1);
        assert_eq!(failed.lines()[0].meter, UsageMeter::RequestCount);
        assert!(
            failed
                .issues()
                .iter()
                .any(|issue| issue.code == RatingIssueCode::Overflow)
        );
    }

    #[test]
    fn context_states_and_not_billable_cover_remaining_statuses() {
        let billable_usage = usage(
            UsageProducerProfile::OpenAiEmbedding,
            UsageFinality::Final,
            &[],
            &[],
        );
        for (state, status, code) in [
            (
                RatingContextState::MissingBinding,
                RatingStatus::Unrated,
                RatingIssueCode::MissingBinding,
            ),
            (
                RatingContextState::MissingEffectiveVersion,
                RatingStatus::Unrated,
                RatingIssueCode::MissingEffectiveVersion,
            ),
            (
                RatingContextState::ResolutionFailed,
                RatingStatus::RatingFailed,
                RatingIssueCode::ContextResolutionFailed,
            ),
        ] {
            let context = unresolved_context(state);
            let fact = rate(
                &billable_usage,
                Some(&context),
                RatingRequestOutcome::Indeterminate,
            );
            assert_eq!(fact.status(), status);
            assert_eq!(fact.issues()[0].code, code);
            assert!(fact.lines().is_empty());
        }

        let count_tokens = usage(
            UsageProducerProfile::GeminiCountTokens,
            UsageFinality::Final,
            &[],
            &[],
        );
        let not_billable = rate(&count_tokens, None, RatingRequestOutcome::Succeeded);
        assert_eq!(not_billable.status(), RatingStatus::NotBillable);
        assert!(not_billable.context().is_none());
        assert!(not_billable.lines().is_empty());
        assert!(not_billable.issues().is_empty());

        assert!(matches!(
            rate_cost_fact(RatingEngineInput {
                request_outcome: RatingRequestOutcome::Succeeded,
                usage: &billable_usage,
                context: None,
            }),
            Err(RatingEngineError::MissingBillableContext)
        ));
    }

    #[test]
    fn success_failure_cancel_and_indeterminate_audit_both_request_triggers() {
        let usage = usage(
            UsageProducerProfile::OpenAiEmbedding,
            UsageFinality::Final,
            &[],
            &[],
        );
        for trigger in [
            ChargeTrigger::UpstreamSuccess,
            ChargeTrigger::UpstreamDispatched,
        ] {
            let context = context(
                ModelKind::Embedding,
                config(vec![item(UsageMeter::RequestCount, 9, Some(trigger))]),
                None,
            );
            for outcome in [
                RatingRequestOutcome::Succeeded,
                RatingRequestOutcome::Failed,
                RatingRequestOutcome::Cancelled,
                RatingRequestOutcome::Indeterminate,
            ] {
                let fact = rate(&usage, Some(&context), outcome);
                assert_eq!(fact.status(), RatingStatus::Rated);
                let expected_match = trigger == ChargeTrigger::UpstreamDispatched
                    || outcome == RatingRequestOutcome::Succeeded;
                assert_eq!(fact.lines()[0].trigger_matched, Some(expected_match));
                assert_eq!(
                    fact.calculated().unwrap().amount_picos,
                    if expected_match { 9 } else { 0 }
                );
            }
        }
    }
}
