//! Logical workload v1. Keep the seed and distribution stable through task 32.
use cyder_database::TestDatabase;
use cyder_database::request_record::{parse_error_record_fixture, success_record_fixture};
use cyder_domain::{
    cost::{
        rate_card::{
            CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1,
            ValidatedPricingPayloadV1,
        },
        rating::{
            OPENROUTER_REPORTED_COST_JSON_PATH, RateCardBindingSnapshot, RateCardVersionSnapshot,
            RatingContextSnapshot, RatingContextState, ReportedCostEvidence, ReportedCostProfile,
            ReportedCostState, ReportedUsdAmount,
        },
    },
    credit::AccountCurrency,
    enums::{BillingMode, CreditAccountStatus, FxRateDerivation, FxRateProvider, ModelKind},
    fx::FxRatio,
    request_evidence::{
        BILLING_CONTEXT_SCHEMA_VERSION, BillingContextSnapshot, BillingCreditFacts,
        BillingCreditRevision, BillingCreditSnapshot, BillingFxSnapshot, build_initial_cost_fact,
    },
};
use cyder_domain::{
    enums::{
        ActualResponseMode, ExecutionStage, ProxyErrorCode, RequestStreamMode, ResponseVisibility,
        UpstreamOutcome,
    },
    request_evidence::{
        DiagnosticCollectorV3, DiagnosticDetailV3, DiagnosticScopeV3, ErrorFacts,
        EvidenceEnvelopeV12, LogicalModelSnapshot, TerminalOutcome, TransformOutcomeKind,
        TransformSegmentSummaryDetailV3, TransformSegmentV3,
    },
    usage::{
        UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
        UsageProducerProfile,
    },
};

pub const SEED: u64 = 0x0099_2026_0907;
pub const BASE_TIME: i64 = 1_700_000_000_000;
/// Pre-1.0 capacity evidence deliberately stays small enough to rerun on a
/// development workstation. Task 32 compares the new schema with these exact
/// cardinalities; million-row behavior remains a query-shape/design review.
#[allow(dead_code)]
pub const SCALES: [u64; 3] = [1_000, 5_000, 10_000];
#[allow(dead_code)]
pub const PIPELINE_SCALES: [u64; 3] = [20, 50, 100];
pub const FULL_DIAGNOSTIC_SAMPLE_INTERVAL: u64 = 1_000;

pub async fn prepare(database: &TestDatabase) {
    database.seed_terminal_evidence_identity_fixture().await;
    let blob32 = match database.runtime().backend() {
        cyder_database::runtime::DatabaseBackendKind::Postgres => "decode(repeat('11', 32), 'hex')",
        cyder_database::runtime::DatabaseBackendKind::Sqlite => {
            "X'1111111111111111111111111111111111111111111111111111111111111111'"
        }
    };
    database
        .execute_unbounded_fixture_batch(format!(
            "BEGIN;
             INSERT INTO rate_card (
                id, name_key, name, description, model_kind, currency_code,
                archived_at, revision, created_at, updated_at
             ) VALUES (701, 'r99-rate', 'R99 rate', NULL, 'CHAT', 'USD', NULL, 0, 100, 100);
             INSERT INTO rate_card_version (
                id, rate_card_id, version_no, effective_from, pricing_schema_version,
                pricing_payload, payload_hash, cancelled_at, cancellation_reason, created_at
             ) VALUES (702, 701, 1, {BASE_TIME}, 1, '{{}}', {blob32}, NULL, NULL, 100);
             INSERT INTO credit_account (
                id, api_key_id, currency_code, status, revision, created_at, updated_at, closed_at
             ) VALUES (901, 101, 'CNY', 'OPEN', 0, 100, 100, NULL);
             INSERT INTO credit_transaction (
                id, credit_account_id, kind, amount_picos, manager_operation_id,
                request_record_id, replenishment_cycle_id, created_at
             ) VALUES (902, 901, 'OPENING_GRANT', 1000000000000, NULL, NULL, NULL, 100);
             INSERT INTO credit_balance_projection (
                credit_account_id, revision, available_amount_picos,
                consumed_amount_picos, unknown_exposure_count, updated_at
             ) VALUES (901, 1, 1000000000000, 0, 0, 100);
             INSERT INTO fx_rate_observation (
                id, kind, provider, provider_date, published_at, observed_at,
                server_local_date, idempotency_sha256, raw_sha256, manual_reason
             ) VALUES (
                911, 'AUTOMATIC', 'ECB', '2023-11-14', {BASE_TIME}, {BASE_TIME},
                '2023-11-14', {blob32}, {blob32}, NULL
             );
             INSERT INTO fx_rate_fact (
                id, observation_id, ordinal, base_currency, quote_currency,
                rate_numerator, rate_denominator, derivation,
                parent_fact_id_a, parent_fact_id_b, effective_at
             ) VALUES (912, 911, 0, 'USD', 'CNY', 7, 1, 'DIRECT', NULL, NULL, {BASE_TIME});
             COMMIT;"
        ))
        .await;
}

