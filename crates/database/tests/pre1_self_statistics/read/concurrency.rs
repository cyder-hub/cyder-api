use super::*;
use cyder_database::statistics::StatisticsSelfReadBarrier;

async fn assert_repeatable_snapshot(database: &TestDatabase) {
    let (_, sources) = current(database).await;
    let query = usage_query(
        database,
        at("2026-09-23T00:00:00Z"),
        at("2026-09-24T00:00:00Z"),
    );
    let before = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    let barrier = StatisticsSelfReadBarrier::default();
    let reader = {
        let database = database.clone();
        let query = query.clone();
        let barrier = barrier.clone();
        tokio::spawn(async move {
            StatisticsRepository::self_usage_snapshot_with_test_barrier(&database, query, barrier)
                .await
                .unwrap()
        })
    };
    tokio::time::timeout(Duration::from_secs(10), barrier.entered())
        .await
        .unwrap();
    // Rebuild all ID-bound canonical rating/settlement evidence through the
    // normal fixture factory, rather than editing immutable retained facts.
    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let source = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    let new = transition::v19::input(source, &profile, 4401);
    TerminalStoreV20::persist(database, native(new, database))
        .await
        .unwrap();
    drain(database, 2).await;
    barrier.release();
    let during = tokio::time::timeout(Duration::from_secs(10), reader)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        during, before,
        "every statement must retain the first database snapshot"
    );
    let after = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    assert_eq!(after.totals.requests.total_count().unwrap(), 7);
    assert_eq!(after.totals.wallet.known_debit_picos, 560);
    assert_ne!(after.snapshot_revision, before.snapshot_revision);
    assert_conservation(&after);

    let options_query = StatisticsSelfHistoryOptionsQuery {
        user_id: query.user_id,
        from_ms: query.from_ms,
        to_ms: query.to_ms,
        kind: StatisticsSelfOptionKind::Logical,
        search: String::new(),
        page: StatisticsSelfPage::default(),
    };
    let options_before =
        StatisticsRepository::self_history_options(database, options_query.clone())
            .await
            .unwrap();
    assert_eq!(options_before.total, 0);
    let barrier = StatisticsSelfReadBarrier::default();
    let reader = {
        let database = database.clone();
        let query = options_query.clone();
        let barrier = barrier.clone();
        tokio::spawn(async move {
            StatisticsRepository::self_history_options_with_test_barrier(&database, query, barrier)
                .await
                .unwrap()
        })
    };
    tokio::time::timeout(Duration::from_secs(10), barrier.entered())
        .await
        .unwrap();
    database.execute_batch("BEGIN; INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(9001,9002,'frozen-base',0,1,1); INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(9002,9001,1,'frozen-base',22,TRUE,'FOLLOW_TARGET',1); COMMIT;").await.unwrap();
    let logical = undispatched_logical(
        transition::v19::input(source, &profile, 4402),
        "frozen-base",
        9002,
    );
    TerminalStoreV20::persist(database, native(logical, database))
        .await
        .unwrap();
    barrier.release();
    let options_during = tokio::time::timeout(Duration::from_secs(10), reader)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        options_during, options_before,
        "history count and page must share one snapshot"
    );
    let options_after = StatisticsRepository::self_history_options(database, options_query)
        .await
        .unwrap();
    assert_eq!(options_after.total, 1);
    assert_eq!(options_after.items.len(), 1);
    assert_eq!(options_after.items[0].name, "frozen-base");
    drain(database, 2).await;
    let before_rebind = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    let barrier = StatisticsSelfReadBarrier::default();
    let reader = {
        let database = database.clone();
        let query = query.clone();
        let barrier = barrier.clone();
        tokio::spawn(async move {
            StatisticsRepository::self_usage_snapshot_with_test_barrier(&database, query, barrier)
                .await
                .unwrap()
        })
    };
    tokio::time::timeout(Duration::from_secs(10), barrier.entered())
        .await
        .unwrap();
    install_mixed_profiles(database).await;
    database.execute_batch("BEGIN; INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(9003,9001,2,'frozen-later',10,TRUE,'FOLLOW_TARGET',2); UPDATE logical_model SET current_version_id=9003,current_public_name='frozen-later',revision=revision+1,updated_at=2 WHERE id=9001; COMMIT;").await.unwrap();
    let mixed = sources
        .iter()
        .find(|source| source.record_id == 1003)
        .unwrap();
    let mut new = transition::v19::mixed_input(database, mixed, source, 4403).await;
    new.logical_model_id = Some(9001);
    new.logical_model_version_id = Some(9003);
    new.requested_model_namespace = "LOGICAL".into();
    new.requested_model_name = "frozen-later".into();
    new.base_requested_model_name = Some("frozen-later".into());
    // The newly committed call has an earlier received_at than the retained
    // cancelled call. Latest label selection follows evidence time rather
    // than commit order or the live directory's renamed/rebound root.
    TerminalStoreV20::persist(database, native(new, database))
        .await
        .unwrap();
    drain(database, 2).await;
    barrier.release();
    let during_rebind = tokio::time::timeout(Duration::from_secs(10), reader)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        during_rebind, before_rebind,
        "concurrent alias rename and target change cannot mix statements"
    );
    let after_rebind = StatisticsRepository::self_usage_snapshot(database, query)
        .await
        .unwrap();
    assert_eq!(after_rebind.totals.requests.total_count().unwrap(), 9);
    assert_eq!(after_rebind.totals.wallet.known_debit_picos, 700);
    let alias = after_rebind
        .logical
        .items
        .iter()
        .find(|row| {
            row.group
                == cyder_domain::statistics::self_statistics::SelfStatisticsGroup::Logical(9001)
        })
        .unwrap();
    assert_eq!(alias.name.as_deref(), Some("frozen-base"));
    assert_eq!(alias.totals.requests.total_count().unwrap(), 2);
    assert_conservation(&after_rebind);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_personal_snapshot_and_history_are_repeatable_during_commits() {
    let database = TestDatabase::new_sqlite_default("pre1-self-read-concurrency.sqlite").await;
    assert_repeatable_snapshot(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_personal_snapshot_and_history_are_repeatable_during_commits() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_repeatable_snapshot(&database).await;
}
