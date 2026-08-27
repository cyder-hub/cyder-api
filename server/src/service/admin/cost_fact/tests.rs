use super::*;
use crate::domain::credit::AccountCurrency;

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
fn settlement_view_keeps_source_and_account_amounts_distinct() {
    let view = CreditSettlementView::from_persisted(
        PersistedCreditSettlement {
            id: 7,
            request_record_id: 8,
            cost_fact_id: 9,
            credit_account_id: 10,
            fx_rate_fact_id: 11,
            status: CreditSettlementStatus::PartiallySettled,
            source_currency: Some("USD".to_string()),
            source_amount_picos: Some(125),
            account_currency: AccountCurrency::Cny,
            converted_amount_picos: Some(900),
            credit_transaction_id: Some(12),
            unknown_exposure_delta: 1,
            failure_reason: None,
            created_at: 13,
        },
        14,
    );

    assert_eq!(view.api_key_id, 14);
    assert_eq!(view.source_currency.as_deref(), Some("USD"));
    assert_eq!(view.source_amount_picos, Some(125));
    assert_eq!(view.account_currency, "CNY");
    assert_eq!(view.converted_amount_picos, Some(900));
    assert_eq!(view.unknown_exposure_delta, 1);
}