pub fn envelope(ordinal: u64) -> EvidenceEnvelopeV12 {
    // A fixed permutation selects each of ten cases once per ten requests.
    let case = (ordinal * 7 + SEED) % 10;
    let request_id = format!("00990000-0000-4000-8000-{ordinal:012x}");
    let received_at = BASE_TIME + i64::try_from(ordinal).unwrap() * 10;
    let mut record = if case == 0 {
        parse_error_record_fixture(&request_id, received_at)
    } else {
        success_record_fixture(&request_id, received_at)
    };
    if case == 1 {
        record.stream_mode = RequestStreamMode::Streaming;
        record.actual_response_mode = ActualResponseMode::Streaming;
        record.upstream_outcome = UpstreamOutcome::Indeterminate;
        record.downstream_http_status = Some(499);
        record.outcome = TerminalOutcome::cancelled(
            ExecutionStage::DownstreamSend,
            ResponseVisibility::BodyStarted,
            ErrorFacts::try_new(
                ProxyErrorCode::ClientCancelledError,
                499,
                None,
                None,
                "r99 synthetic stream cancelled",
            )
            .unwrap(),
        )
        .unwrap();
    }
    if case == 2 || case == 3 {
        record.logical_model =
            Some(LogicalModelSnapshot::try_new(601, 602, "public-model".to_string(), 7).unwrap());
    }
    if case == 4 || case == 5 {
        record.resolved_patch_suffix = Some("fast".to_string());
        record.requested_model_name = Some("gateway-model:fast".to_string());
    }
    if case == 0 {
        return EvidenceEnvelopeV12::try_new(record.request_id.clone(), record, vec![], vec![])
            .unwrap();
    }
    let mut usage = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    usage
        .observe_meter(
            UsageMeter::TokenUncachedInput,
            100 + i64::try_from(ordinal % 100).unwrap(),
            UsageEvidenceSource::ProviderReported,
        )
        .unwrap();
    if case >= 3 {
        usage
            .observe_meter(
                UsageMeter::TokenOutput,
                20 + i64::try_from(ordinal % 20).unwrap(),
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();
    }
    let finality = if case == 1 {
        UsageFinality::NonFinal
    } else {
        UsageFinality::Final
    };
    let usage = UsageFact::freeze(usage, finality).unwrap().fact;
    let pricing_at = received_at + 10;
    let currency = CurrencyCode::parse("USD").unwrap();
    let rate_version = RateCardVersionSnapshot::try_new(
        701,
        702,
        1,
        ModelKind::Chat,
        currency.clone(),
        BASE_TIME,
        ValidatedPricingPayloadV1::try_new(
            ModelKind::Chat,
            PricingPayloadV1 {
                standard: Some(PriceProfileV1 {
                    base: PriceBandV1 {
                        min_total_input_tokens: 0,
                        items: [UsageMeter::TokenUncachedInput, UsageMeter::TokenOutput]
                            .into_iter()
                            .map(|meter| PriceItemV1 {
                                meter,
                                amount_picos: 11,
                                pricing_quantity: 1,
                                charge_trigger: None,
                            })
                            .collect(),
                    },
                    tiers: vec![],
                }),
                scheduled: None,
            },
        )
        .unwrap(),
    )
    .unwrap();
    let rating = RatingContextSnapshot::try_new(
        pricing_at,
        201,
        301,
        401,
        Some(RateCardBindingSnapshot::try_new(301, 0, 701).unwrap()),
        Some(rate_version),
        None,
        RatingContextState::Resolved,
    )
    .unwrap();
    let billing = BillingContextSnapshot {
        schema_version: BILLING_CONTEXT_SCHEMA_VERSION,
        pricing_at,
        billing_mode: BillingMode::Metered,
        rating_context: Some(rating.clone()),
        fx: Some(BillingFxSnapshot {
            source_currency: currency,
            account_currency: CurrencyCode::parse("CNY").unwrap(),
            ratio: FxRatio::try_new(7, 1).unwrap(),
            fact_id: 912,
            observation_id: 911,
            derivation: Some(FxRateDerivation::Direct),
            readiness_anchor_only: false,
            provider: Some(FxRateProvider::Ecb),
            provider_date: Some("2023-11-14".to_string()),
            published_at: Some(BASE_TIME),
            fetched_at: BASE_TIME,
            effective_at: BASE_TIME,
            created_at: BASE_TIME,
        }),
        credit: Some(BillingCreditSnapshot {
            facts: BillingCreditFacts {
                account_id: 901,
                api_key_id: 101,
                currency: AccountCurrency::Cny,
                status: CreditAccountStatus::Open,
                revision: BillingCreditRevision {
                    projection: 1,
                    account: 0,
                },
                available_amount_picos: 1_000_000_000_000,
                consumed_amount_picos: 0,
                unknown_exposure_count: 0,
                updated_at: 100,
            },
            verified_at: pricing_at,
            in_flight_count: 1,
        }),
    };
    let cost =
        build_initial_cost_fact(&record, Some(&usage), Some(&billing), Some(&rating)).unwrap();
    let amount = ReportedUsdAmount::from_picos(123).unwrap();
    let reported = ReportedCostEvidence::try_new(
        ReportedCostProfile::OpenrouterUsageCostUsd,
        ReportedCostState::Reported,
        Some(amount),
        Some(amount.as_decimal_string()),
        Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
        None,
        None,
        record.timing.completed_at,
    )
    .unwrap();
    // A maximum-sized Transform diagnostic is expensive by design. Keep one
    // deterministic sample per 1,000 requests so every scale exercises both
    // segment projections without turning the controlled run into a stress test.
    let diagnostics = if ordinal % FULL_DIAGNOSTIC_SAMPLE_INTERVAL == 0 {
        let mut events =
            DiagnosticCollectorV3::full_contract_for_test(record.request_id.clone(), "r99.target")
                .into_events()
                .into_iter()
                .filter(|event| event.scope() == DiagnosticScopeV3::Transform)
                .collect::<Vec<_>>();
        for (index, event) in events.iter_mut().enumerate() {
            event.set_sequence_for_test(u16::try_from(index + 1).unwrap());
        }
        events
    } else {
        let mut collector = DiagnosticCollectorV3::new(record.request_id.clone());
        collector
            .record_transform_segment(
                ExecutionStage::Transform,
                1,
                TransformSegmentV3::Request,
                vec![DiagnosticDetailV3::TransformSegmentSummarized(
                    TransformSegmentSummaryDetailV3 {
                        segment: TransformSegmentV3::Request,
                        total_fact_count: 1,
                        internal_retained_count: 1,
                        internal_dropped_count: 0,
                        issue_group_retained_count: 0,
                        omitted_fatal_issue_fact_count: 0,
                        omitted_reject_issue_fact_count: 0,
                        omitted_major_loss_issue_fact_count: 0,
                        omitted_observation_degraded_issue_fact_count: 0,
                        omitted_minor_loss_issue_fact_count: 0,
                        passthrough_count: 0,
                        lossless_count: 1,
                        controlled_loss_minor_count: 0,
                        controlled_loss_major_count: 0,
                        explicit_reject_count: 0,
                        fatal_error_count: 0,
                        observation_degraded_count: 0,
                        highest_outcome: TransformOutcomeKind::Lossless,
                    },
                )],
            )
            .expect("capacity fixture Transform summary should validate");
        collector.into_events()
    };
    EvidenceEnvelopeV12::try_new_with_billing_evidence(
        record.request_id.clone(),
        record,
        Some(usage),
        Some(billing),
        Some(rating),
        cost,
        Some(reported),
        diagnostics,
        vec![],
    )
    .unwrap()
}
