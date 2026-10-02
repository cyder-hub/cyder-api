use super::*;
use cyder_domain::statistics::{StatisticsTimezone, self_statistics::SelfStatisticsPreset};

async fn assert_calendar_and_bounds(database: &TestDatabase) {
    current(database).await;
    for (zone, as_of) in [
        ("Asia/Shanghai", "2026-09-23T05:00:00Z"),
        ("America/New_York", "2026-03-09T05:00:00Z"),
        ("America/New_York", "2026-11-02T06:00:00Z"),
        ("UTC", "2024-03-01T00:00:00Z"),
        ("UTC", "2027-01-01T00:00:00Z"),
    ] {
        let timezone = StatisticsTimezone::parse(zone).unwrap();
        for preset in SelfStatisticsPreset::ALL {
            let range = preset.resolve(timezone, at(as_of)).unwrap();
            let mut query = usage_query(database, range.start_ms, range.end_ms);
            query.buckets = std::iter::successors(Some(range.start_ms), |&start| {
                (start < range.end_ms).then_some((start + 3_600_000).min(range.end_ms))
            })
            .collect::<Vec<_>>()
            .windows(2)
            .map(|pair| StatisticsBucketRange {
                start_ms: pair[0],
                end_ms: pair[1],
            })
            .collect();
            let result = StatisticsRepository::self_usage_snapshot(database, query.clone())
                .await
                .unwrap();
            let source_count = scalar(
                database,
                &format!(
                    "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE user_id={} AND received_at>={} AND received_at<{}",
                    query.user_id, query.from_ms, query.to_ms
                ),
            );
            assert_eq!(
                result.totals.requests.total_count().unwrap(),
                source_count as u64,
                "{zone}/{preset:?}/{range:?}"
            );
            assert_conservation(&result);
            assert_eq!(result.trend.len(), query.buckets.len());
            if preset == SelfStatisticsPreset::Yesterday && zone == "America/New_York" {
                assert_eq!(
                    query.buckets.len(),
                    if as_of.contains("03-09") { 23 } else { 25 }
                );
            }
        }
    }
    let base = usage_query(
        database,
        at("2026-09-23T00:00:00Z"),
        at("2026-09-24T00:00:00Z"),
    );
    for invalid in 0..9 {
        let mut query = base.clone();
        match invalid {
            0 => query.user_id = 0,
            1 => query.filters.api_key_id = Some(0),
            2 => query.filters.model = Some(SelfStatisticsModelFilter::Logical { id: -1 }),
            3 => query.physical_page.limit = 101,
            4 => query.logical_page.offset = -1,
            5 => query.buckets.clear(),
            6 => query.buckets[0].start_ms += 1,
            7 => query.to_ms = query.from_ms + 33 * 86_400_000,
            _ => query.buckets = vec![query.buckets[0]; 1001],
        }
        assert!(matches!(
            StatisticsRepository::self_usage_snapshot(database, query).await,
            Err(cyder_database::error::PersistenceError::ParamInvalid(_))
        ));
    }
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_personal_six_presets_dst_leap_month_midnight_and_query_bounds() {
    let database = TestDatabase::new_sqlite_default("pre1-self-read-calendar.sqlite").await;
    assert_calendar_and_bounds(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_personal_six_presets_dst_leap_month_midnight_and_query_bounds() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_calendar_and_bounds(&database).await;
}
