//! Native management windows select exact facts without prior-period buckets.
use cyder_database::{
    TestDatabase,
    runtime::DatabaseMeasurement,
    statistics::facts::{FactReadPlan, FactTotals, StatisticsFacts},
    terminal::{TerminalRequestInput, TerminalStore},
    test_support::terminal as fixture,
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    statistics::{
        StatisticsTimezone,
        admin_comparison::{AdminMetricChange, money_comparison, relative_change},
        admin_time::{
            AdminStatisticsPreset, AdminStatisticsTimePlan, AdminStatisticsTimeSelection,
        },
        operations::*,
    },
};
fn at(record: i64, received: i64, output: u64) -> TerminalRequestInput {
    let value = fixture::input_with_output(record, AccountingMode::WalletAndCost, None, output);
    let mut graph = value.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.received_at = received;
    graph.record.persisted_at = received + 10;
    graph.data.detail_json.upstream_request_sent_at = Some(received);
    TerminalRequestInput::new(
        cyder_domain::request_evidence::facts::TerminalRecord::try_new(graph).unwrap(),
        value.rated().clone(),
        value.pricing().cloned().map(Box::new),
        None,
    )
}
fn selection() -> OperationsSelection {
    OperationsSelection {
        view: OperationsView::Request,
        grouping: OperationsGrouping::Physical,
        filters: Default::default(),
        money_metric: OperationsMoneyMetric::Valuation,
    }
}
async fn verify(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    let zone = StatisticsTimezone::parse("UTC").unwrap();
    let anchor = chrono::DateTime::parse_from_rfc3339("2025-03-15T12:00:00Z")
        .unwrap()
        .timestamp_millis();
    let time = AdminStatisticsTimePlan::at_anchor(
        AdminStatisticsTimeSelection::Preset {
            preset: AdminStatisticsPreset::ThisYear,
        },
        zone,
        anchor,
        anchor,
    )
    .unwrap();
    let previous = time.previous.unwrap();
    assert_eq!(previous.span_ms(), 366 * 86_400_000);
    for (index, received, output) in [
        (0, previous.start_ms - 1, 100),
        (1, previous.start_ms, 10),
        (2, time.current.start_ms - 1, 20),
        (3, time.current.start_ms, 30),
        (4, time.current.end_ms - 1000, 40),
        (5, time.current.end_ms, 100),
        (6, time.current.end_ms + 1000, 100),
    ] {
        TerminalStore::persist(&db, at(41_000 + index, received, output))
            .await
            .unwrap();
    }
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let plan = FactReadPlan::ranges(selection(), vec![time.current, previous]).unwrap();
    let bucket_ranges = time.current_buckets.clone();
    let current = time.current;
    let (now, before, buckets) = StatisticsFacts::fold(
        &runtime,
        plan,
        (
            FactTotals::empty(OperationsView::Request),
            FactTotals::empty(OperationsView::Request),
            vec![0_u64; bucket_ranges.len()],
        ),
        move |state, source| {
            let cell = source.contribution(selection())?.total;
            let value = FactTotals::from_cell(&cell, &source, selection());
            let at = source.request.dimensions().received_at;
            if at >= current.start_ms && at < current.end_ms {
                state.0.merge(&value)?;
                let slot = bucket_ranges
                    .iter()
                    .position(|b| at >= b.start_ms && at < b.end_ms)
                    .unwrap();
                state.2[slot] += cell.request.counts.total().unwrap();
            } else {
                state.1.merge(&value)?;
            }
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(now.totals.requests.total().unwrap(), 2);
    assert_eq!(before.totals.requests.total().unwrap(), 2);
    assert_eq!(buckets.iter().sum::<u64>(), 2);
    assert_eq!(now.totals.usage.known_token_lower_bound.known_sum, 70);
    assert_eq!(before.totals.usage.known_token_lower_bound.known_sum, 30);
    let AdminMetricChange::Relative(change) = relative_change(Some(2), Some(2)) else {
        panic!("calendar lengths do not normalize counts")
    };
    assert_eq!(change.change.magnitude, 0);
    for metric in [
        OperationsMoneyMetric::Valuation,
        OperationsMoneyMetric::Cost,
        OperationsMoneyMetric::WalletDebit,
    ] {
        let change = money_comparison(&now.paired, &before.paired, metric).unwrap();
        assert_eq!((change.current, change.previous), (20, 20));
    }
    assert_eq!(measurement.snapshot().source_assemblies, 4);
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
    assert_eq!(measurement.snapshot().writes, 0);
    let midnight = chrono::DateTime::parse_from_rfc3339("2025-01-01T00:00:00Z")
        .unwrap()
        .timestamp_millis();
    let empty = AdminStatisticsTimePlan::at_anchor(
        AdminStatisticsTimeSelection::Preset {
            preset: AdminStatisticsPreset::ThisYear,
        },
        zone,
        midnight,
        anchor,
    )
    .unwrap();
    assert!(empty.current_buckets.is_empty());
    measurement.reset();
    let count = StatisticsFacts::fold(
        &runtime,
        FactReadPlan::ranges(selection(), vec![empty.current]).unwrap(),
        0_u64,
        |n, _| {
            *n += 1;
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(count, 0);
    assert_eq!(measurement.snapshot().source_assemblies, 0);
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
    assert!(runtime.close_and_drain().await.completed);
}

macro_rules! both {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut fixture = crate::bootstrap::Fixture::new(false);
            $body(fixture.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires owned isolated PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut fixture = crate::bootstrap::Fixture::new(true);
            $body(fixture.repository().await).await;
        }
    };
}
both!(
    sqlite_calendar_windows_and_current_bucket_totals,
    postgres_calendar_windows_and_current_bucket_totals,
    verify
);

#[path = "statistics/facts.rs"]
mod facts;

#[path = "statistics/operational.rs"]
mod operational;

#[path = "statistics/matrix.rs"]
mod matrix;
