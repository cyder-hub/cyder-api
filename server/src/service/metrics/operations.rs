//! One current/prior read belongs to the existing shared Metrics cache owner.
//! Authorization remains at the production management guard, before cache use.
use super::{MetricsService, query_cache::StatisticsQueryCacheError};
use cyder_database::statistics::StatisticsRepository;
use cyder_domain::statistics::StatisticsTimezone;
use serde_json::Value;
use std::sync::Arc;

mod input;
mod response;
pub(crate) use input::*;

#[derive(Debug)]
pub(crate) enum OperationsQueryError {
    Invalid(String),
    DefinitionConflict(OperationsDefinition),
    Cache(StatisticsQueryCacheError),
}
impl From<StatisticsQueryCacheError> for OperationsQueryError {
    fn from(value: StatisticsQueryCacheError) -> Self {
        Self::Cache(value)
    }
}

impl MetricsService {
    pub(crate) async fn operations_page(
        self: &Arc<Self>,
        input: OperationsUsageInput,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
    ) -> Result<Arc<Value>, OperationsQueryError> {
        let plan = input.resolve(timezone, snapshot_ms)?;
        let key = plan.cache_key()?;
        let owner = Arc::clone(self);
        self.cached_statistics(key, move || async move {
            let snapshot =
                StatisticsRepository::operations_snapshot(owner.database(), plan.query.clone())
                    .await
                    .map_err(|e| e.to_string())?;
            response::page(&plan, &snapshot)
        })
        .await
        .map_err(Into::into)
    }

    pub(crate) async fn operations_options(
        self: &Arc<Self>,
        input: OperationsOptionsInput,
        timezone: StatisticsTimezone,
        snapshot_ms: i64,
    ) -> Result<Arc<Value>, OperationsQueryError> {
        let query = input.resolve(timezone, snapshot_ms)?;
        let key = input.cache_key(timezone, query.range)?;
        let owner = Arc::clone(self);
        self.cached_statistics(key, move || async move {
            let snapshot =
                StatisticsRepository::operations_history_options(owner.database(), query)
                    .await
                    .map_err(|e| e.to_string())?;
            Ok(response::options(timezone, input.kind, &snapshot))
        })
        .await
        .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::MetricsConfig,
        service::metrics::{
            StatisticsQueryTestGate, current_test_database, drain_statistics_for_test,
        },
    };
    use cyder_domain::statistics::StatisticsRange;
    use diesel::sql_types::BigInt;
    use std::time::Duration;

    #[derive(diesel::QueryableByName)]
    struct Received {
        #[diesel(sql_type=BigInt)]
        received_at: i64,
    }

    #[tokio::test]
    async fn operations_page_and_options_use_the_existing_two_slot_cache_with_other_reads() {
        let database = current_test_database("operations-shared-adapter.sqlite").await;
        let metrics = Arc::new(MetricsService::new(
            database.runtime(),
            MetricsConfig::default(),
        ));
        drain_statistics_for_test(&database, &metrics).await;
        let mut connection =
            cyder_database::test_support::SqliteFixtureConnection::connect(database.database_url())
                .unwrap();
        let received = connection
            .get_result::<Received>("SELECT received_at FROM request_record WHERE record_id=2001")
            .unwrap()
            .received_at;
        drop(connection);
        let start = received.div_euclid(60_000) * 60_000;
        let range = StatisticsRange {
            start_ms: start,
            end_ms: start + 60_000,
        };
        let input = OperationsUsageInput {
            range: Some(range),
            ..Default::default()
        };
        let timezone = StatisticsTimezone::parse("UTC").unwrap();
        let expected_query = input.resolve(timezone, range.end_ms).unwrap().query;
        let expected = StatisticsRepository::operations_snapshot(&database, expected_query)
            .await
            .unwrap();
        assert!(expected.current.totals.totals.requests.total().unwrap() > 0);
        let gate = StatisticsQueryTestGate::new();
        metrics.set_statistics_query_test_gate(Some(gate.clone()));
        let mut pages = Vec::new();
        for _ in 0..2 {
            let owner = metrics.clone();
            let input = input.clone();
            pages.push(tokio::spawn(async move {
                owner
                    .operations_page(input, timezone, range.end_ms)
                    .await
                    .unwrap()
            }));
        }
        let owner = metrics.clone();
        let options = tokio::spawn(async move {
            owner
                .operations_options(
                    OperationsOptionsInput {
                        range: Some(range),
                        kind: OperationsOptionInput::ApiKey,
                        ..Default::default()
                    },
                    timezone,
                    range.end_ms,
                )
                .await
                .unwrap()
        });
        tokio::time::timeout(Duration::from_secs(1), async {
            while gate.entered() != 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(metrics.statistics_query_test_snapshot(), (0, 2, 2));
        let owner = metrics.clone();
        let other = tokio::spawn(async move {
            owner
                .cached_statistics("existing-personal-read".into(), || async {
                    Ok(serde_json::json!({"safe":true}))
                })
                .await
                .unwrap()
        });
        tokio::task::yield_now().await;
        assert_eq!(
            gate.entered(),
            2,
            "current/prior share one slot; history options use the other existing slot"
        );
        gate.release();
        gate.release();
        let a = pages.remove(0).await.unwrap();
        let b = pages.remove(0).await.unwrap();
        assert!(Arc::ptr_eq(&a, &b), "same snapshot callers coalesce");
        assert_eq!(
            a["current"]["totals"]["requests"]["total"],
            expected.current.totals.totals.requests.total().unwrap()
        );
        assert_eq!(
            a["current"]["totals"]["quality"]["ttft"]["sum_ms"],
            expected
                .current
                .totals
                .quality
                .ttft
                .histogram
                .snapshot()
                .sum_ms
                .to_string()
        );
        assert_eq!(a["previous"]["range"]["end_ms"], range.start_ms);
        let options = options.await.unwrap();
        for item in options["items"].as_array().unwrap() {
            assert_eq!(
                item.as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect::<std::collections::BTreeSet<_>>(),
                ["id", "name"].into_iter().collect()
            );
            assert!(item["id"].is_string());
        }
        tokio::time::timeout(Duration::from_secs(1), async {
            while gate.entered() != 3 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        gate.release();
        assert_eq!(other.await.unwrap()["safe"], true);
        assert_eq!(metrics.statistics_query_test_snapshot().2, 0);
        metrics.set_statistics_query_test_gate(None);
        database.runtime().close_and_drain().await;
    }
}
