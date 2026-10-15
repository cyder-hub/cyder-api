//! Shared frozen-domain oracle; never reads materialized projection rows.
use cyder_database::source27_statistics::facts::FactSnapshot as OperationsProjectionSource;
use cyder_domain::{enums::RequestRecordStatus, statistics::operations::*};

pub fn empty_read(
    view: OperationsView,
) -> cyder_database::source27_statistics::StatisticsOperationsTotals {
    cyder_database::source27_statistics::StatisticsOperationsTotals {
        totals: OperationsTotals::empty(view),
        quality: Default::default(),
        wallet_usd: (view == OperationsView::Request).then(OperationsMoneyTotals::default),
        invalid_timing_count: 0,
        upstream_429_count: 0,
        upstream_availability_failure_count: 0,
    }
}

pub fn range_oracle(
    sources: &[OperationsProjectionSource],
    selected: OperationsSelection,
    range: cyder_domain::statistics::StatisticsRange,
) -> cyder_database::source27_statistics::StatisticsOperationsTotals {
    let mut expected = empty_read(selected.view);
    fold_range_oracle(&mut expected, sources, selected, range);
    expected
}

pub fn fold_range_oracle(
    expected: &mut cyder_database::source27_statistics::StatisticsOperationsTotals,
    sources: &[OperationsProjectionSource],
    selected: OperationsSelection,
    range: cyder_domain::statistics::StatisticsRange,
) {
    for source in sources.iter().filter(|s| {
        range.start_ms <= s.request.dimensions().received_at
            && s.request.dimensions().received_at < range.end_ms
    }) {
        let cell = source.contribution(selected).unwrap().total;
        if cell.request.counts.total().unwrap() == 0 {
            continue;
        }
        expected
            .totals
            .merge(&OperationsTotals {
                requests: cell.request.counts,
                component_count: cell.usage.component_count,
                tokens: cell.usage.tokens,
                usage: cell.usage.usage,
                valuation: cell.money.valuation,
                cost: cell.money.cost,
                wallet: cell.money.wallet,
            })
            .unwrap();
        let mut quality = cell.request.quality;
        if selected.filters.status.is_none()
            && source.request.dimensions().status != RequestRecordStatus::Success
        {
            quality = cyder_domain::statistics::quality::OperationsQualityTotals {
                requests: quality.requests,
                ..Default::default()
            };
        }
        expected.quality.merge(&quality).unwrap();
        if let (Some(total), Some(value)) = (&mut expected.wallet_usd, cell.money.wallet_usd) {
            total.merge(&value).unwrap();
        }
        expected.invalid_timing_count +=
            u64::from(selected.view == OperationsView::Request && source.invalid_timing);
        expected.upstream_429_count +=
            u64::from(cell.request.failure.is_some_and(|f| f.upstream_429_proven));
        expected.upstream_availability_failure_count += u64::from(
            cell.request
                .failure
                .is_some_and(|f| f.upstream_availability_failure),
        );
    }
}
