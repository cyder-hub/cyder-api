use super::*;
use crate::{
    channel::{
        CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity, ChannelType,
        FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
    },
    cost::{
        UsdCostCoverage, UsdFxSnapshot, UsdSourceCost, UsdValuation,
        rate_card::{
            ChargeTrigger, CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1,
            PricingPayloadV1, ValidatedPricingPayloadV1,
        },
        rating::{
            RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextState, RatingStatus,
        },
    },
    enums::{
        ActualResponseMode, BillingMode, CostNonBillableReason, CreditAccountStatus,
        DownstreamProtocol, ExecutionStage, ModelKind, ProxyErrorCode, RequestOperation,
        RequestStreamMode, ResponseVisibility, UpstreamOutcome,
    },
    fx::FxRatio,
    provider::ProviderCredentialSummary,
    request_evidence::*,
    request_patch::evaluate_request_patch_variants_for_channel,
    usage::{
        UsageBillability, UsageCompleteness, UsageFinality, UsageObservation, UsageProducerProfile,
    },
};

fn record() -> RequestRecord {
    RequestRecord::try_new(super::super::record::tests::input()).unwrap()
}
fn usage(record: &RequestRecord, finality: UsageFinality) -> UsageFact {
    let identity = record
        .target()
        .unwrap()
        .channel_api
        .as_ref()
        .unwrap()
        .identity()
        .api();
    let profile = UsageProducerProfile::for_channel_api(&identity).unwrap();
    UsageFact::freeze(UsageObservation::dispatched(profile), finality)
        .unwrap()
        .fact
}
fn parts(record: RequestRecord) -> EvidenceEnvelopeV16Input {
    EvidenceEnvelopeV16Input {
        request_record: record,
        usage_fact: None,
        billing_context: None,
        rating_context: None,
        initial_cost_fact: None,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: vec![],
        artifact_initial_manifests: vec![],
    }
}
fn free_parts() -> EvidenceEnvelopeV16Input {
    let mut input = parts(record());
    input.usage_fact = Some(usage(&input.request_record, UsageFinality::Final));
    input.billing_context =
        Some(BillingContextSnapshot::try_new(1001, BillingMode::Free, None, None, None).unwrap());
    rebuild(&mut input);
    input
}
fn rating(record: &RequestRecord, extra_token_price: bool) -> RatingContextSnapshot {
    rating_with_amount(record, extra_token_price, 5)
}
fn rating_with_amount(
    record: &RequestRecord,
    extra_token_price: bool,
    amount_picos: i64,
) -> RatingContextSnapshot {
    let mut items = vec![PriceItemV1 {
        meter: crate::usage::UsageMeter::RequestCount,
        amount_picos,
        pricing_quantity: 1,
        charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
    }];
    if extra_token_price {
        items.push(PriceItemV1 {
            meter: crate::usage::UsageMeter::TokenOutput,
            amount_picos: 7,
            pricing_quantity: 1,
            charge_trigger: None,
        });
    }
    let pricing = ValidatedPricingPayloadV1::try_new(
        ModelKind::Chat,
        PricingPayloadV1 {
            standard: Some(PriceProfileV1 {
                base: PriceBandV1 {
                    min_total_input_tokens: 0,
                    items,
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let version = RateCardVersionSnapshot::try_new(
        9,
        10,
        1,
        ModelKind::Chat,
        CurrencyCode::parse("USD").unwrap(),
        1,
        pricing,
    )
    .unwrap();
    RatingContextSnapshot::try_new(
        1001,
        record
            .target()
            .unwrap()
            .channel_api
            .as_ref()
            .unwrap()
            .identity(),
        Some(RateCardBindingSnapshot::try_new(2, 0, 9).unwrap()),
        Some(version),
        None,
        RatingContextState::Resolved,
    )
    .unwrap()
}
fn metered_parts(extra_token_price: bool) -> EvidenceEnvelopeV16Input {
    let mut input = parts(record());
    input.usage_fact = Some(usage(&input.request_record, UsageFinality::Final));
    let rating = rating(&input.request_record, extra_token_price);
    input.billing_context = Some(
        BillingContextSnapshot::try_new(
            1001,
            BillingMode::Metered,
            Some(rating.clone()),
            Some(BillingFxSnapshot {
                source_currency: CurrencyCode::parse("USD").unwrap(),
                account_currency: CurrencyCode::parse("USD").unwrap(),
                ratio: FxRatio::same_currency(),
                fact_id: 6,
                observation_id: 7,
                derivation: None,
                readiness_anchor_only: true,
                provider: None,
                provider_date: None,
                published_at: None,
                fetched_at: 1,
                effective_at: 1,
                created_at: 1,
            }),
            Some(BillingCreditSnapshot {
                facts: BillingCreditFacts {
                    account_id: 8,
                    api_key_id: 3,
                    currency: crate::credit::AccountCurrency::Usd,
                    status: CreditAccountStatus::Open,
                    revision: BillingCreditRevision {
                        projection: 1,
                        account: 1,
                    },
                    available_amount_picos: 100,
                    consumed_amount_picos: 0,
                    unknown_exposure_count: 0,
                    updated_at: 1,
                },
                verified_at: 1000,
                in_flight_count: 1,
            }),
        )
        .unwrap(),
    );
    input.rating_context = Some(rating);
    rebuild(&mut input);
    input
}
fn rebuild(input: &mut EvidenceEnvelopeV16Input) {
    input.initial_cost_fact = build_initial_cost_fact(
        &input.request_record,
        input.usage_fact.as_ref(),
        input.billing_context.as_ref(),
        input.rating_context.as_ref(),
    )
    .unwrap();
    input.terminal_credit = build_terminal_credit_settlement(
        input.billing_context.as_ref(),
        input.initial_cost_fact.as_ref(),
    )
    .unwrap();
}
fn usd_capture(input: &EvidenceEnvelopeV16Input) -> UsdInitialCapture {
    let fact = input.initial_cost_fact.as_ref().unwrap();
    let money = fact.calculated().or_else(|| fact.known_subtotal());
    let currency = money.map(|money| money.currency.clone()).or_else(|| {
        fact.context()
            .and_then(|context| context.version())
            .map(|version| version.currency().clone())
    });
    let source = UsdSourceCost::try_new(
        match fact.status() {
            RatingStatus::Rated => UsdCostCoverage::Complete,
            RatingStatus::PartiallyRated => UsdCostCoverage::Partial,
            _ => UsdCostCoverage::Unknown,
        },
        currency,
        money.map(|money| money.amount_picos),
        1001,
        fact.input_fingerprint(),
        *crate::cost::rating::encode_cost_fact_detail(fact)
            .unwrap()
            .digest()
            .as_bytes(),
    )
    .unwrap();
    let valuation = UsdValuation::from_source(
        &source,
        money.map(|_| UsdFxSnapshot::same_currency(1001).unwrap()),
    )
    .unwrap();
    UsdInitialCapture::try_new(source, valuation).unwrap()
}
fn failed_record() -> RequestRecord {
    let mut input = super::super::record::tests::input();
    input.target = None;
    input.upstream = None;
    input.upstream_outcome = UpstreamOutcome::NotDispatched;
    input.stream_mode = RequestStreamMode::Unknown;
    input.actual_response_mode = ActualResponseMode::NotFormed;
    input.downstream_http_status = None;
    input.outcome = TerminalOutcome::error(
        ExecutionStage::Parse,
        ResponseVisibility::NotVisible,
        ErrorFacts::try_new(
            ProxyErrorCode::InvalidRequestError,
            400,
            None,
            None,
            "invalid request",
        )
        .unwrap(),
    )
    .unwrap();
    input.timing = RequestTiming::try_new(RequestTimingInput {
        received_at: 1000,
        total_duration_ms: 1,
        upstream_request_sent_at: None,
        upstream_request_sent_after_ms: None,
        upstream_response_headers_after_ms: None,
        upstream_first_body_chunk_after_ms: None,
        first_response_body_after_ms: None,
        first_token_after_ms: None,
        max_upstream_response_idle_ms: None,
    })
    .unwrap();
    RequestRecord::try_new(input).unwrap()
}
fn selection_events(record: &RequestRecord) -> Vec<DiagnosticEventV5> {
    let api = record.target().unwrap().channel_api.as_ref().unwrap();
    let mut collector = DiagnosticCollectorV5::new(record.request_id().clone());
    collector
        .try_record(
            ExecutionStage::Capability,
            1,
            DiagnosticDetailV5::ChannelApiSelected(
                ChannelApiSelectedDetailV3::capture(api, record.downstream_protocol()).unwrap(),
            ),
        )
        .unwrap();
    collector
        .try_record(
            ExecutionStage::Materialize,
            1,
            DiagnosticDetailV5::ProviderKeySelected(ProviderKeySelectedDetailV1 {
                strategy: ProviderKeySelectionStrategyV1::Queue,
                eligible_count: 1,
                provider_key_id: 5,
            }),
        )
        .unwrap();
    collector.into_events()
}
fn manifest(request_id: &RequestRecordId, kind: ArtifactKindV4) -> ArtifactInitialManifestV4 {
    ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
        request_id: request_id.clone(),
        artifact_kind: kind,
        failure_code: ArtifactFailureCodeV4::WriterUnavailable,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: Some(0),
        captured_at: 1010,
    })
    .unwrap()
}

#[test]
fn dispatched_current_envelope_cannot_omit_usage_fact() {
    let record = RequestRecord::try_new(super::super::record::tests::input()).unwrap();
    let input = EvidenceEnvelopeV16Input {
        request_record: record,
        usage_fact: None,
        billing_context: None,
        rating_context: None,
        initial_cost_fact: None,
        usd_initial_capture: None,
        terminal_credit: None,
        diagnostic_events: vec![],
        artifact_initial_manifests: vec![],
    };
    assert_eq!(
        EvidenceEnvelopeV16::try_new(input),
        Err(EvidenceEnvelopeValidationError::UsageFactInvalid)
    );
}

#[test]
fn predispatch_failure_is_a_sealed_current_envelope_without_fabricated_financial_identity() {
    let envelope = EvidenceEnvelopeV16::try_new(parts(failed_record())).unwrap();
    assert_eq!(envelope.schema_version(), 16);
    assert!(envelope.usage_fact().is_none());
    assert!(envelope.initial_cost_fact().is_none());
    assert!(envelope.credit_settlement().is_none());
    assert!(envelope.request_record().target().is_none());
    assert!(envelope.diagnostic_events().is_empty());
    assert_eq!(envelope.diagnostic_timeline().schema_version(), 3);
}

#[test]
fn instance_default_can_differ_from_initial_default_but_historical_rules_cannot_enter_v16() {
    let mut facts = failed_record().into_input_for_test();
    facts.downstream_protocol = DownstreamProtocol::Anthropic;
    facts.target = super::super::record::tests::input().target;
    let mut identity_input = FrozenChannelApiIdentityInput {
        provider_id: 1,
        provider_version_id: 11,
        model_id: 2,
        model_version_id: 22,
        api: ChannelApiIdentity {
            channel_type: ChannelType::Openai,
            api_id: ChannelApiId::ChatCompletions,
        },
        request_contract: crate::channel::ApiRequestContractId::ChatCompletions,
        rules_version: CHANNEL_RULES_VERSION,
    };
    let identity = FrozenChannelApiIdentity::try_new_current(identity_input).unwrap();
    let snapshot = SelectedChannelApiSnapshot::current_with_policy_for_test(
        identity,
        facts.downstream_protocol,
        None,
        None,
        crate::channel::GenerationApiPolicy::try_new(
            ChannelType::Openai,
            ChannelApiId::ChatCompletions,
            [],
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        snapshot.selection_reason(),
        ChannelApiSelectionReason::InstanceDefault
    );
    assert_ne!(
        identity.api().api_id,
        ChannelType::Openai
            .definition()
            .default_generation_api()
            .unwrap()
            .id
    );
    facts.target.as_mut().unwrap().channel_api = Some(snapshot.clone());
    let record = RequestRecord::try_new(facts.clone()).unwrap();
    let mut input = parts(record);
    let mut collector = DiagnosticCollectorV5::new(input.request_record.request_id().clone());
    collector
        .try_record(
            ExecutionStage::Capability,
            1,
            DiagnosticDetailV5::ChannelApiSelected(
                ChannelApiSelectedDetailV3::capture(&snapshot, facts.downstream_protocol).unwrap(),
            ),
        )
        .unwrap();
    input.diagnostic_events = collector.into_events();
    EvidenceEnvelopeV16::try_new(input).unwrap();

    // Retaining the proof while changing the request cannot forge its reason.
    facts.downstream_protocol = DownstreamProtocol::Gemini;
    assert_eq!(
        EvidenceEnvelopeV16::try_new(parts(RequestRecord::try_new(facts.clone()).unwrap())),
        Err(EvidenceEnvelopeValidationError::GenerationSelectionInvalid)
    );
    facts.downstream_protocol = DownstreamProtocol::Anthropic;

    identity_input.rules_version = crate::channel::HISTORICAL_CHANNEL_RULES_V1;
    assert!(FrozenChannelApiIdentity::try_new_current(identity_input).is_err());
    let historical_identity = FrozenChannelApiIdentity::try_from(identity_input).unwrap();
    facts.target.as_mut().unwrap().channel_api = Some(
        SelectedChannelApiSnapshot::try_new(
            historical_identity,
            ChannelApiSelectionReason::OnlyLegalApi,
            None,
            None,
        )
        .unwrap(),
    );
    assert_eq!(
        EvidenceEnvelopeV16::try_new(parts(RequestRecord::try_new(facts).unwrap())),
        Err(EvidenceEnvelopeValidationError::GenerationSelectionInvalid)
    );
}

#[test]
fn missing_policy_or_generation_proof_is_rejected_before_financial_admission() {
    let mut facts = failed_record().into_input_for_test();
    facts.target = super::super::record::tests::input().target;
    let identity = facts
        .target
        .as_ref()
        .unwrap()
        .channel_api
        .as_ref()
        .unwrap()
        .identity();
    facts.target.as_mut().unwrap().channel_api = Some(
        SelectedChannelApiSnapshot::try_new(
            identity,
            ChannelApiSelectionReason::ChannelDefault,
            None,
            None,
        )
        .unwrap(),
    );
    let record = RequestRecord::try_new(facts).unwrap();
    assert_eq!(
        EvidenceEnvelopeV16::try_new(parts(record)),
        Err(EvidenceEnvelopeValidationError::GenerationSelectionInvalid)
    );
}

#[test]
fn no_legal_planning_diagnostics_must_match_the_actual_frozen_provider_and_model_versions() {
    let mut facts = failed_record().into_input_for_test();
    facts.downstream_protocol = DownstreamProtocol::Anthropic;
    facts.target = super::super::record::tests::input().target;
    facts.target.as_mut().unwrap().channel_api = None;
    for (provider_version, model_version, valid) in
        [(11, 22, true), (99, 22, false), (11, 99, false)]
    {
        let proof =
            FrozenGenerationPlanningFailure::try_from(FrozenGenerationPlanningFailureInput {
                policy: FrozenGenerationApiPolicy::capture(
                    1,
                    provider_version,
                    ChannelType::Openai,
                    crate::channel::GenerationApiPolicy::initial(ChannelType::Openai),
                )
                .unwrap(),
                model_id: 2,
                model_version_id: model_version,
                downstream_protocol: facts.downstream_protocol,
                candidates: ChannelType::Openai
                    .generation_api_priority()
                    .iter()
                    .map(|&api_id| GenerationCandidateEvidence {
                        api_id,
                        disposition: GenerationCandidateDisposition::Excluded {
                            reason: GenerationCandidateExclusion::SemanticRejected,
                        },
                    })
                    .collect(),
            })
            .unwrap();
        let record = RequestRecord::try_new(facts.clone()).unwrap();
        let mut collector = DiagnosticCollectorV5::new(record.request_id().clone());
        collector
            .try_record(
                ExecutionStage::Capability,
                1,
                DiagnosticDetailV5::ChannelApiPlanningFailed(ChannelApiPlanningFailedDetailV3 {
                    provider_id: 1,
                    channel_type: ChannelType::Openai,
                    operation: RequestOperation::Generation,
                    downstream_protocol: facts.downstream_protocol,
                    failure: ChannelApiPlanningFailureV2::NoLegalApi,
                    total_count: 2,
                    eligible_count: 0,
                    protocol_match_count: 0,
                    generation_planning_failure: Some(proof),
                }),
            )
            .unwrap();
        let mut input = parts(record);
        input.diagnostic_events = collector.into_events();
        let result = EvidenceEnvelopeV16::try_new(input);
        if valid {
            result.unwrap();
        } else {
            assert_eq!(
                result,
                Err(EvidenceEnvelopeValidationError::DiagnosticIdentityInvalid)
            );
        }
    }
}

#[test]
fn predispatch_failure_rejects_usage_cost_rating_billing_credit_and_usd() {
    for field in 0..6 {
        let mut input = parts(failed_record());
        let metered = metered_parts(false);
        match field {
            0 => input.usage_fact = metered.usage_fact,
            1 => input.initial_cost_fact = metered.initial_cost_fact,
            2 => input.rating_context = metered.rating_context,
            3 => input.billing_context = metered.billing_context,
            4 => input.terminal_credit = metered.terminal_credit,
            _ => input.usd_initial_capture = Some(usd_capture(&metered)),
        }
        assert!(EvidenceEnvelopeV16::try_new(input).is_err());
    }
}

#[test]
fn free_dispatch_retains_usage_without_money_or_credit_and_is_not_a_fake_metered_fact() {
    let envelope = EvidenceEnvelopeV16::try_new(free_parts()).unwrap();
    let fact = envelope.initial_cost_fact().unwrap();
    assert_eq!(fact.billing_mode(), BillingMode::Free);
    assert_eq!(
        fact.non_billable_reason(),
        Some(CostNonBillableReason::ModelFree)
    );
    assert_eq!(fact.status(), RatingStatus::NotBillable);
    assert!(envelope.usage_fact().is_some());
    assert!(fact.calculated().is_none());
    assert!(envelope.credit_settlement().is_none());
    assert_eq!(fact.schema_version(), 3);
    assert_eq!(fact.engine_version(), 3);
}

#[test]
fn metered_dispatch_freezes_current_api_and_deterministic_usage_cost_credit() {
    let envelope = EvidenceEnvelopeV16::try_new(metered_parts(false)).unwrap();
    let fact = envelope.initial_cost_fact().unwrap();
    assert_eq!(fact.status(), RatingStatus::Rated);
    assert_eq!(fact.calculated().unwrap().amount_picos, 5);
    assert_eq!(
        envelope.usage_fact().unwrap().completeness(),
        UsageCompleteness::Partial
    );
    assert_eq!(envelope.credit_settlement().unwrap().api_key_id, 3);
    assert_eq!(envelope.credit_settlement().unwrap().credit_account_id, 8);
    assert_eq!(envelope.credit_transaction().unwrap().amount_picos, -5);
    assert_eq!(
        envelope
            .credit_balance_projection()
            .unwrap()
            .unknown_exposure_delta,
        0
    );
}

#[test]
fn partial_rating_preserves_known_subtotal_and_unknown_credit_exposure() {
    let envelope = EvidenceEnvelopeV16::try_new(metered_parts(true)).unwrap();
    let fact = envelope.initial_cost_fact().unwrap();
    assert_eq!(fact.status(), RatingStatus::PartiallyRated);
    assert!(fact.calculated().is_none());
    assert_eq!(fact.known_subtotal().unwrap().amount_picos, 5);
    assert_eq!(envelope.credit_transaction().unwrap().amount_picos, -5);
    assert_eq!(
        envelope
            .credit_balance_projection()
            .unwrap()
            .unknown_exposure_delta,
        1
    );
}

#[test]
fn current_credit_preserves_known_zero_unknown_zero_cancellation_and_fx_overflow() {
    use crate::enums::CreditSettlementStatus;

    for (amount, partial, cancelled, overflow, expected_status, expected_amount, unknown) in [
        (
            21,
            false,
            false,
            false,
            CreditSettlementStatus::Settled,
            Some(21),
            0,
        ),
        (
            21,
            true,
            false,
            false,
            CreditSettlementStatus::PartiallySettled,
            Some(21),
            1,
        ),
        (
            0,
            true,
            false,
            false,
            CreditSettlementStatus::PartiallySettled,
            Some(0),
            1,
        ),
        (
            0,
            false,
            false,
            false,
            CreditSettlementStatus::Settled,
            Some(0),
            0,
        ),
        (
            21,
            false,
            true,
            false,
            CreditSettlementStatus::PartiallySettled,
            Some(21),
            1,
        ),
        (
            21,
            true,
            true,
            false,
            CreditSettlementStatus::PartiallySettled,
            Some(21),
            1,
        ),
        (
            i64::MAX / 2,
            false,
            false,
            true,
            CreditSettlementStatus::Unsettled,
            None,
            1,
        ),
        (
            0,
            false,
            true,
            false,
            CreditSettlementStatus::PartiallySettled,
            Some(0),
            1,
        ),
        (
            0,
            true,
            true,
            false,
            CreditSettlementStatus::PartiallySettled,
            Some(0),
            1,
        ),
        (
            i64::MAX / 2,
            false,
            true,
            true,
            CreditSettlementStatus::Unsettled,
            None,
            1,
        ),
    ] {
        let mut input = metered_parts(partial);
        if cancelled {
            let mut facts = input.request_record.facts().clone();
            facts.upstream_outcome = UpstreamOutcome::Indeterminate;
            facts.outcome = TerminalOutcome::cancelled(
                ExecutionStage::UpstreamResponse,
                ResponseVisibility::HeadersCommitted,
                ErrorFacts::try_new(
                    ProxyErrorCode::ClientCancelledError,
                    499,
                    None,
                    None,
                    "cancelled after dispatch",
                )
                .unwrap(),
            )
            .unwrap();
            input.request_record = RequestRecord::try_new(facts).unwrap();
            input.usage_fact = Some(usage(&input.request_record, UsageFinality::NonFinal));
        }
        let rating = rating_with_amount(&input.request_record, partial, amount);
        let original = input.billing_context.as_ref().unwrap();
        let mut fx = original.fx().unwrap().clone();
        let mut credit = original.credit().unwrap().clone();
        if overflow {
            fx.account_currency = CurrencyCode::parse("CNY").unwrap();
            fx.ratio = FxRatio::try_new(7, 1).unwrap();
            fx.readiness_anchor_only = false;
            fx.derivation = Some(crate::fx::FxRateDerivation::Direct);
            credit.facts.currency = crate::credit::AccountCurrency::Cny;
        }
        input.billing_context = Some(
            BillingContextSnapshot::try_new(
                1001,
                BillingMode::Metered,
                Some(rating.clone()),
                Some(fx),
                Some(credit),
            )
            .unwrap(),
        );
        input.rating_context = Some(rating);
        rebuild(&mut input);
        input.usd_initial_capture = Some(usd_capture(&input));
        let envelope = EvidenceEnvelopeV16::try_new(input).unwrap();
        let settlement = envelope.credit_settlement().unwrap();
        assert_eq!(settlement.status, expected_status);
        assert_eq!(settlement.converted_amount_picos, expected_amount);
        assert_eq!(
            envelope
                .credit_balance_projection()
                .unwrap()
                .unknown_exposure_delta,
            unknown
        );
        assert_eq!(
            envelope.credit_transaction().map(|row| row.amount_picos),
            expected_amount
                .filter(|amount| *amount > 0)
                .map(|amount| -amount)
        );
        if partial || cancelled {
            let cost = envelope.initial_cost_fact().unwrap();
            assert_eq!(cost.status(), RatingStatus::PartiallyRated);
            assert!(cost.calculated().is_none());
            assert_eq!(cost.known_subtotal().unwrap().amount_picos, amount);
        }
        if cancelled {
            assert_eq!(
                envelope.usage_fact().unwrap().finality(),
                UsageFinality::NonFinal
            );
        }
    }
}

#[test]
fn unresolved_rating_preserves_unknown_cost_instead_of_zero_or_previous_context() {
    for state in [
        RatingContextState::MissingBinding,
        RatingContextState::ResolutionFailed,
    ] {
        let mut input = parts(record());
        input.usage_fact = Some(usage(&input.request_record, UsageFinality::NonFinal));
        input.rating_context = Some(
            RatingContextSnapshot::try_new(
                1001,
                input
                    .request_record
                    .target()
                    .unwrap()
                    .channel_api
                    .as_ref()
                    .unwrap()
                    .identity(),
                None,
                None,
                None,
                state,
            )
            .unwrap(),
        );
        rebuild(&mut input);
        let envelope = EvidenceEnvelopeV16::try_new(input).unwrap();
        let fact = envelope.initial_cost_fact().unwrap();
        assert!(fact.calculated().is_none());
        assert!(fact.known_subtotal().is_none());
        assert!(envelope.credit_settlement().is_none());
        assert!(!fact.issues().is_empty());
    }
}

#[test]
fn cost_fact_tampering_or_missing_expected_fact_is_rejected() {
    let mut missing = metered_parts(false);
    missing.initial_cost_fact = None;
    assert_eq!(
        EvidenceEnvelopeV16::try_new(missing),
        Err(EvidenceEnvelopeValidationError::InitialCostFactInvalid)
    );
    let mut wrong = metered_parts(false);
    wrong.initial_cost_fact = free_parts().initial_cost_fact;
    assert_eq!(
        EvidenceEnvelopeV16::try_new(wrong),
        Err(EvidenceEnvelopeValidationError::InitialCostFactInvalid)
    );
    let mut wrong = metered_parts(false);
    wrong.initial_cost_fact = metered_parts(true).initial_cost_fact;
    assert_eq!(
        EvidenceEnvelopeV16::try_new(wrong),
        Err(EvidenceEnvelopeValidationError::InitialCostFactInvalid)
    );
}

#[test]
fn financial_context_must_match_entire_api_versions_and_exact_dispatch_wall_time() {
    for field in 0..3 {
        let mut input = metered_parts(false);
        input.billing_context = None;
        let original = input.rating_context.as_ref().unwrap();
        let mut identity: FrozenChannelApiIdentityInput =
            serde_json::from_value(serde_json::to_value(original.channel_api()).unwrap()).unwrap();
        let mut pricing_at = 1001;
        match field {
            0 => identity.provider_version_id = 12,
            1 => identity.model_version_id = 23,
            _ => pricing_at = 1002,
        }
        input.rating_context = Some(
            RatingContextSnapshot::try_new(
                pricing_at,
                FrozenChannelApiIdentity::try_from(identity).unwrap(),
                original.binding(),
                original.version().cloned(),
                None,
                RatingContextState::Resolved,
            )
            .unwrap(),
        );
        rebuild(&mut input);
        assert_eq!(
            EvidenceEnvelopeV16::try_new(input),
            Err(EvidenceEnvelopeValidationError::RatingContextInvalid)
        );
    }
}

#[test]
fn rating_only_current_graph_keeps_real_cost_without_fabricating_credit_admission() {
    let mut input = metered_parts(false);
    input.billing_context = None;
    rebuild(&mut input);
    let envelope = EvidenceEnvelopeV16::try_new(input).unwrap();
    let cost = envelope.initial_cost_fact().unwrap();
    assert_eq!(cost.billing_mode(), BillingMode::Metered);
    assert_eq!(cost.status(), RatingStatus::Rated);
    assert_eq!(cost.calculated().unwrap().amount_picos, 5);
    assert!(envelope.billing_context().is_none());
    assert!(envelope.rating_context().is_some());
    assert!(envelope.credit_settlement().is_none());
    assert!(envelope.credit_transaction().is_none());
    assert!(envelope.credit_balance_projection().is_none());
}

#[test]
fn terminal_credit_cannot_be_missing_or_cross_account_or_forged_delta() {
    for field in 0..5 {
        let mut input = metered_parts(false);
        match field {
            0 => input.terminal_credit = None,
            1 => {
                input
                    .terminal_credit
                    .as_mut()
                    .unwrap()
                    .settlement
                    .credit_account_id = 9
            }
            2 => {
                input
                    .terminal_credit
                    .as_mut()
                    .unwrap()
                    .settlement
                    .api_key_id = 4
            }
            3 => {
                input
                    .terminal_credit
                    .as_mut()
                    .unwrap()
                    .projection
                    .available_amount_delta_picos = 0
            }
            _ => input.terminal_credit.as_mut().unwrap().transaction = None,
        }
        assert_eq!(
            EvidenceEnvelopeV16::try_new(input),
            Err(EvidenceEnvelopeValidationError::CreditSettlementInvalid)
        );
    }
}

#[test]
fn usd_capture_revalidates_cost_detail_hash_pricing_fingerprint_amount_coverage_and_valuation() {
    let mut valid = metered_parts(false);
    valid.usd_initial_capture = Some(usd_capture(&valid));
    assert!(EvidenceEnvelopeV16::try_new(valid.clone()).is_ok());
    for (field, value) in [
        ("detail_sha256", serde_json::json!(vec![0; 32])),
        ("pricing_at", serde_json::json!(1002)),
        ("amount_picos", serde_json::json!(6)),
        ("coverage", serde_json::json!("PARTIAL")),
    ] {
        let mut input = valid.clone();
        let mut forged = serde_json::to_value(input.usd_initial_capture.as_ref().unwrap()).unwrap();
        forged["source"][field] = value;
        input.usd_initial_capture = Some(serde_json::from_value(forged).unwrap());
        assert_eq!(
            EvidenceEnvelopeV16::try_new(input),
            Err(EvidenceEnvelopeValidationError::UsdInitialCaptureInvalid)
        );
    }
    let mut forged = serde_json::to_value(valid.usd_initial_capture.as_ref().unwrap()).unwrap();
    forged["valuation"]["usd_amount_picos"] = serde_json::json!(6);
    valid.usd_initial_capture = Some(serde_json::from_value(forged).unwrap());
    assert!(EvidenceEnvelopeV16::try_new(valid).is_err());
}

#[test]
fn frozen_diagnostics_cannot_change_selected_api_or_provider_credential_identity() {
    for field in 0..3 {
        let mut input = free_parts();
        let mut events = selection_events(&input.request_record);
        let mut forged = serde_json::to_value(&events).unwrap();
        match field {
            0 => {
                forged[0]["detail"]["detail"]["identity"]["provider_version_id"] =
                    serde_json::json!(12)
            }
            1 => forged[1]["detail"]["detail"]["provider_key_id"] = serde_json::json!(6),
            _ => forged[0]["occurred_after_ms"] = serde_json::json!(11),
        }
        if field == 1 {
            forged[1]["summary"]["value"] =
                serde_json::json!("Selected Provider Key 6 using QUEUE from 1 eligible keys.");
        }
        events = serde_json::from_value(forged).unwrap();
        input.diagnostic_events = events;
        assert!(EvidenceEnvelopeV16::try_new(input).is_err());
    }
    let mut valid = free_parts();
    valid.diagnostic_events = selection_events(&valid.request_record);
    assert!(EvidenceEnvelopeV16::try_new(valid).is_ok());
}

#[test]
fn diagnostics_must_belong_to_the_envelope_request_and_contiguous_timeline() {
    for field in 0..2 {
        let mut input = free_parts();
        input.diagnostic_events = selection_events(&input.request_record);
        if field == 0 {
            input.diagnostic_events[0].set_request_id_for_test(
                RequestRecordId::parse("1694d077-cbf4-4b34-b58f-3377233a5f8f").unwrap(),
            );
        } else {
            input.diagnostic_events[0].set_sequence_for_test(2);
        }
        assert_eq!(
            EvidenceEnvelopeV16::try_new(input),
            Err(EvidenceEnvelopeValidationError::DiagnosticTimelineInvalid)
        );
    }
}

#[test]
fn artifact_manifest_set_requires_ownership_unique_kind_and_canonical_order() {
    let mut valid = free_parts();
    valid.artifact_initial_manifests = ArtifactKindV4::ALL
        .into_iter()
        .map(|kind| manifest(valid.request_record.request_id(), kind))
        .collect();
    assert!(EvidenceEnvelopeV16::try_new(valid.clone()).is_ok());
    for field in 0..4 {
        let mut input = valid.clone();
        match field {
            0 => input
                .artifact_initial_manifests
                .push(input.artifact_initial_manifests[0].clone()),
            1 => input.artifact_initial_manifests[1] = input.artifact_initial_manifests[0].clone(),
            2 => input.artifact_initial_manifests.reverse(),
            _ => {
                input.artifact_initial_manifests[0] = manifest(
                    &RequestRecordId::parse("1694d077-cbf4-4b34-b58f-3377233a5f8f").unwrap(),
                    ArtifactKindV4::DownstreamRequest,
                )
            }
        }
        assert_eq!(
            EvidenceEnvelopeV16::try_new(input),
            Err(EvidenceEnvelopeValidationError::ArtifactInitialManifestInvalid)
        );
    }
}

#[test]
fn canonical_stream_counter_matches_bytes_hash_and_closed_current_payload_trait() {
    let mut input = metered_parts(false);
    input.usd_initial_capture = Some(usd_capture(&input));
    input.diagnostic_events = selection_events(&input.request_record);
    let envelope = EvidenceEnvelopeV16::try_new(input).unwrap();
    let bytes = envelope.canonical_bytes();
    assert_eq!(envelope.canonical_size_bytes(), bytes.len());
    assert_eq!(
        envelope.content_sha256(),
        format!("{:x}", Sha256::digest(&bytes))
    );
    let current: &dyn EvidenceEnvelopePayload = &envelope;
    assert_eq!(current.schema_version(), 16);
    assert_eq!(current.request_id(), envelope.request_id());
    assert_eq!(current.diagnostic_timeline().schema_version(), 3);
    let mut copied = vec![];
    current.write_canonical(&mut copied).unwrap();
    assert_eq!(copied, bytes);
    let json = String::from_utf8(bytes).unwrap();
    for forbidden in [
        "source_id",
        "source_version_id",
        "reported_cost_evidence",
        "profile_type",
        "sensitive",
        "_sealed",
    ] {
        assert!(!json.contains(forbidden));
    }
}

#[test]
fn sealed_envelope_does_not_follow_mutation_of_original_input_or_drafts() {
    let mut input = metered_parts(false);
    let envelope = EvidenceEnvelopeV16::try_new(input.clone()).unwrap();
    let hash = envelope.content_sha256().to_string();
    input
        .terminal_credit
        .as_mut()
        .unwrap()
        .projection
        .available_amount_delta_picos = 100;
    input.rating_context = None;
    assert_eq!(
        envelope
            .credit_balance_projection()
            .unwrap()
            .available_amount_delta_picos,
        -5
    );
    assert!(envelope.rating_context().is_some());
    assert_eq!(envelope.content_sha256(), hash);
}

#[test]
fn every_declared_channel_api_can_produce_source_free_current_evidence() {
    for channel_type in ChannelType::ALL {
        for api in channel_type.definition().apis {
            let mut input = super::super::record::tests::input();
            input.operation = api.operation;
            input.target.as_mut().unwrap().model.model_kind = match api.operation {
                RequestOperation::Embedding => ModelKind::Embedding,
                RequestOperation::Rerank => ModelKind::Rerank,
                _ => ModelKind::Chat,
            };
            let identity = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
                provider_id: 1,
                provider_version_id: 11,
                model_id: 2,
                model_version_id: 22,
                api: ChannelApiIdentity {
                    channel_type,
                    api_id: api.id,
                },
                request_contract: api.request_contract,
                rules_version: CHANNEL_RULES_VERSION,
            })
            .unwrap();
            let credential = ProviderCredentialSummary {
                id: 5,
                provider_id: 1,
                credential_form: channel_type.definition().credential_form,
                description: None,
                key_prefix: "masked".into(),
                key_last4: "1234".into(),
                is_enabled: true,
                created_at: 0,
                updated_at: 0,
            };
            let patch = if api.operation == RequestOperation::Generation {
                Some(
                    FrozenRequestPatchSnapshot::capture(
                        identity,
                        &evaluate_request_patch_variants_for_channel(
                            &[],
                            1,
                            channel_type,
                            api.request_contract,
                            Some(2),
                            None,
                        ),
                    )
                    .unwrap(),
                )
            } else {
                None
            };
            input.target.as_mut().unwrap().channel_api = Some(
                SelectedChannelApiSnapshot::current_for_test(
                    identity,
                    input.downstream_protocol,
                    Some(&credential),
                    patch,
                )
                .unwrap(),
            );
            let record = RequestRecord::try_new(input).unwrap();
            let mut evidence = parts(record);
            evidence.usage_fact = Some(usage(&evidence.request_record, UsageFinality::Final));
            if api.operation != RequestOperation::CountTokens {
                evidence.billing_context = Some(
                    BillingContextSnapshot::try_new(1001, BillingMode::Free, None, None, None)
                        .unwrap(),
                );
            }
            rebuild(&mut evidence);
            let envelope = EvidenceEnvelopeV16::try_new(evidence).unwrap();
            assert_eq!(
                envelope
                    .request_record()
                    .target()
                    .unwrap()
                    .channel_api
                    .as_ref()
                    .unwrap()
                    .identity(),
                identity
            );
            if api.operation == RequestOperation::CountTokens {
                assert_eq!(
                    envelope.usage_fact().unwrap().billability(),
                    UsageBillability::NotBillable
                );
                assert_eq!(
                    envelope.initial_cost_fact().unwrap().non_billable_reason(),
                    Some(CostNonBillableReason::CountTokens)
                );
                assert!(envelope.credit_settlement().is_none());
            }
        }
    }
}

#[test]
fn complete_metered_v16_has_an_independent_canonical_golden() {
    let mut input = metered_parts(false);
    input.usd_initial_capture = Some(usd_capture(&input));
    input.diagnostic_events = selection_events(&input.request_record);
    input.artifact_initial_manifests = ArtifactKindV4::ALL
        .into_iter()
        .map(|kind| manifest(input.request_record.request_id(), kind))
        .collect();
    let envelope = EvidenceEnvelopeV16::try_new(input).unwrap();
    let golden = include_str!("fixtures/channel_metered_v16.json").trim_end();
    assert_eq!(
        std::str::from_utf8(&envelope.canonical_bytes()).unwrap(),
        golden
    );
    assert_eq!(envelope.canonical_size_bytes(), golden.len());
    assert_eq!(
        envelope.content_sha256(),
        "4d70b5cc12e7f17f1cb3e3033d4dfd548af1a9f01d4f69468ac908a7a52991ac"
    );
    assert_eq!(
        envelope
            .initial_cost_fact()
            .unwrap()
            .input_fingerprint()
            .as_hex(),
        "9c2372ea429b9d022af3cab4033d21f12ea32b7ebd76f05ce942a73d11badc47"
    );
    assert_eq!(
        envelope.diagnostic_timeline().digest().to_hex(),
        "e2e07e2c29d87918f48e8dd12599012055e23b338def549101a340b331c72806"
    );
}

#[test]
fn billing_credit_key_must_match_the_frozen_downstream_api_key() {
    let mut input = metered_parts(false);
    let billing = input.billing_context.as_ref().unwrap();
    let mut credit = billing.credit().unwrap().clone();
    credit.facts.api_key_id = 4;
    input.billing_context = Some(
        BillingContextSnapshot::try_new(
            1001,
            BillingMode::Metered,
            billing.rating_context().cloned(),
            billing.fx().cloned(),
            Some(credit),
        )
        .unwrap(),
    );
    assert_eq!(
        EvidenceEnvelopeV16::try_new(input),
        Err(EvidenceEnvelopeValidationError::BillingContextInvalid)
    );
}

#[test]
fn usage_fact_with_another_wire_applicability_is_rejected() {
    let mut input = free_parts();
    input.usage_fact = Some(
        UsageFact::freeze(
            UsageObservation::dispatched(UsageProducerProfile::AnthropicGeneration),
            UsageFinality::Final,
        )
        .unwrap()
        .fact,
    );
    rebuild(&mut input);
    assert_eq!(
        EvidenceEnvelopeV16::try_new(input),
        Err(EvidenceEnvelopeValidationError::UsageFactInvalid)
    );
}

#[test]
fn logical_model_snapshot_is_current_immutable_and_does_not_read_live_names() {
    let mut facts = super::super::record::tests::input();
    facts.logical_model =
        Some(LogicalModelSnapshot::try_new(8, 88, "public-at-dispatch".into(), 1).unwrap());
    facts.requested_model_name = Some("public-at-dispatch".into());
    facts.base_requested_model_name = Some("public-at-dispatch".into());
    let mut input = free_parts();
    input.request_record = RequestRecord::try_new(facts).unwrap();
    rebuild(&mut input);
    let envelope = EvidenceEnvelopeV16::try_new(input).unwrap();
    assert_eq!(
        envelope
            .request_record()
            .logical_model()
            .unwrap()
            .version_id,
        88
    );
    assert_eq!(
        envelope.request_record().requested_model_namespace(),
        RequestedModelNamespace::Logical
    );
    assert!(
        String::from_utf8(envelope.canonical_bytes())
            .unwrap()
            .contains("public-at-dispatch")
    );
}

#[test]
fn cancelled_and_indeterminate_dispatch_keep_non_final_usage_and_distinct_cost_fingerprints() {
    let success = EvidenceEnvelopeV16::try_new(metered_parts(false)).unwrap();
    for cancel in [true, false] {
        let mut facts = super::super::record::tests::input();
        facts.upstream_outcome = UpstreamOutcome::Indeterminate;
        let error = ErrorFacts::try_new(
            if cancel {
                ProxyErrorCode::ClientCancelledError
            } else {
                ProxyErrorCode::ServerError
            },
            if cancel { 499 } else { 502 },
            None,
            None,
            "terminal failure",
        )
        .unwrap();
        facts.outcome = if cancel {
            TerminalOutcome::cancelled(
                ExecutionStage::UpstreamResponse,
                ResponseVisibility::HeadersCommitted,
                error,
            )
            .unwrap()
        } else {
            TerminalOutcome::error(
                ExecutionStage::UpstreamResponse,
                ResponseVisibility::HeadersCommitted,
                error,
            )
            .unwrap()
        };
        let mut input = metered_parts(false);
        input.request_record = RequestRecord::try_new(facts).unwrap();
        input.usage_fact = Some(usage(&input.request_record, UsageFinality::NonFinal));
        rebuild(&mut input);
        let envelope = EvidenceEnvelopeV16::try_new(input).unwrap();
        assert_eq!(
            envelope.usage_fact().unwrap().finality(),
            UsageFinality::NonFinal
        );
        assert_ne!(
            envelope.initial_cost_fact().unwrap().input_fingerprint(),
            success.initial_cost_fact().unwrap().input_fingerprint()
        );
    }
}

#[test]
fn absent_frozen_patch_variant_cannot_be_invented_by_layer_or_rule_diagnostics() {
    let mut input = free_parts();
    let mut collector = DiagnosticCollectorV5::new(input.request_record.request_id().clone());
    collector
        .try_record(
            ExecutionStage::Patch,
            1,
            DiagnosticDetailV5::PatchRuleApplied(PatchRuleAppliedDetailV2 {
                variant_id: 10,
                version_id: 101,
                rule_ordinal: 1,
                origin: PatchVariantOriginV2::ProviderBase,
                placement: crate::enums::RequestPatchPlacement::Body,
                target: DiagnosticTextV1::new("/temperature"),
                action: crate::enums::RequestPatchOperation::Set,
                application_order: 1,
            }),
        )
        .unwrap();
    input.diagnostic_events = collector.into_events();
    assert_eq!(
        EvidenceEnvelopeV16::try_new(input),
        Err(EvidenceEnvelopeValidationError::DiagnosticIdentityInvalid)
    );
}

#[test]
fn canonical_writer_failure_propagates_without_mutating_the_sealed_payload() {
    struct Failing;
    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("test sink failed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let envelope = EvidenceEnvelopeV16::try_new(free_parts()).unwrap();
    let hash = envelope.content_sha256().to_string();
    assert_eq!(
        envelope.write_canonical(&mut Failing),
        Err(EvidenceEnvelopeValidationError::CanonicalEncodingFailed)
    );
    assert_eq!(envelope.content_sha256(), hash);
}

#[test]
fn patch_evaluation_projection_must_match_the_frozen_configured_layer_plan() {
    for count in [0, 1] {
        let mut input = free_parts();
        let mut collector = DiagnosticCollectorV5::new(input.request_record.request_id().clone());
        collector
            .try_record(
                ExecutionStage::Patch,
                1,
                DiagnosticDetailV5::PatchEvaluated(PatchEvaluatedDetailV2 {
                    provider_id: 1,
                    request_contract: crate::channel::ApiRequestContractId::Responses,
                    applicability: crate::request_patch::RequestPatchApplicability::Applicable,
                    model_id: Some(2),
                    suffix: None,
                    executable: true,
                    relevant_layer_count: count,
                    applied_count: 0,
                    overridden_count: 0,
                    conflict_count: 0,
                    failure: None,
                }),
            )
            .unwrap();
        input.diagnostic_events = collector.into_events();
        let result = EvidenceEnvelopeV16::try_new(input);
        if count == 0 {
            assert!(result.is_ok());
        } else {
            assert_eq!(
                result,
                Err(EvidenceEnvelopeValidationError::DiagnosticIdentityInvalid)
            );
        }
    }
}

#[test]
fn configured_four_layer_patch_diagnostics_are_admitted_only_with_frozen_versions() {
    use crate::{
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
    };
    let mut facts = super::super::record::tests::input();
    let identity = facts
        .target
        .as_ref()
        .unwrap()
        .channel_api
        .as_ref()
        .unwrap()
        .identity();
    let variants: Vec<_> = [
        (10, None, None, "/temperature", "0.5"),
        (20, Some(2), None, "/top_p", "0.8"),
        (30, None, Some("precise"), "/max_output_tokens", "5"),
        (40, Some(2), Some("precise"), "/store", "false"),
    ]
    .into_iter()
    .map(
        |(id, model_id, suffix, target, value)| CatalogRequestPatchVariant {
            id,
            version_id: id + 1,
            provider_id: 1,
            request_contract: identity.request_contract(),
            model_id,
            suffix: suffix.map(str::to_owned),
            enabled: true,
            expose_in_models: true,
            rules: vec![CatalogRequestPatchRule {
                variant_id: id,
                version_id: id + 1,
                ordinal: 1,
                placement: RequestPatchPlacement::Body,
                target: target.into(),
                operation: RequestPatchOperation::Set,
                value_json: Some(value.into()),
                description: None,
                created_at: 1,
                updated_at: 1,
            }],
        },
    )
    .collect();
    let evaluation = evaluate_request_patch_variants_for_channel(
        &variants,
        1,
        ChannelType::Openai,
        identity.request_contract(),
        Some(2),
        Some("precise"),
    );
    assert!(evaluation.executable);
    let credential = ProviderCredentialSummary {
        id: 5,
        provider_id: 1,
        credential_form: crate::channel::ChannelCredentialForm::ApiKey,
        description: None,
        key_prefix: "masked".into(),
        key_last4: "1234".into(),
        is_enabled: true,
        created_at: 0,
        updated_at: 0,
    };
    facts.target.as_mut().unwrap().channel_api = Some(
        SelectedChannelApiSnapshot::current_for_test(
            identity,
            facts.downstream_protocol,
            Some(&credential),
            Some(FrozenRequestPatchSnapshot::capture(identity, &evaluation).unwrap()),
        )
        .unwrap(),
    );
    facts.resolved_patch_suffix = Some("precise".into());
    facts.requested_model_name = Some("provider/model-precise".into());
    let record = RequestRecord::try_new(facts).unwrap();
    let mut collector = DiagnosticCollectorV5::new(record.request_id().clone());
    for (index, (id, origin)) in [
        (10, PatchVariantOriginV2::ProviderBase),
        (20, PatchVariantOriginV2::ModelBase),
        (30, PatchVariantOriginV2::ProviderSuffix),
        (40, PatchVariantOriginV2::ModelSuffix),
    ]
    .into_iter()
    .enumerate()
    {
        collector
            .try_record(
                ExecutionStage::Patch,
                1,
                DiagnosticDetailV5::PatchLayer(PatchLayerDetailV2 {
                    applicability: crate::request_patch::RequestPatchApplicability::Applicable,
                    variant_id: id,
                    version_id: id + 1,
                    origin,
                    status: PatchLayerStatusV1::Effective,
                    rule_count: 1,
                    enabled: true,
                    tombstone: false,
                }),
            )
            .unwrap();
        collector
            .try_record(
                ExecutionStage::Patch,
                1,
                DiagnosticDetailV5::PatchRuleApplied(PatchRuleAppliedDetailV2 {
                    variant_id: id,
                    version_id: id + 1,
                    rule_ordinal: 1,
                    origin,
                    placement: RequestPatchPlacement::Body,
                    target: DiagnosticTextV1::new("body-path"),
                    action: RequestPatchOperation::Set,
                    application_order: index as u32 + 1,
                }),
            )
            .unwrap();
    }
    let mut input = free_parts();
    input.request_record = record;
    input.diagnostic_events = collector.into_events();
    rebuild(&mut input);
    assert!(EvidenceEnvelopeV16::try_new(input.clone()).is_ok());
    // Update the derived summary too: this must reach cross-fact validation,
    // rather than being rejected merely as a stale projection.
    let mut forged = serde_json::to_value(&input.diagnostic_events).unwrap();
    forged[1]["detail"]["detail"]["version_id"] = serde_json::json!(999);
    let summary = "Applied Request Patch rule 1 from Variant 10 Version 999 at order 1.";
    forged[1]["summary"]["value"] = serde_json::json!(summary);
    forged[1]["summary"]["original_bytes"] = serde_json::json!(summary.len());
    input.diagnostic_events = serde_json::from_value(forged).unwrap();
    assert_eq!(
        EvidenceEnvelopeV16::try_new(input),
        Err(EvidenceEnvelopeValidationError::DiagnosticIdentityInvalid)
    );
}

#[test]
fn no_legal_patch_failure_admits_only_the_contract_excluded_by_its_frozen_proof() {
    for (contract, valid) in [
        (crate::channel::ApiRequestContractId::Responses, true),
        (crate::channel::ApiRequestContractId::ChatCompletions, false),
    ] {
        let mut facts = failed_record().into_input_for_test();
        facts.downstream_protocol = DownstreamProtocol::Anthropic;
        facts.target = super::super::record::tests::input().target;
        facts.target.as_mut().unwrap().channel_api = None;
        let proof =
            FrozenGenerationPlanningFailure::try_from(FrozenGenerationPlanningFailureInput {
                policy: FrozenGenerationApiPolicy::capture(
                    1,
                    11,
                    ChannelType::Openai,
                    crate::channel::GenerationApiPolicy::initial(ChannelType::Openai),
                )
                .unwrap(),
                model_id: 2,
                model_version_id: 22,
                downstream_protocol: facts.downstream_protocol,
                candidates: vec![
                    GenerationCandidateEvidence {
                        api_id: ChannelApiId::ChatCompletions,
                        disposition: GenerationCandidateDisposition::Excluded {
                            reason: GenerationCandidateExclusion::SemanticRejected,
                        },
                    },
                    GenerationCandidateEvidence {
                        api_id: ChannelApiId::Responses,
                        disposition: GenerationCandidateDisposition::Excluded {
                            reason: GenerationCandidateExclusion::PatchContractMismatch,
                        },
                    },
                ],
            })
            .unwrap();
        let record = RequestRecord::try_new(facts).unwrap();
        let mut collector = DiagnosticCollectorV5::new(record.request_id().clone());
        collector
            .try_record(
                ExecutionStage::Capability,
                1,
                DiagnosticDetailV5::ChannelApiPlanningFailed(ChannelApiPlanningFailedDetailV3 {
                    provider_id: 1,
                    channel_type: ChannelType::Openai,
                    operation: RequestOperation::Generation,
                    downstream_protocol: DownstreamProtocol::Anthropic,
                    failure: ChannelApiPlanningFailureV2::NoLegalApi,
                    total_count: 2,
                    eligible_count: 0,
                    protocol_match_count: 0,
                    generation_planning_failure: Some(proof),
                }),
            )
            .unwrap();
        collector
            .try_record(
                ExecutionStage::Patch,
                1,
                DiagnosticDetailV5::PatchEvaluated(PatchEvaluatedDetailV2 {
                    provider_id: 1,
                    request_contract: contract,
                    applicability: crate::request_patch::RequestPatchApplicability::Applicable,
                    model_id: Some(2),
                    suffix: None,
                    executable: false,
                    relevant_layer_count: 1,
                    applied_count: 0,
                    overridden_count: 0,
                    conflict_count: 0,
                    failure: Some(PatchEvaluationFailureKindV2::InvalidConfiguration),
                }),
            )
            .unwrap();
        let mut input = parts(record);
        input.diagnostic_events = collector.into_events();
        let result = EvidenceEnvelopeV16::try_new(input);
        if valid {
            result.unwrap();
        } else {
            assert_eq!(
                result,
                Err(EvidenceEnvelopeValidationError::DiagnosticIdentityInvalid)
            );
        }
    }
}
