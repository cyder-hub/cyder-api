use cyder_database::{TestDatabase, statistics::*};
use cyder_domain::statistics::{
    StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan, operations::*,
};

pub async fn oracle(database: &TestDatabase, ids: &[i64]) {
    // Retained fixtures span several historical eras. Keep each real read
    // inside the existing product range limit; never relax that guard.
    let buckets = super::rows(database, "SELECT CAST((received_at/60000)*60000 AS TEXT) AS value FROM request_record GROUP BY (received_at/60000)*60000 ORDER BY (received_at/60000)*60000")
        .into_iter().map(|v| v.parse::<i64>().unwrap()).collect::<Vec<_>>();
    let mut ranges: Vec<StatisticsRange> = Vec::new();
    for bucket in buckets {
        if let Some(range) = ranges
            .last_mut()
            .filter(|r| bucket + 60_000 - r.start_ms <= 30 * 86_400_000)
        {
            range.end_ms = bucket + 60_000;
        } else {
            ranges.push(StatisticsRange {
                start_ms: bucket,
                end_ms: bucket + 60_000,
            });
        }
    }
    for range in ranges {
        // Verification holds at most one existing 500-request reader page.
        for view in [OperationsView::Request, OperationsView::Component] {
            let selection = OperationsSelection {
                view,
                grouping: OperationsGrouping::Physical,
                filters: OperationsFilters::default(),
                money_metric: OperationsMoneyMetric::Valuation,
            };
            let mut expected = crate::source_fixture::oracle::empty_read(view);
            for chunk in ids.chunks(500) {
                let sources = StatisticsRepository::prepare_operations_projection_batch(
                    database,
                    chunk.to_vec(),
                )
                .await
                .unwrap();
                crate::source_fixture::oracle::fold_range_oracle(
                    &mut expected,
                    &sources,
                    selection,
                    range,
                );
            }
            let snapshot = StatisticsRepository::operations_snapshot(
                database,
                StatisticsOperationsQuery {
                    plan: OperationsComparisonPlan::for_custom(
                        range,
                        StatisticsTimezone::parse("UTC").unwrap(),
                        range.end_ms,
                        selection,
                    )
                    .unwrap(),
                    page: StatisticsOperationsPage::default(),
                    order: StatisticsOperationsOrder::Requests,
                },
            )
            .await
            .unwrap();
            assert_eq!(
                snapshot.current.totals, expected,
                "bounded native {view:?} oracle"
            );
        }
    }
}
