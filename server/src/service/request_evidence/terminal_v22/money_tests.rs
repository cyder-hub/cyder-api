use super::tests::{pricing, pricing_parameters, selected, start};
use super::*;
use crate::service::billing_context::accounting::{
    FrozenDispatchPricingV22, FrozenUserCreditAdmissionV22,
};
use cyder_domain::{
    cost::{accounting::AccountingMode, rate_card::CurrencyCode},
    enums::*,
    fx::{FxRatio, v2::*},
    request_evidence::*,
    usage::v2::UsageProducerProfileV2,
};
use cyder_transform::wire_usage::*;

fn facts(request_id: &str) -> RequestRecordInput {
    let start = start(request_id, false);
    RequestRecordInput {
        request_id: RequestRecordId::parse(request_id).unwrap(),
        client_request_id: start.client_request_id,
        api_key: ApiKeySnapshot {
            id: 50,
            credential_id: 52,
            name: "synthetic".into(),
            key_mask: "cyder****test".into(),
        },
        client_ip: start.client_ip,
        operation: start.operation,
        downstream_protocol: start.downstream_protocol,
        stream_mode: start.stream_mode,
        downstream_method: start.downstream_method,
        downstream_request_url: None,
        requested_model_name: Some("public".into()),
        base_requested_model_name: Some("public".into()),
        resolved_patch_suffix: None,
        logical_model: None,
        target: Some(TargetSnapshot {
            provider: ProviderSnapshot {
                id: 1,
                version_id: 2,
                provider_key: "synthetic".into(),
                name: "Synthetic".into(),
            },
            model: ModelSnapshot {
                id: 10,
                version_id: 11,
                name: "public".into(),
                real_model_name: "native".into(),
            },
            channel_api: Some(selected()),
        }),
        upstream: Some(UpstreamSnapshot {
            method: Some("POST".into()),
            request_url: None,
            http_status: Some(200),
        }),
        upstream_outcome: UpstreamOutcome::Succeeded,
        actual_response_mode: ActualResponseMode::NonStreaming,
        downstream_http_status: Some(200),
        outcome: TerminalOutcome::success(ResponseVisibility::BodyStarted),
        timing: RequestTiming::try_new(RequestTimingInput {
            received_at: 1000,
            total_duration_ms: 1,
            upstream_request_sent_at: Some(1001),
            upstream_request_sent_after_ms: Some(0),
            upstream_response_headers_after_ms: None,
            upstream_first_body_chunk_after_ms: None,
            first_response_body_after_ms: None,
            first_token_after_ms: None,
            max_upstream_response_idle_ms: None,
        })
        .unwrap(),
    }
}
fn capture(context: &FrozenDispatchPricingV22) -> NativeCaptureV22 {
    let mut wire = WireUsageObservation::dispatched(WireUsageProfile::OpenAiConversation);
    for meter in [
        WireMeter::TokenUncachedInput,
        WireMeter::TokenCacheRead,
        WireMeter::TokenOutput,
        WireMeter::ImageInputCount,
    ] {
        wire.observe_meter(meter, 0, WireEvidenceSource::ProviderReported)
            .unwrap();
    }
    let usage = super::super::usage_projection::project_request_usage_v22(
        Some(&wire),
        WireFinality::Final,
        &context
            .rating
            .components()
            .iter()
            .map(|c| c.identity.clone())
            .collect::<Vec<_>>(),
        vec![],
        true,
        true,
    )
    .unwrap();
    NativeCaptureV22 {
        downstream_url: Some(CapturedUrlV22::capture("/ai/chat/completions").unwrap()),
        upstream_url: Some(
            CapturedUrlV22::capture("https://synthetic.invalid/v1/chat/completions").unwrap(),
        ),
        patch: None,
        usage,
        producer_profile: Some(UsageProducerProfileV2::OpenAiConversation),
    }
}

