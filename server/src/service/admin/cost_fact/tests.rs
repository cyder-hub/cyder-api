use super::*;
use cyder_domain::cost::rate_card::CurrencyCode;
use cyder_domain::cost::rating::RatingFingerprint;
use cyder_domain::cost::{
    UsdCaptureSource, UsdCostCoverage, UsdCostFact, UsdFxSnapshot, UsdInitialCapture,
    UsdSourceCost, UsdValuation,
};
use cyder_domain::credit::AccountCurrency;

#[test]
fn decimal_ratio_is_exactly_formatted_without_float() {
    assert_eq!(decimal_ratio(1, 2), "0.5");
    assert_eq!(decimal_ratio(-1, 4), "-0.25");
    assert_eq!(decimal_ratio(2, 1), "2");
}

#[test]
fn missing_local_fact_is_explicitly_incomparable() {
    assert_eq!(
        compare_costs(None, None),
        CostComparison {
            state: CostComparisonState::Incomparable,
            difference_picos: None,
            difference_ratio: None,
            reason: Some(CostComparisonReason::LocalNotRated),
        }
    );
}

#[test]
fn settlement_view_projects_the_terminal_account_conversion_evidence() {
    let view = CreditSettlementView::from_persisted(PersistedCreditSettlement {
        request_record_id: 8,
        schema_version: 1,
        api_key_id: 14,
        credit_account_id: 10,
        fx_rate_fact_id: 11,
        status: CreditSettlementStatus::Settled,
        account_currency: AccountCurrency::Cny,
        converted_amount_picos: Some(900),
        failure_reason: None,
        created_at: 13,
    });

    assert_eq!(view.api_key_id, 14);
    assert_eq!(view.schema_version, 1);
    assert_eq!(view.account_currency, "CNY");
    assert_eq!(view.converted_amount_picos, Some(900));
}

#[test]
fn usd_view_keeps_amounts_and_ratios_as_exact_strings() {
    let source = UsdSourceCost::try_new(
        UsdCostCoverage::Complete,
        Some(CurrencyCode::parse("USD").unwrap()),
        Some(i64::MAX),
        1_000,
        RatingFingerprint::from_bytes([7; 32]),
        [9; 32],
    )
    .unwrap();
    let fx = UsdFxSnapshot::same_currency(1_000).unwrap();
    let valuation = UsdValuation::from_source(&source, Some(fx)).unwrap();
    let fact =
        UsdCostFact::try_new(42, source, valuation, UsdCaptureSource::Realtime, 1_001).unwrap();
    let view = UsdCostEvidenceView::from(cyder_database::request_record::RequestUsdEvidence {
        initial_payload: None,
        fact: Some(cyder_database::cost_usd::PersistedUsdCostFact {
            request_record_id: 42,
            fact,
        }),
    });
    let json = serde_json::to_value(view).unwrap();
    assert_eq!(json["status"], "AVAILABLE");
    assert_eq!(json["fact"]["usd_amount_picos"], i64::MAX.to_string());
    assert_eq!(json["fact"]["source"]["amount_picos"], i64::MAX.to_string());
    assert_eq!(json["fact"]["fx"]["ratio"]["numerator"], "1");
    assert_eq!(json["fact"]["fx"]["ratio"]["denominator"], "1");
    assert!(json["fact"]["usd_amount_picos"].is_string());
}

#[test]
fn usd_view_preserves_an_initial_unavailable_capture_separately() {
    let source = UsdSourceCost::try_new(
        UsdCostCoverage::Partial,
        Some(CurrencyCode::parse("CNY").unwrap()),
        Some(7),
        1_000,
        RatingFingerprint::from_bytes([7; 32]),
        [9; 32],
    )
    .unwrap();
    let valuation = UsdValuation::from_source(&source, None).unwrap();
    let capture = UsdInitialCapture::try_new(source, valuation).unwrap();
    let view = UsdCostEvidenceView::from(cyder_database::request_record::RequestUsdEvidence {
        initial_payload: Some(cyder_database::cost_usd::PersistedUsdInitialPayload {
            request_record_id: 42,
            payload: capture,
            created_at: 1_001,
        }),
        fact: None,
    });
    let json = serde_json::to_value(view).unwrap();
    assert_eq!(json["status"], "UNAVAILABLE");
    assert_eq!(json["fact"], serde_json::Value::Null);
    assert_eq!(json["initial"]["valuation"]["state"], "UNAVAILABLE");
    assert_eq!(json["initial"]["valuation"]["source_amount_picos"], "7");
}
