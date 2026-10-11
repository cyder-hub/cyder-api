//! Both backends use production ingest entry points; no fixture fast writer.
use super::NOW;
use cyder_database::{
    TestDatabase,
    query_v2::QueryV2Repository,
    statistics::{StatisticsMoneyKind, StatisticsPendingItem, StatisticsRepository},
};
use std::collections::{BTreeMap, VecDeque};

pub async fn prepare_pending(database: &TestDatabase, ids: &[i64]) {
    StatisticsRepository::start_full_rebuild(database, NOW)
        .await
        .unwrap();
    let mut discovered = 0;
    for page in 0..4 {
        let progress = StatisticsRepository::scan_rebuild_batch(database, 500, NOW)
            .await
            .unwrap();
        discovered += progress.scanned;
        if progress.reached_upper_bound {
            break;
        }
        assert!(
            page < 3,
            "bounded source scan did not reach its upper bound"
        );
    }
    assert_eq!(discovered, ids.len());
    for (index, id) in ids.iter().copied().filter(|id| *id >= 10_000).enumerate() {
        match index % 8 {
            0 => {
                StatisticsRepository::ingest_request_participation(database, id, NOW)
                    .await
                    .unwrap();
            }
            1 => {
                StatisticsRepository::ingest_request_participation(database, id, NOW)
                    .await
                    .unwrap();
                StatisticsRepository::ingest_usage(database, id, NOW)
                    .await
                    .unwrap();
                for kind in [
                    StatisticsMoneyKind::Valuation,
                    StatisticsMoneyKind::WalletDebit,
                ] {
                    StatisticsRepository::ingest_money_source(database, id, kind, NOW)
                        .await
                        .unwrap();
                }
                // The API commits valuation and wallet USD in independent
                // transactions after SOURCE has already been projected.
                QueryV2Repository::ensure_usd_projection(database, id, NOW + 1)
                    .await
                    .unwrap();
                assert!(
                    super::scalar(
                        database,
                        &format!(
                            "SELECT COUNT(*) AS value FROM cost_usd_fact WHERE request_record_id={id}"
                        )
                    ) == 2
                );
            }
            _ => {}
        }
    }
}

fn order(item: &StatisticsPendingItem) -> u8 {
    match (item.family.as_str(), item.amount_kind.as_str()) {
        ("REQUEST", "NONE") => 0,
        ("USAGE", "NONE") => 1,
        ("MONEY", "VALUATION_SOURCE") => 2,
        ("MONEY", "WALLET_SOURCE") => 3,
        ("MONEY", "VALUATION_USD") => 4,
        ("MONEY", "WALLET_USD") => 5,
        _ => panic!("unexpected bounded fixture marker"),
    }
}

pub async fn drain_per_marker_reference(database: &TestDatabase) -> usize {
    let concurrency = match database.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => 1,
        _ => 2,
    };
    let mut consumed = 0;
    // A finite native graph has no dependency waiting on external settlement.
    // A broken marker must fail the fixture, never spin indefinitely.
    for _ in 0..8 {
        let items = StatisticsRepository::pending_items(database, 1500)
            .await
            .unwrap();
        if items.is_empty() {
            return consumed;
        }
        let mut requests = BTreeMap::<i64, Vec<StatisticsPendingItem>>::new();
        for item in items {
            requests
                .entry(item.request_record_id)
                .or_default()
                .push(item);
        }
        let mut requests = requests.into_values().collect::<VecDeque<_>>();
        let mut work = tokio::task::JoinSet::new();
        loop {
            while work.len() < concurrency {
                let Some(mut request) = requests.pop_front() else {
                    break;
                };
                request.sort_by_key(order);
                let database = database.clone();
                work.spawn(async move {
                    for item in &request {
                        StatisticsRepository::ingest_pending_item(&database, item, NOW + 2)
                            .await
                            .unwrap();
                    }
                    request.len()
                });
            }
            let Some(result) = work.join_next().await else {
                break;
            };
            consumed += result.unwrap();
        }
    }
    panic!("bounded fixture did not drain after eight bounded pages");
}

/// Finite drain through the same controlled batch entry as the Metrics owner.
pub async fn drain(database: &TestDatabase) -> usize {
    use cyder_database::statistics::{
        StatisticsBatchContinuation, StatisticsBatchControl, StatisticsIngestOutcome,
    };
    use std::time::{Duration, Instant};
    let concurrency =
        if database.backend() == cyder_database::runtime::DatabaseBackendKind::Postgres {
            2
        } else {
            1
        };
    let mut consumed = 0;
    let mut queue = VecDeque::<(Vec<i64>, Option<StatisticsBatchContinuation>)>::new();
    for _ in 0..64 {
        if queue.is_empty() {
            let candidates = StatisticsRepository::pending_requests_page(database, None, None, 833)
                .await
                .unwrap();
            if candidates.is_empty() {
                return consumed;
            }
            for chunk in candidates.chunks(32) {
                queue.push_back((
                    chunk.iter().map(|r| r.cursor.request_record_id).collect(),
                    None,
                ));
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let control = StatisticsBatchControl::new(deadline);
        let mut active = tokio::task::JoinSet::new();
        loop {
            while active.len() < concurrency && Instant::now() < deadline {
                let Some((ids, continuation)) = queue.pop_front() else {
                    break;
                };
                let database = database.clone();
                let control = control.clone();
                active.spawn(async move {
                    match continuation {
                        Some(c) => StatisticsRepository::resume_request_batch(
                            &database,
                            c,
                            NOW + 2,
                            control,
                        )
                        .await
                        .unwrap(),
                        None => StatisticsRepository::ingest_request_batch_controlled(
                            &database,
                            ids,
                            NOW + 2,
                            control,
                        )
                        .await
                        .unwrap(),
                    }
                });
            }
            let Some(report) = active.join_next().await else {
                break;
            };
            let report = report.unwrap();
            assert!(
                report.failed.is_empty(),
                "batch failures: {:?}",
                report.failed
            );
            assert!(
                report.stopped_with.is_none(),
                "batch stop: {:?}",
                report.stopped_with
            );
            for request in report.committed {
                for (_, outcome) in request.outcomes {
                    assert_ne!(outcome, StatisticsIngestOutcome::Pending);
                    consumed += usize::from(outcome == StatisticsIngestOutcome::Inserted);
                }
            }
            if let Some(c) = report.continuation {
                queue.push_back((c.request_ids(), Some(c)));
            } else {
                assert!(report.deferred.is_empty());
            }
        }
    }
    panic!("finite fixture did not drain after 64 bounded dispatch rounds");
}
