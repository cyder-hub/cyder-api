//! Real SQLite/PostgreSQL personal snapshot queries, with retained sources.

use super::*;
use cyder_database::statistics::{
    StatisticsBucketRange, StatisticsSelfHistoryOptionsQuery, StatisticsSelfOptionKind,
    StatisticsSelfPage, StatisticsSelfUsageQuery,
};
use cyder_domain::statistics::self_statistics::{
    SelfStatisticsFilters, SelfStatisticsModelFilter, SelfStatisticsTotals,
};

fn at(value: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(value)
        .unwrap()
        .timestamp_millis()
}

fn usage_query(database: &TestDatabase, from_ms: i64, to_ms: i64) -> StatisticsSelfUsageQuery {
    let user_id = scalar(
        database,
        "SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id=50",
    );
    StatisticsSelfUsageQuery {
        user_id,
        from_ms,
        to_ms,
        filters: SelfStatisticsFilters::default(),
        buckets: if from_ms == to_ms {
            vec![]
        } else {
            vec![StatisticsBucketRange {
                start_ms: from_ms,
                end_ms: to_ms,
            }]
        },
        physical_page: StatisticsSelfPage::default(),
        logical_page: StatisticsSelfPage::default(),
    }
}

#[path = "read/calendar.rs"]
mod calendar;
#[path = "read/concurrency.rs"]
mod concurrency;
#[path = "read/coverage.rs"]
mod coverage;
#[path = "read/labels.rs"]
mod labels;
#[path = "read/usage.rs"]
mod usage;
#[path = "read/wide.rs"]
mod wide;

async fn current(
    database: &TestDatabase,
) -> (
    TerminalRequestInputV19,
    Vec<cyder_database::terminal_v18::TerminalRequestInputV18>,
) {
    let retained = install_21(database).await;
    start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    drain(database, 2).await;
    retained
}

fn assert_conservation(snapshot: &cyder_database::statistics::StatisticsSelfUsageSnapshot) {
    let mut trend = SelfStatisticsTotals::default();
    for point in &snapshot.trend {
        trend.merge(*point).unwrap();
    }
    // An empty display range still carries the subject's known currency.
    if !snapshot.trend.is_empty() {
        assert_eq!(trend, snapshot.totals);
    }
    for page in [&snapshot.physical, &snapshot.logical] {
        assert_eq!(page.items.len() as i64, page.total);
        let mut grouped = SelfStatisticsTotals::default();
        for row in &page.items {
            grouped.merge(row.totals).unwrap();
        }
        if !page.items.is_empty() {
            assert_eq!(grouped, snapshot.totals);
        }
    }
}

async fn install_mixed_profiles(database: &TestDatabase) {
    database.execute_batch("BEGIN; INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2); COMMIT;").await.unwrap();
}

