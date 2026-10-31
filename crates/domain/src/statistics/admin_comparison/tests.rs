use super::*;
fn ratio(change: AdminMetricChange) -> ComparisonFraction {
    let AdminMetricChange::Relative(value) = change else {
        panic!("expected exact ratio")
    };
    value
}
#[test]
fn relative_zero_new_negative_and_maximum_values_stay_exact() {
    assert_eq!(
        relative_change(None, Some(1)),
        AdminMetricChange::Unavailable
    );
    assert_eq!(
        relative_change(Some(1), None),
        AdminMetricChange::Unavailable
    );
    assert_eq!(relative_change(Some(1), Some(0)), AdminMetricChange::New);
    assert_eq!(
        ratio(relative_change(Some(0), Some(0))),
        ComparisonFraction {
            change: SignedComparisonValue {
                negative: false,
                magnitude: 0
            },
            baseline: 1
        }
    );
    assert_eq!(
        ratio(relative_change(Some(0), Some(10))),
        ComparisonFraction {
            change: SignedComparisonValue {
                negative: true,
                magnitude: 10
            },
            baseline: 10
        }
    );
    assert_eq!(
        ratio(relative_change(Some(u128::MAX), Some(1)))
            .change
            .magnitude,
        u128::MAX - 1
    );
}
#[test]
fn success_rate_is_an_absolute_percent_difference_and_has_no_empty_sample_rate() {
    let counts = |success, error| OperationsRequestCounts {
        success,
        error,
        cancelled: 0,
    };
    let difference = success_rate_change(counts(95, 5), counts(90, 10))
        .unwrap()
        .unwrap();
    assert_eq!(
        difference.change,
        SignedComparisonValue {
            negative: false,
            magnitude: 500
        }
    );
    assert_eq!(difference.baseline, 10_000);
    assert_eq!(difference.change.magnitude * 100 / difference.baseline, 5);
    assert!(
        success_rate_change(counts(90, 10), counts(95, 5))
            .unwrap()
            .unwrap()
            .change
            .negative
    );
    assert_eq!(
        success_rate_change(Default::default(), counts(1, 0)).unwrap(),
        None
    );
    assert_eq!(
        success_rate_change(counts(u64::MAX, 0), counts(u64::MAX, 0))
            .unwrap()
            .unwrap()
            .change
            .magnitude,
        0
    );
    assert!(success_rate_change(counts(u64::MAX, 1), counts(1, 0)).is_err());
}
fn amount(p: i128, u: i128) -> CurrencyAmountV24 {
    CurrencyAmountV24 {
        original_picos: p,
        usd_picos: u,
    }
}
#[test]
fn same_currency_uses_original_including_positive_wallet_with_zero_usd() {
    let mut current = MoneyTotalsV24::default();
    let mut previous = MoneyTotalsV24::default();
    current.wallet.insert(MoneyCurrencyV22::Cny, amount(1, 0));
    previous.wallet.insert(MoneyCurrencyV22::Cny, amount(2, 0));
    let v = money_comparison(&current, &previous, OperationsMoneyMetric::WalletDebit).unwrap();
    assert_eq!(
        v.basis,
        AdminMoneyComparisonBasis::Original(MoneyCurrencyV22::Cny)
    );
    assert_eq!((v.current, v.previous), (1, 2));
    assert_eq!(
        ratio(v.change),
        ComparisonFraction {
            change: SignedComparisonValue {
                negative: true,
                magnitude: 1
            },
            baseline: 2
        }
    );
    let v = money_comparison(
        &MoneyTotalsV24::default(),
        &previous,
        OperationsMoneyMetric::WalletDebit,
    )
    .unwrap();
    assert_eq!(
        v.basis,
        AdminMoneyComparisonBasis::Original(MoneyCurrencyV22::Cny)
    );
    assert_eq!((v.current, v.previous), (0, 2));
}
#[test]
fn mixed_currencies_use_saved_usd_and_each_money_view_selects_its_own_set() {
    let mut current = MoneyTotalsV24::default();
    let mut previous = MoneyTotalsV24::default();
    current.pricing.insert(MoneyCurrencyV22::Usd, amount(5, 5));
    current.pricing.insert(MoneyCurrencyV22::Cny, amount(14, 2));
    previous.pricing.insert(MoneyCurrencyV22::Cny, amount(7, 1));
    current.cost.insert(MoneyCurrencyV22::Cny, amount(14, 2));
    previous.cost.insert(MoneyCurrencyV22::Cny, amount(7, 1));
    let v = money_comparison(&current, &previous, OperationsMoneyMetric::Valuation).unwrap();
    assert_eq!(v.basis, AdminMoneyComparisonBasis::Usd);
    assert_eq!((v.current, v.previous), (7, 1));
    let v = money_comparison(&current, &previous, OperationsMoneyMetric::Cost).unwrap();
    assert_eq!(
        v.basis,
        AdminMoneyComparisonBasis::Original(MoneyCurrencyV22::Cny)
    );
    assert_eq!((v.current, v.previous), (14, 7));
    assert_eq!(
        money_comparison(&current, &previous, OperationsMoneyMetric::WalletDebit)
            .unwrap()
            .current,
        0
    );
    assert!(current.wallet.is_empty());
}
#[test]
fn wide_usd_comparison_does_not_add_different_original_units_and_rejects_negative_inputs() {
    let mut current = MoneyTotalsV24::default();
    current
        .pricing
        .insert(MoneyCurrencyV22::Usd, amount(i128::MAX, i128::MAX));
    current
        .pricing
        .insert(MoneyCurrencyV22::Cny, amount(i128::MAX, i128::MAX));
    let v = money_comparison(
        &current,
        &Default::default(),
        OperationsMoneyMetric::Valuation,
    )
    .unwrap();
    assert_eq!(v.current, 2 * (i128::MAX as u128));
    assert_eq!(v.change, AdminMetricChange::New);
    current
        .pricing
        .get_mut(&MoneyCurrencyV22::Cny)
        .unwrap()
        .original_picos = -1;
    assert_eq!(
        money_comparison(
            &current,
            &Default::default(),
            OperationsMoneyMetric::Valuation
        ),
        Err(StatisticsArithmeticError::NegativeValue)
    );
}
