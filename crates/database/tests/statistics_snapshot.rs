use cyder_database::{
    TestDatabase,
    statistics::{StatisticsBucketRange, StatisticsMoneyKind, StatisticsRepository},
};
use cyder_domain::statistics::{CostFilter, MoneyMetric, StatisticsFilters, WalletFilter};

const FIXTURE_SQL: &str = include_str!("fixtures/r102_query_v2.sql");

async fn verify_request_snapshot(database: &TestDatabase) {
    for id in [1001, 1002, 1003] {
        StatisticsRepository::ingest_request_participation(database, id, 130000 + id)
            .await
            .unwrap();
        StatisticsRepository::ingest_usage(database, id, 130000 + id)
            .await
            .unwrap();
    }
    for id in [1001, 1002] {
        StatisticsRepository::ingest_money_source(
            database,
            id,
            cyder_database::statistics::StatisticsMoneyKind::Valuation,
            131000 + id,
        )
        .await
        .unwrap();
    }
    let usd_sql = "INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind) VALUES
        (1001,2,'PARTIAL',100,X'41',X'51','BACKFILL',132001,'VALUATION'),
        (1002,2,'COMPLETE',200,X'42',X'52','BACKFILL',132002,'VALUATION');
        INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos,missing_reason,amount_kind) VALUES
        (1001,0,'USD',100,100,NULL,'VALUATION'),
        (1001,1,'EUR',NULL,NULL,'AMOUNT_UNKNOWN','VALUATION'),
        (1002,0,'EUR',200,200,NULL,'VALUATION');";
    let usd_sql = if database.database_url().starts_with("postgres") {
        usd_sql.replace("X'", "'\\x")
    } else {
        usd_sql.to_owned()
    };
    database.execute_batch(usd_sql).await.unwrap();
    for id in [1001, 1002] {
        StatisticsRepository::ingest_money_usd(
            database,
            id,
            cyder_database::statistics::StatisticsMoneyKind::Valuation,
            133000 + id,
        )
        .await
        .unwrap();
    }
    let wallet_sql = "INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at) VALUES(70,50,'USD','OPEN',1,1,1);
        INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES(70,1,900,100,0,134000);
        INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at) VALUES(1001,2,50,70,'SETTLED','USD',100,FALSE,134000);
        INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos) VALUES(1001,0,'USD',100,'USD',100);
        INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at) VALUES(80,70,'COST_DEBIT',-100,1001,134000);
        INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind) VALUES(1001,3,'COMPLETE',100,X'43',X'53','LIVE',134000,'WALLET_DEBIT');
        INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos,amount_kind) VALUES(1001,0,'USD',100,100,'WALLET_DEBIT');";
    let wallet_sql = if database.database_url().starts_with("postgres") {
        wallet_sql.replace("X'", "'\\x")
    } else {
        wallet_sql.to_owned()
    };
    database.execute_batch(wallet_sql).await.unwrap();
    StatisticsRepository::ingest_money_source(
        database,
        1001,
        cyder_database::statistics::StatisticsMoneyKind::WalletDebit,
        135001,
    )
    .await
    .unwrap();
    StatisticsRepository::ingest_money_usd(
        database,
        1001,
        cyder_database::statistics::StatisticsMoneyKind::WalletDebit,
        135002,
    )
    .await
    .unwrap();
    for (start, end, filters) in [
        (0, 86_400_000, StatisticsFilters::default()),
        (118_000, 180_000, StatisticsFilters::default()),
        (118_001, 120_001, StatisticsFilters::default()),
        (
            118_001,
            120_001,
            StatisticsFilters {
                wallet: WalletFilter::NoDebit,
                ..Default::default()
            },
        ),
        (
            118_001,
            120_001,
            StatisticsFilters {
                cost: CostFilter::Included,
                ..Default::default()
            },
        ),
        (
            0,
            86_400_000,
            StatisticsFilters {
                provider_id: Some(1),
                ..Default::default()
            },
        ),
        (
            0,
            86_400_000,
            StatisticsFilters {
                model_id: Some(10),
                ..Default::default()
            },
        ),
        (
            0,
            86_400_000,
            StatisticsFilters {
                wallet: WalletFilter::Debit,
                ..Default::default()
            },
        ),
        (
            0,
            86_400_000,
            StatisticsFilters {
                cost: CostFilter::Unclassified,
                ..Default::default()
            },
        ),
        (
            0,
            86_400_000,
            StatisticsFilters {
                cost: CostFilter::Included,
                ..Default::default()
            },
        ),
    ] {
        for metric in [
            MoneyMetric::Valuation,
            MoneyMetric::Cost,
            MoneyMetric::WalletDebit,
        ] {
            let mid = start + (end - start) / 2;
            let buckets = vec![
                StatisticsBucketRange {
                    start_ms: start,
                    end_ms: mid,
                },
                StatisticsBucketRange {
                    start_ms: mid,
                    end_ms: end,
                },
            ];
            let snapshot = StatisticsRepository::request_snapshot(
                database, start, end, filters, metric, buckets, 10,
            )
            .await
            .unwrap();
            if start == 118_001 && filters.has_component_filter() {
                assert_eq!(snapshot.requests.total_count().unwrap(), 0, "{filters:?}");
            }
            let direct = StatisticsRepository::request_exact_totals(database, start, end, filters)
                .await
                .unwrap();
            assert_eq!(snapshot.requests, direct, "{start}..{end} {filters:?}");
            let direct_usage =
                StatisticsRepository::usage_exact_totals(database, start, end, filters)
                    .await
                    .unwrap();
            assert_eq!(snapshot.usage, direct_usage, "{start}..{end} {filters:?}");
            let direct_money =
                StatisticsRepository::money_exact_totals(database, start, end, filters, metric)
                    .await
                    .unwrap();
            assert_eq!(
                snapshot.money, direct_money,
                "{start}..{end} {filters:?} {metric:?}"
            );
            assert_eq!(snapshot.money_metric, metric);
            assert_eq!(snapshot.request_trend.len(), 2);
            assert_eq!(snapshot.usage_trend.len(), 2);
            assert_eq!(snapshot.money_trend.len(), 2);
            if start == 0 && filters == StatisticsFilters::default() {
                assert_eq!(
                    snapshot
                        .request_ranks
                        .combination_count
                        .iter()
                        .map(|row| row.stable_id)
                        .collect::<Vec<_>>(),
                    vec![20, 10]
                );
                assert_eq!(
                    snapshot.request_ranks.combination_count[0]
                        .totals
                        .total_count()
                        .unwrap(),
                    2
                );
                assert_eq!(
                    snapshot
                        .request_ranks
                        .combination_ttft
                        .iter()
                        .map(|row| row.stable_id)
                        .collect::<Vec<_>>(),
                    vec![10, 20]
                );
                assert_eq!(snapshot.request_ranks.api_key_count[0].stable_id, 50);
                assert_eq!(
                    snapshot.request_ranks.api_key_count[0]
                        .totals
                        .total_count()
                        .unwrap(),
                    3
                );
                assert_eq!(snapshot.token_ranks.combination[0].stable_id, 10);
                assert_eq!(
                    snapshot.token_ranks.combination[0]
                        .tokens
                        .total_known_lower_bound()
                        .unwrap(),
                    10
                );
                assert_eq!(snapshot.token_ranks.api_key[0].stable_id, 50);
                assert_eq!(
                    snapshot.token_ranks.api_key[0]
                        .tokens
                        .total_known_lower_bound()
                        .unwrap(),
                    10
                );
                if metric == MoneyMetric::Valuation {
                    assert_eq!(
                        snapshot
                            .money_ranks
                            .combination
                            .iter()
                            .map(|row| row.stable_id)
                            .collect::<Vec<_>>(),
                        vec![20, 10]
                    );
                    assert_eq!(
                        snapshot.money_ranks.combination[0].coverage.known_usd_picos,
                        200
                    );
                    assert_eq!(
                        snapshot.money_ranks.api_key[0].coverage.known_usd_picos,
                        300
                    );
                    assert!(
                        snapshot.money_ranks.combination[0]
                            .coverage
                            .unknown_amount_count
                            > 0
                    );
                } else if metric == MoneyMetric::WalletDebit {
                    assert_eq!(snapshot.money_ranks.combination[0].stable_id, 10);
                    assert_eq!(
                        snapshot.money_ranks.combination[0].coverage.known_usd_picos,
                        100
                    );
                    assert_eq!(
                        snapshot.money_ranks.api_key[0].coverage.known_usd_picos,
                        100
                    );
                } else {
                    assert!(snapshot.money_ranks.combination.is_empty());
                    assert!(snapshot.money_ranks.api_key.is_empty());
                }
            }
            if filters.model_id == Some(10) {
                assert_eq!(
                    snapshot
                        .request_ranks
                        .combination_count
                        .iter()
                        .map(|row| row.stable_id)
                        .collect::<Vec<_>>(),
                    vec![10]
                );
                assert_eq!(
                    snapshot.request_ranks.api_key_count[0]
                        .totals
                        .total_count()
                        .unwrap(),
                    1
                );
            }
            if filters.provider_id == Some(1) {
                assert_eq!(
                    snapshot.request_ranks.api_key_count[0]
                        .totals
                        .total_count()
                        .unwrap(),
                    2
                );
            }
            if filters.cost == CostFilter::Included {
                assert!(snapshot.request_ranks.combination_count.is_empty());
                assert!(snapshot.token_ranks.combination.is_empty());
                assert!(snapshot.money_ranks.combination.is_empty());
            }
            if filters.wallet == WalletFilter::Debit || filters.cost == CostFilter::Unclassified {
                assert_eq!(
                    snapshot.request_ranks.api_key_count[0]
                        .totals
                        .total_count()
                        .unwrap(),
                    2
                );
            }
            assert_eq!(snapshot.lifetime.request_count, 3);
            assert_eq!(
                (
                    snapshot.resources.providers,
                    snapshot.resources.models,
                    snapshot.resources.api_keys
                ),
                (1, 2, 1)
            );
            assert_eq!(snapshot.projection.pending_count, 0);
            assert_eq!(snapshot.projection.mode(), "BUILDING");
            assert!(snapshot.snapshot_revision.starts_with("e1:"));
        }
    }
    database.execute_batch("UPDATE provider SET current_name='Current Provider',deleted_at=140000 WHERE id=1; UPDATE model SET current_public_name='Current Model',deleted_at=140000 WHERE id=10; UPDATE api_key SET current_name='Current Key',deleted_at=140000 WHERE id=50;").await.unwrap();
    let renamed = StatisticsRepository::request_snapshot(
        database,
        0,
        86_400_000,
        StatisticsFilters::default(),
        MoneyMetric::Valuation,
        Vec::new(),
        10,
    )
    .await
    .unwrap();
    let model = renamed
        .request_ranks
        .combination_count
        .iter()
        .find(|row| row.stable_id == 10)
        .unwrap();
    assert_eq!(
        (
            model.name.as_str(),
            model.provider_name.as_deref(),
            model.deleted
        ),
        ("Current Model", Some("Current Provider"), true)
    );
    let key = &renamed.request_ranks.api_key_count[0];
    assert_eq!((key.name.as_str(), key.deleted), ("Current Key", true));
    let token_model = &renamed.token_ranks.combination[0];
    assert_eq!(
        (token_model.name.as_str(), token_model.deleted),
        ("Current Model", true)
    );
    let token_key = &renamed.token_ranks.api_key[0];
    assert_eq!(
        (token_key.name.as_str(), token_key.deleted),
        ("Current Key", true)
    );
    let money_model = &renamed.money_ranks.combination[0];
    assert_eq!(
        (money_model.name.as_str(), money_model.deleted),
        ("image-tool", true)
    );
    let money_key = &renamed.money_ranks.api_key[0];
    assert_eq!(
        (money_key.name.as_str(), money_key.deleted),
        ("Current Key", true)
    );
    assert_eq!(
        (
            renamed.resources.providers,
            renamed.resources.models,
            renamed.resources.api_keys
        ),
        (0, 1, 0)
    );
    assert!(
        StatisticsRepository::request_snapshot(
            database,
            10,
            10,
            StatisticsFilters::default(),
            MoneyMetric::Valuation,
            Vec::new(),
            10,
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn sqlite_request_snapshot_matches_exact_day_minute_and_edge_reads() {
    let database = TestDatabase::new_sqlite_default("statistics-snapshot.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    verify_request_snapshot(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn partial_rating_keeps_known_subtotal_and_incomplete_coverage_across_read_plans() {
    let database = TestDatabase::new_sqlite_default("statistics-partial-rating.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database.execute_batch("UPDATE cost_component SET status='PARTIALLY_RATED',billing_mode='COST_ONLY' WHERE request_record_id=1001 AND component_ordinal=0;
        UPDATE cost_component SET status='RATED',billing_mode='COST_ONLY',currency_code='USD',known_subtotal_picos=0,adjusted_subtotal_picos=0 WHERE request_record_id=1001 AND component_ordinal=1;").await.unwrap();
    StatisticsRepository::ingest_money_source(
        &database,
        1001,
        StatisticsMoneyKind::Valuation,
        131001,
    )
    .await
    .unwrap();
    database.execute_batch("INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind)
        VALUES(1001,2,'PARTIAL',100,X'41',X'51','BACKFILL',132001,'VALUATION');
        INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos,missing_reason,amount_kind)
        VALUES(1001,0,'USD',100,100,NULL,'VALUATION'),(1001,1,'USD',0,0,NULL,'VALUATION');").await.unwrap();
    StatisticsRepository::ingest_money_usd(&database, 1001, StatisticsMoneyKind::Valuation, 133001)
        .await
        .unwrap();

    for (start, end) in [(120_000, 180_000), (119_999, 120_001)] {
        for metric in [MoneyMetric::Valuation, MoneyMetric::Cost] {
            let snapshot = StatisticsRepository::request_snapshot(
                &database,
                start,
                end,
                StatisticsFilters::default(),
                metric,
                vec![StatisticsBucketRange {
                    start_ms: start,
                    end_ms: end,
                }],
                10,
            )
            .await
            .unwrap();
            let amount = snapshot.money.get("USD").unwrap();
            assert_eq!(amount.source_known_picos, 100, "{start}..{end} {metric:?}");
            assert_eq!(amount.usd_known_picos, 100, "{start}..{end} {metric:?}");
            assert_eq!(amount.unknown_amount_count, 1, "{start}..{end} {metric:?}");
            assert_eq!(amount.missing_fx_count, 0, "{start}..{end} {metric:?}");
            assert_eq!(
                amount.pending_projection_count, 0,
                "{start}..{end} {metric:?}"
            );
            assert_eq!(snapshot.money_trend[0].get("USD"), Some(amount));
            assert_eq!(
                StatisticsRepository::money_exact_totals(
                    &database,
                    start,
                    end,
                    StatisticsFilters::default(),
                    metric
                )
                .await
                .unwrap()
                .get("USD"),
                Some(amount),
            );
        }
    }
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn daily_money_above_i64_max_remains_exact_in_totals_trends_and_ranks() {
    let database = TestDatabase::new_sqlite_default("statistics-wide-money.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    for scope in ["GLOBAL", "MODEL"] {
        let id = if scope == "GLOBAL" { 0 } else { 10 };
        for day in [0_i64, 86_400_000] {
            database.execute_batch(format!("INSERT INTO statistics_money_day(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code,source_known_picos,usd_known_picos,source_known_count,usd_known_count,unknown_amount_count,missing_fx_count,unclassified_count,pending_projection_count,created_at,updated_at) VALUES({day},'{scope}',{id},50,'OPENAI','CONVERSATION','COST_ONLY','VALUATION','USD',6000000000000000000,6000000000000000000,1,1,0,0,0,0,1,1)")).await.unwrap();
        }
    }
    let snapshot = StatisticsRepository::request_snapshot(
        &database,
        0,
        172_800_000,
        StatisticsFilters::default(),
        MoneyMetric::Cost,
        vec![
            StatisticsBucketRange {
                start_ms: 0,
                end_ms: 86_400_000,
            },
            StatisticsBucketRange {
                start_ms: 86_400_000,
                end_ms: 172_800_000,
            },
        ],
        10,
    )
    .await
    .unwrap();
    let expected = 12_000_000_000_000_000_000_i128;
    assert_eq!(snapshot.money["USD"].source_known_picos, expected);
    assert_eq!(snapshot.money["USD"].usd_known_picos, expected);
    assert_eq!(
        snapshot.money_trend[0]["USD"].usd_known_picos,
        6_000_000_000_000_000_000
    );
    assert_eq!(
        snapshot.money_trend[1]["USD"].usd_known_picos,
        6_000_000_000_000_000_000
    );
    assert_eq!(
        snapshot.money_ranks.combination[0].coverage.known_usd_picos,
        expected
    );
    assert_eq!(
        snapshot.money_ranks.api_key[0].coverage.known_usd_picos,
        expected
    );
    assert_eq!(
        StatisticsRepository::money_exact_totals(
            &database,
            0,
            172_800_000,
            StatisticsFilters::default(),
            MoneyMetric::Cost
        )
        .await
        .unwrap()["USD"]
            .usd_known_picos,
        expected,
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres17_request_snapshot_matches_sqlite() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_home_usage_accounting_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&url).await;
    database
        .execute_batch(FIXTURE_SQL.replace("X'", "'\\x"))
        .await
        .unwrap();
    verify_request_snapshot(&database).await;
    database.runtime().close_and_drain().await;
}