#[test]
fn native_capture_uses_one_frozen_fx_for_exact_debit_and_keeps_wallet_fx_overflow_as_a_business_failure()
 {
    for (numerator, expected_debit, expected_status) in [
        (7, Some(-70), WalletSettlementStatusV22::Settled),
        (i64::MAX, None, WalletSettlementStatusV22::Unsettled),
    ] {
        let request_id = "00000000-0000-0000-0000-000000001950";
        let base = pricing(request_id);
        let mut owners = base.rating.components().to_vec();
        owners[0].profile.accounting_mode = AccountingMode::WalletAndCost;
        let fx = FxRateFactV2::try_new(
            500,
            FxFactCandidateV2::manual(FxRatio::try_new(numerator, 1).unwrap(), None).unwrap(),
            1001,
        )
        .unwrap();
        let context = FrozenDispatchPricingV22::try_new(
            request_id.into(),
            1001,
            owners,
            Some(FrozenUserCreditAdmissionV22 {
                user_id: 7,
                api_key_id: 50,
                currency: CurrencyCode::parse("CNY").unwrap(),
                revision: 3,
                available_amount_picos: 1000,
                verified_at: 1001,
            }),
            None,
            &[],
            fx,
        )
        .unwrap();
        let captured = capture(&context);
        let native = build_terminal_input_v22(
            900,
            1002,
            UserIdentity::try_new(7, "native_capture").unwrap(),
            facts(request_id),
            captured,
            Some(context.into()),
            vec![],
            None,
            None,
        )
        .unwrap();
        let metrics = crate::service::metrics::process::ProcessMetrics::new(true);
        metrics.record_terminal_v22(&native.terminal(), &[]);
        let exposition = metrics.encode_for_test();
        let usage_lines = exposition
            .lines()
            .filter(|line| line.starts_with("cyder_api_usage_facts_total{"))
            .collect::<Vec<_>>();
        assert_eq!(usage_lines.len(), 1);
        assert!(usage_lines[0].ends_with(" 1"));
        let amount_lines = exposition
            .lines()
            .filter(|line| line.starts_with("cyder_api_cost_amount_picos_total{"))
            .collect::<Vec<_>>();
        assert_eq!(amount_lines.len(), 1);
        assert!(amount_lines[0].contains("currency=\"USD\""));
        assert!(amount_lines[0].ends_with(" 10"));
        let data = &native.terminal().input().data;
        assert_eq!(data.pricing_amount_picos.unwrap().get(), 10);
        assert_eq!(data.cost_amount_picos.unwrap().get(), 10);
        assert_eq!(data.pricing_usd_amount_picos.unwrap().get(), 10);
        assert_eq!(data.cost_usd_amount_picos.unwrap().get(), 10);
        assert_eq!(data.wallet_currency_code, Some(MoneyCurrencyV22::Cny));
        assert_eq!(data.wallet_settlement_status, expected_status);
        assert_eq!(native.cost_debit_picos(), expected_debit);
        assert_eq!(native.unknown_exposure(), expected_debit.is_none());
        assert_eq!(data.billing_json.fx.len(), 1);
        assert_eq!(data.billing_json.fx[0].fx_rate_fact_id.get(), 500);
        assert!(
            data.billing_json.fx[0]
                .uses
                .contains(&FxUseV22::PrimaryToWallet)
        );
        if let Some(debit) = expected_debit {
            assert_eq!(data.wallet_amount_picos.get(), debit.checked_neg().unwrap());
            assert_eq!(data.wallet_usd_amount_picos.unwrap().get(), 10);
        } else {
            assert_eq!(data.wallet_amount_picos.get(), 0);
            assert!(data.billing_json.fx[0].issues.iter().any(|i| i.usage
                == FxUseV22::PrimaryToWallet
                && i.code == FxIssueCodeV22::Overflow));
        }
    }
}

#[test]
fn unrepresentable_request_usd_summary_is_an_invariant_failure_and_never_a_zero_terminal() {
    let request_id = "00000000-0000-0000-0000-000000001951";
    let base = pricing_parameters(request_id, "CNY", i64::MAX);
    let fx = FxRateFactV2::try_new(
        500,
        FxFactCandidateV2::manual(FxRatio::try_new(1, 7).unwrap(), None).unwrap(),
        1001,
    )
    .unwrap();
    let context = FrozenDispatchPricingV22::try_new(
        request_id.into(),
        1001,
        base.rating.components().to_vec(),
        None,
        None,
        &[],
        fx,
    )
    .unwrap();
    let captured = capture(&context);
    let error = build_terminal_input_v22(
        901,
        1002,
        UserIdentity::try_new(7, "native_capture").unwrap(),
        facts(request_id),
        captured,
        Some(context.into()),
        vec![],
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(error.category(), EvidenceErrorCategory::Invariant);
    assert!(matches!(
        error,
        NativeTerminalErrorV22::Pricing(
            cyder_domain::cost::rating::v22::PricingV22Error::UnrepresentableSummary
        )
    ));
}

#[tokio::test]
async fn writer_rejects_retained_pricing_memory_even_when_the_persisted_json_fits() {
    use crate::service::request_evidence::{
        EvidenceAdmissionResult, EvidenceGapReason, EvidenceWriter,
    };
    use cyder_domain::cost::rating::v22::{FrozenOwnerPricingV22, FrozenRequestPricingV22};
    let request_id = "00000000-0000-0000-0000-000000001952";
    let base = pricing(request_id);
    let captured = capture(&base);
    let small = build_terminal_input_v22(
        902,
        1002,
        UserIdentity::try_new(7, "native_capture").unwrap(),
        facts(request_id),
        captured,
        Some(base.into()),
        vec![],
        None,
        None,
    )
    .unwrap();
    let pricing = small.pricing().unwrap();
    let mut draft = pricing.primary().draft().clone();
    draft.dispatch_issues = Vec::with_capacity(16_384);
    let retained = FrozenRequestPricingV22::try_new(
        pricing.pricing_at(),
        FrozenOwnerPricingV22::try_new(draft).unwrap(),
        None,
        pricing.wallet_currency(),
        pricing.fx(),
    )
    .unwrap();
    let large = NativeTerminalInputV22::new(
        small.terminal().clone(),
        small.usage().clone(),
        Some(Box::new(retained)),
        None,
        None,
    );
    large.verify_first_write().unwrap();
    assert_eq!(
        large.terminal().encode().unwrap(),
        small.terminal().encode().unwrap()
    );
    let budget = small.buffered_size_bytes().unwrap() + 4096;
    assert!(large.canonical_size_bytes() < budget);
    assert!(large.buffered_size_bytes().unwrap() > budget);
    let db =
        cyder_database::TestDatabase::new_sqlite_default("native-writer-retained-budget.sqlite")
            .await;
    let writer = EvidenceWriter::with_config(
        db.runtime(),
        crate::config::EvidenceWriterConfig {
            max_buffered_bytes: budget,
            ..Default::default()
        },
    );
    assert!(matches!(
        writer.admit_input(large).await,
        EvidenceAdmissionResult::Gap {
            reason: EvidenceGapReason::EnvelopeExceedsBufferBudget,
            ..
        }
    ));
    assert_eq!(writer.snapshot().buffered_bytes, 0);
    assert_eq!(writer.snapshot().enqueued, 0);
    assert_eq!(writer.snapshot().inserted, 0);
    assert!(writer.close_and_drain().await.completed);
    db.runtime().close_and_drain().await;
}
