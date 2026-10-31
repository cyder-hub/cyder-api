//! Exact comparisons over saved subtotals. No prices, current FX or daily normalization.
use super::{
    StatisticsArithmeticError,
    comparison::{ComparisonFraction, SignedComparisonValue},
    operations::{OperationsMoneyMetric, OperationsRequestCounts},
    v24::{CurrencyAmountV24, MoneyTotalsV24},
};
use crate::request_evidence::v22::MoneyCurrencyV22;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminMetricChange {
    Unavailable,
    New,
    Relative(ComparisonFraction),
}
pub fn relative_change(current: Option<u128>, previous: Option<u128>) -> AdminMetricChange {
    let (Some(current), Some(previous)) = (current, previous) else {
        return AdminMetricChange::Unavailable;
    };
    if previous == 0 && current > 0 {
        return AdminMetricChange::New;
    }
    AdminMetricChange::Relative(ComparisonFraction {
        change: SignedComparisonValue {
            negative: current < previous,
            magnitude: current.abs_diff(previous),
        },
        baseline: previous.max(1),
    })
}
/// A difference between success fractions; 90% to 95% is +5%, never +5.56%.
pub fn success_rate_change(
    current: OperationsRequestCounts,
    previous: OperationsRequestCounts,
) -> Result<Option<ComparisonFraction>, StatisticsArithmeticError> {
    let a = current
        .total()
        .map_err(|_| StatisticsArithmeticError::Overflow)?;
    let b = previous
        .total()
        .map_err(|_| StatisticsArithmeticError::Overflow)?;
    if a == 0 || b == 0 {
        return Ok(None);
    }
    let left = u128::from(current.success) * u128::from(b);
    let right = u128::from(previous.success) * u128::from(a);
    Ok(Some(ComparisonFraction {
        change: SignedComparisonValue {
            negative: left < right,
            magnitude: left.abs_diff(right),
        },
        baseline: u128::from(a) * u128::from(b),
    }))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminMoneyComparisonBasis {
    Original(MoneyCurrencyV22),
    Usd,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdminMoneyComparison {
    pub basis: AdminMoneyComparisonBasis,
    pub current: u128,
    pub previous: u128,
    pub change: AdminMetricChange,
}
pub fn money_comparison(
    current: &MoneyTotalsV24,
    previous: &MoneyTotalsV24,
    metric: OperationsMoneyMetric,
) -> Result<AdminMoneyComparison, StatisticsArithmeticError> {
    fn view(
        value: &MoneyTotalsV24,
        metric: OperationsMoneyMetric,
    ) -> &BTreeMap<MoneyCurrencyV22, CurrencyAmountV24> {
        match metric {
            OperationsMoneyMetric::Valuation => &value.pricing,
            OperationsMoneyMetric::Cost => &value.cost,
            OperationsMoneyMetric::WalletDebit => &value.wallet,
        }
    }
    money_maps_comparison(view(current, metric), view(previous, metric))
}
fn money_maps_comparison(
    current: &BTreeMap<MoneyCurrencyV22, CurrencyAmountV24>,
    previous: &BTreeMap<MoneyCurrencyV22, CurrencyAmountV24>,
) -> Result<AdminMoneyComparison, StatisticsArithmeticError> {
    let currencies = current
        .keys()
        .chain(previous.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    let basis = if currencies.len() == 1 {
        AdminMoneyComparisonBasis::Original(*currencies.first().unwrap())
    } else {
        AdminMoneyComparisonBasis::Usd
    };
    let value = |map: &BTreeMap<MoneyCurrencyV22, CurrencyAmountV24>| {
        if map
            .values()
            .any(|p| p.original_picos < 0 || p.usd_picos < 0)
        {
            return Err(StatisticsArithmeticError::NegativeValue);
        }
        match basis {
            AdminMoneyComparisonBasis::Original(currency) => {
                Ok(map.get(&currency).map_or(0, |p| p.original_picos as u128))
            }
            AdminMoneyComparisonBasis::Usd => map.values().try_fold(0_u128, |sum, p| {
                sum.checked_add(p.usd_picos as u128)
                    .ok_or(StatisticsArithmeticError::Overflow)
            }),
        }
    };
    let (current, previous) = (value(current)?, value(previous)?);
    Ok(AdminMoneyComparison {
        basis,
        current,
        previous,
        change: relative_change(Some(current), Some(previous)),
    })
}

#[cfg(test)]
mod tests;
