use super::*;
use cyder_domain::statistics::self_statistics::SelfStatisticsGroup;

async fn assert_wide_totals(database: &TestDatabase) {
    current(database).await;
    let from = at("2026-09-25T00:00:00Z");
    let to = at("2026-09-26T00:00:00Z");
    let mut query = usage_query(database, from, to);
    // Each persisted row is legal i64. The response sum is intentionally
    // beyond i64 and JS's exact integer range; no SQL float or decimal cast
    // may round the monetary or token result.
    for table in ["statistics_self_day", "statistics_self_minute"] {
        for (model, name) in [(10, "wide-a"), (22, "wide-b")] {
            database.execute_batch(format!("INSERT INTO {table}(bucket_start_ms,user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation,request_count,success_count,uncached_sum,uncached_known_count,wallet_debit_picos,wallet_known_count,wallet_currency,primary_label,key_label,label_received_at,label_request_record_id,created_at,updated_at) VALUES({from},{},50,{model},0,'PHYSICAL_DIRECT','CONVERSATION',1,1,6000000000000000001,1,6000000000000000003,1,'USD','{name}','retained-key',{from},1001,1,1)", query.user_id)).await.unwrap();
        }
    }
    query.buckets = vec![
        StatisticsBucketRange {
            start_ms: from,
            end_ms: from + 3_600_000,
        },
        StatisticsBucketRange {
            start_ms: from + 3_600_000,
            end_ms: to,
        },
    ];
    let wide = StatisticsRepository::self_usage_snapshot(database, query.clone())
        .await
        .unwrap();
    assert_eq!(
        wide.totals.tokens.uncached_input.known_sum,
        12_000_000_000_000_000_002_u128
    );
    assert_eq!(
        wide.totals.wallet.complete_debit_picos(),
        Some(12_000_000_000_000_000_006_i128)
    );
    assert_eq!(wide.totals.requests.total_count().unwrap(), 2);
    assert_eq!(
        wide.physical
            .items
            .iter()
            .map(|row| row.group)
            .collect::<Vec<_>>(),
        [
            SelfStatisticsGroup::Physical(10),
            SelfStatisticsGroup::Physical(22)
        ]
    );
    assert_conservation(&wide);
    // Carry across a lower 16-bit limb must affect SQL page ordering.
    database.execute_batch(format!("UPDATE statistics_self_day SET request_count=65536,success_count=65536,wallet_known_count=65536 WHERE user_id={} AND bucket_start_ms={from} AND primary_model_id=10; UPDATE statistics_self_day SET request_count=65537,success_count=65537,wallet_known_count=65537 WHERE user_id={} AND bucket_start_ms={from} AND primary_model_id=22;", query.user_id, query.user_id)).await.unwrap();
    query.buckets = vec![StatisticsBucketRange {
        start_ms: from,
        end_ms: to,
    }];
    query.physical_page = StatisticsSelfPage {
        limit: 1,
        offset: 0,
    };
    let ordered = StatisticsRepository::self_usage_snapshot(database, query)
        .await
        .unwrap();
    assert_eq!(ordered.physical.total, 2);
    assert_eq!(ordered.physical.items.len(), 1);
    assert_eq!(
        ordered.physical.items[0].group,
        SelfStatisticsGroup::Physical(22)
    );
    assert_eq!(ordered.totals.requests.total_count().unwrap(), 131073);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_personal_wide_integer_totals_and_page_sort_remain_exact() {
    let database = TestDatabase::new_sqlite_default("pre1-self-read-wide.sqlite").await;
    assert_wide_totals(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_personal_wide_integer_totals_and_page_sort_remain_exact() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_wide_totals(&database).await;
}
