use super::*;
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
