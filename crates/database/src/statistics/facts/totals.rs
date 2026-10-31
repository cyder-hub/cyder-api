//! Exact domain totals and comparisons. Never use floating or SQLite SUM.
use super::{FactCell, FactSnapshot, PersistenceError, integrity};
use cyder_domain::{
    enums::RequestRecordStatus,
    statistics::{operations::*, quality::OperationsQualityTotals, v22::StatisticsTotalsV22},
};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactTotals {
    pub paired: cyder_domain::statistics::v24::MoneyTotalsV24,
    pub totals: StatisticsTotalsV22,
    pub quality: OperationsQualityTotals,
    pub invalid_timing_count: u64,
    pub upstream_429_count: u64,
    pub upstream_availability_failure_count: u64,
}
impl FactTotals {
    pub fn empty(view: OperationsView) -> Self {
        Self {
            paired: Default::default(),
            totals: StatisticsTotalsV22::empty(view),
            quality: OperationsQualityTotals::default(),
            invalid_timing_count: 0,
            upstream_429_count: 0,
            upstream_availability_failure_count: 0,
        }
    }
    /// Merge disjoint periods/buckets. Model pages are never used as totals:
    /// COMPONENT parent participation overlaps across physical model groups.
    pub fn merge(&mut self, other: &Self) -> Result<(), PersistenceError> {
        let mut next = self.clone();
        next.paired.merge(&other.paired).map_err(integrity)?;
        next.totals.merge(&other.totals).map_err(integrity)?;
        next.quality.merge(&other.quality).map_err(integrity)?;
        for (target, value) in [
            (&mut next.invalid_timing_count, other.invalid_timing_count),
            (&mut next.upstream_429_count, other.upstream_429_count),
            (
                &mut next.upstream_availability_failure_count,
                other.upstream_availability_failure_count,
            ),
        ] {
            *target = target
                .checked_add(value)
                .ok_or_else(|| integrity("quality coverage count overflow"))?;
        }
        *self = next;
        Ok(())
    }
}

impl FactTotals {
    pub fn from_cell(
        cell: &FactCell,
        source: &FactSnapshot,
        selection: OperationsSelection,
    ) -> Self {
        let mut quality = cell.request.quality.clone();
        if source.request.dimensions().status != RequestRecordStatus::Success {
            quality = cyder_domain::statistics::quality::OperationsQualityTotals {
                requests: quality.requests,
                ..Default::default()
            };
        }
        FactTotals {
            paired: cell.money.paired.clone(),
            totals: StatisticsTotalsV22 {
                requests: cell.request.counts,
                owner_count: cell.usage.owner_count,
                tokens: cell.usage.tokens,
                usage: cell.usage.usage,
                quantities: cell.usage.quantities.clone(),
                valuation: cell.money.valuation.clone(),
                cost: cell.money.cost.clone(),
                wallet: cell.money.wallet.clone(),
                wallet_usd: cell.money.wallet_usd.clone(),
            },
            quality,
            invalid_timing_count: u64::from(
                selection.view == OperationsView::Request && source.invalid_timing,
            ),
            upstream_429_count: u64::from(
                cell.request.failure.is_some_and(|f| f.upstream_429_proven),
            ),
            upstream_availability_failure_count: u64::from(
                cell.request
                    .failure
                    .is_some_and(|f| f.upstream_availability_failure),
            ),
        }
    }
}

/// Missing ranks remain unknown and sort after known zero in both directions.
/// Exact integer ordering is stable across the two databases.
pub fn exact_order<T: Ord>(
    left: Option<&T>,
    right: Option<&T>,
    left_group: OperationsGroup,
    right_group: OperationsGroup,
    descending: bool,
) -> std::cmp::Ordering {
    let value = match (left, right) {
        (Some(a), Some(b)) => {
            if descending {
                b.cmp(a)
            } else {
                a.cmp(b)
            }
        }
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    };
    value.then_with(|| left_group.cmp(&right_group))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_folding_crosses_sql_integer_limits_and_rejects_overflow_atomically() {
        let mut a = FactTotals::empty(OperationsView::Request);
        a.totals.tokens.output.known_sum = i64::MAX as u128;
        a.totals.tokens.output.known_samples = 1;
        let b = a.clone();
        a.merge(&b).unwrap();
        assert_eq!(a.totals.tokens.output.known_sum, 2 * i64::MAX as u128);
        let mut a = FactTotals::empty(OperationsView::Request);
        a.totals.tokens.output.known_sum = u128::MAX;
        let before = a.clone();
        assert!(a.merge(&b).is_err());
        assert_eq!(a, before);
        let mut a = FactTotals::empty(OperationsView::Request);
        a.totals.requests.success = u64::MAX;
        let before = a.clone();
        let mut one = FactTotals::empty(OperationsView::Request);
        one.totals.requests.success = 1;
        assert!(a.merge(&one).is_err());
        assert_eq!(a, before);
    }
    #[test]
    fn exact_rank_keeps_unknown_zero_and_stable_ties_distinct() {
        use std::cmp::Ordering;
        let p = OperationsGroup::Physical(1);
        let q = OperationsGroup::Physical(2);
        for descending in [false, true] {
            assert_eq!(
                exact_order(Some(&0_u128), None, p, q, descending),
                Ordering::Less
            );
            assert_eq!(
                exact_order(Some(&u128::MAX), Some(&(u128::MAX - 1)), p, q, descending),
                if descending {
                    Ordering::Less
                } else {
                    Ordering::Greater
                }
            );
            assert_eq!(
                exact_order(Some(&u128::MAX), Some(&u128::MAX), p, q, descending),
                Ordering::Less
            );
        }
    }
}
