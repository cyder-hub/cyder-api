use super::*;
use cyder_database::statistics::StatisticsPendingItem;

async fn ingest(database: &TestDatabase, id: i64, family: &str, amount_kind: &str) {
    assert_ne!(
        StatisticsRepository::ingest_pending_item(
            database,
            &StatisticsPendingItem {
                request_record_id: id,
                family: family.into(),
                amount_kind: amount_kind.into()
            },
            NOW + 100
        )
        .await
        .unwrap(),
        StatisticsIngestOutcome::Pending
    );
}

async fn assert_additive_pending(database: &TestDatabase) {
    let (_, sources) = current(database).await;
    install_mixed_profiles(database).await;
    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let source = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    let mixed = sources
        .iter()
        .find(|source| source.record_id == 1003)
        .unwrap();
    let a = transition::v19::input(source, &profile, 4501);
    let b = transition::v19::mixed_input(database, mixed, source, 4502).await;
    TerminalStoreV20::persist(database, native(a, database))
        .await
        .unwrap();
    TerminalStoreV20::persist(database, native(b, database))
        .await
        .unwrap();
    // One request has only its count; a different request has only its wallet
    // and usage. Subtracting aggregated coverage from aggregated request count
    // would erase the pending request or change it between groupings.
    ingest(database, 4501, "REQUEST", "NONE").await;
    ingest(database, 4502, "MONEY", "WALLET_SOURCE").await;
    ingest(database, 4502, "USAGE", "NONE").await;
    let from = at("2026-09-23T00:00:00Z");
    let to = at("2026-09-24T00:00:00Z");
    let mut query = usage_query(database, from, to);
    query.buckets = (0..24)
        .map(|hour| StatisticsBucketRange {
            start_ms: from + hour * 3_600_000,
            end_ms: from + (hour + 1) * 3_600_000,
        })
        .collect();
    let partial = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    assert!(!partial.coverage_complete);
    assert_eq!(partial.totals.requests.total_count().unwrap(), 7);
    assert_eq!(partial.totals.wallet.known_debit_picos, 600);
    assert_eq!(partial.totals.wallet.pending_requests, 1);
    assert_eq!(partial.totals.tokens.uncached_input.known_sum, 64);
    assert_conservation(&partial);
    for (from, to) in [
        (source.received_at - 1, source.received_at + 1),
        (mixed.received_at - 1, mixed.received_at + 1),
    ] {
        let edge =
            StatisticsRepository::self_usage_snapshot(database, usage_query(database, from, to))
                .await
                .unwrap();
        assert_conservation(&edge);
        assert!(!edge.coverage_complete);
        if from == source.received_at - 1 {
            assert_eq!(edge.totals.wallet.pending_requests, 1);
        } else {
            assert_eq!(edge.totals.wallet.pending_requests, 0);
        }
    }
    drain(database, 2).await;
    let complete = StatisticsRepository::self_usage_snapshot(database, query)
        .await
        .unwrap();
    assert!(complete.coverage_complete);
    assert_eq!(complete.totals.requests.total_count().unwrap(), 8);
    assert_eq!(complete.totals.wallet.known_debit_picos, 700);
    assert_eq!(complete.totals.wallet.pending_requests, 0);
    assert_eq!(complete.totals.wallet.partial_requests, 2);
    assert_eq!(complete.totals.wallet.complete_debit_picos(), None);
    assert_conservation(&complete);
    let facts = source_snapshot(database);
    StatisticsRepository::start_full_rebuild(database, NOW + 200)
        .await
        .unwrap();
    let building =
        StatisticsRepository::self_usage_snapshot(database, usage_query(database, from, to))
            .await
            .unwrap();
    assert!(!building.coverage_complete);
    assert_eq!(building.projection.mode(), "BUILDING");
    assert_eq!(building.totals.requests.total_count().unwrap(), 0);
    assert_eq!(building.totals.wallet.known_debit_picos, 0);
    drain(database, 2).await;
    let rebuilt =
        StatisticsRepository::self_usage_snapshot(database, usage_query(database, from, to))
            .await
            .unwrap();
    assert_eq!(rebuilt.totals, complete.totals);
    assert_eq!(rebuilt.physical, complete.physical);
    assert_eq!(rebuilt.logical, complete.logical);
    assert_eq!(source_snapshot(database), facts);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_personal_pending_is_additive_across_families_groups_and_buckets() {
    let database = TestDatabase::new_sqlite_default("pre1-self-read-coverage.sqlite").await;
    assert_additive_pending(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_personal_pending_is_additive_across_families_groups_and_buckets() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_additive_pending(&database).await;
}