async fn assert_snapshot_reads(database: &TestDatabase) {
    current(database).await;
    let from = at("2026-09-23T00:00:00Z");
    let to = at("2026-09-24T00:00:00Z");
    let query = usage_query(database, from, to);
    let sources_before = source_snapshot(database);
    let snapshot = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    assert_eq!(snapshot.totals.requests.total_count().unwrap(), 6);
    assert_eq!(
        scalar(
            database,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE user_id={} AND received_at>={from} AND received_at<{to}",
                query.user_id
            )
        ),
        6
    );
    assert_eq!(snapshot.totals.tokens.uncached_input.known_sum, 52);
    assert_eq!(snapshot.totals.tokens.output.known_sum, 100);
    assert_eq!(snapshot.totals.wallet.known_debit_picos, 460);
    assert_eq!(
        scalar(
            database,
            &format!(
                "SELECT CAST(-SUM(t.amount_picos) AS TEXT) AS value FROM credit_transaction t JOIN request_record r ON r.record_id=t.request_record_id WHERE r.user_id={} AND r.received_at>={from} AND r.received_at<{to} AND t.kind='COST_DEBIT'",
                query.user_id
            )
        ),
        460
    );
    assert_eq!(
        (
            snapshot.totals.wallet.known_requests,
            snapshot.totals.wallet.unknown_requests,
            snapshot.totals.wallet.partial_requests,
            snapshot.totals.wallet.pending_requests
        ),
        (5, 1, 1, 0)
    );
    assert!(snapshot.coverage_complete, "{snapshot:?}");
    assert_eq!(snapshot.trend, [snapshot.totals]);
    for page in [&snapshot.physical, &snapshot.logical] {
        let mut total = SelfStatisticsTotals::default();
        for row in &page.items {
            total.merge(row.totals).unwrap();
        }
        assert_eq!(total, snapshot.totals);
    }
    assert_eq!((snapshot.physical.total, snapshot.logical.total), (3, 1));
    let mut page = query.clone();
    page.physical_page = StatisticsSelfPage {
        limit: 1,
        offset: 1,
    };
    page.logical_page = StatisticsSelfPage {
        limit: 1,
        offset: 1,
    };
    let page = StatisticsRepository::self_usage_snapshot(database, page)
        .await
        .unwrap();
    assert_eq!(page.totals, snapshot.totals);
    assert_eq!(page.trend, snapshot.trend);
    assert_eq!(page.physical.items.len(), 1);
    assert!(page.logical.items.is_empty());
    let mut physical = query.clone();
    physical.filters.model = Some(SelfStatisticsModelFilter::Physical { id: 22 });
    let physical = StatisticsRepository::self_usage_snapshot(database, physical)
        .await
        .unwrap();
    assert_eq!(physical.totals.requests.total_count().unwrap(), 3);
    assert_eq!(physical.totals.wallet.known_debit_picos, 260);
    assert_eq!(physical.totals.wallet.complete_debit_picos(), Some(260));
    assert!(
        physical.coverage_complete,
        "USD completion is independent of real wallet debit"
    );
    let mut wrong_key = query.clone();
    wrong_key.filters.api_key_id = Some(60);
    let wrong = StatisticsRepository::self_usage_snapshot(database, wrong_key)
        .await
        .unwrap();
    assert_eq!(wrong.totals.requests.total_count().unwrap(), 0);
    assert!(wrong.physical.items.is_empty());
    assert!(wrong.logical.items.is_empty());
    let center = at("2026-09-23T02:00:00Z");
    let mut edge = usage_query(database, center - 15, center + 5);
    edge.buckets = vec![
        StatisticsBucketRange {
            start_ms: center - 15,
            end_ms: center - 5,
        },
        StatisticsBucketRange {
            start_ms: center - 5,
            end_ms: center + 5,
        },
    ];
    let edge = StatisticsRepository::self_usage_snapshot(database, edge)
        .await
        .unwrap();
    assert_eq!(edge.totals.requests.total_count().unwrap(), 4);
    assert_eq!(edge.totals.tokens.uncached_input.known_sum, 32);
    assert_eq!(edge.totals.wallet.known_debit_picos, 260);
    assert_eq!(edge.trend[0].requests.total_count().unwrap(), 3);
    assert_eq!(edge.trend[0].wallet.known_debit_picos, 200);
    assert_eq!(edge.trend[1].requests.total_count().unwrap(), 1);
    assert_eq!(edge.trend[1].wallet.known_debit_picos, 60);
    let mut edge_total = SelfStatisticsTotals::default();
    for point in edge.trend {
        edge_total.merge(point).unwrap();
    }
    assert_eq!(edge_total, edge.totals);
    for kind in [
        StatisticsSelfOptionKind::Physical,
        StatisticsSelfOptionKind::ApiKey,
        StatisticsSelfOptionKind::Logical,
        StatisticsSelfOptionKind::Operation,
    ] {
        let options = StatisticsRepository::self_history_options(
            database,
            StatisticsSelfHistoryOptionsQuery {
                user_id: query.user_id,
                from_ms: from,
                to_ms: to,
                kind,
                search: String::new(),
                page: StatisticsSelfPage {
                    limit: 1,
                    offset: 0,
                },
            },
        )
        .await
        .unwrap();
        assert!(options.items.len() <= 1);
        if kind == StatisticsSelfOptionKind::Logical {
            assert_eq!(options.total, 0);
        } else {
            assert!(options.total > 0);
        }
        let other = StatisticsRepository::self_history_options(
            database,
            StatisticsSelfHistoryOptionsQuery {
                user_id: scalar(
                    database,
                    "SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id=60",
                ),
                from_ms: from,
                to_ms: to,
                kind,
                search: String::new(),
                page: StatisticsSelfPage {
                    limit: 100,
                    offset: 0,
                },
            },
        )
        .await
        .unwrap();
        assert_eq!(other.total, 0);
        assert!(other.items.is_empty());
    }
    let empty =
        StatisticsRepository::self_usage_snapshot(database, usage_query(database, from, from))
            .await
            .unwrap();
    assert_eq!(empty.totals.requests.total_count().unwrap(), 0);
    assert!(empty.trend.is_empty());
    assert!(empty.physical.items.is_empty());
    assert_eq!(source_snapshot(database), sources_before);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_personal_snapshot_totals_edges_pagination_and_options_are_owned() {
    let database = TestDatabase::new_sqlite_default("pre1-self-snapshot.sqlite").await;
    assert_snapshot_reads(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_personal_snapshot_totals_edges_pagination_and_options_are_owned() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_snapshot_reads(&database).await;
}
