//! One current/prior read belongs to the independent two-slot read executor.
//! Authorization remains at the production management guard, before admission.
use super::MetricsService;
use crate::service::query_read::QueryReadError;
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
    Read(QueryReadError),
}
impl From<QueryReadError> for OperationsQueryError {
    fn from(value: QueryReadError) -> Self {
        Self::Read(value)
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
        let filters = plan.query.plan.selection.filters;
        let filter_kinds = [
            filters.user_id.is_some(),
            filters.api_key_id.is_some(),
            filters.physical_model_id.is_some(),
            filters.primary_model_id.is_some(),
            filters.logical_model_id.is_some(),
            filters.provider_id.is_some(),
            filters.channel_api.is_some(),
            filters.protocol.is_some(),
            filters.operation.is_some(),
            filters.status.is_some(),
            filters.response_mode.is_some(),
            filters.source.is_some(),
            filters.failure_category.is_some(),
        ]
        .into_iter()
        .enumerate()
        .fold(0_u32, |mask, (index, present)| {
            mask | (u32::from(present) << index)
        });
        crate::service::performance_log::trace::describe_query(
            u64::try_from(plan.query.plan.current.span_ms()).ok(),
            filter_kinds,
            u32::try_from(plan.query.page.limit).ok(),
        );
        let owner = Arc::clone(self);
        self.read_statistics(move || async move {
            let snapshot = StatisticsRepository::operations_facts_snapshot(
                owner.database(),
                plan.query.clone(),
            )
            .await
            .map_err(|e| e.to_string())?;
            crate::service::performance_log::trace::describe_rows(
                snapshot.models.items.len() as u64
            );
            let _serialization =
                cyder_database::runtime::observation::DatabaseObservationScope::phase(
                    cyder_database::runtime::observation::DatabaseObservationPhase::SourceAssembly,
                );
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
        let owner = Arc::clone(self);
        self.read_statistics(move || async move {
            let snapshot = StatisticsRepository::operations_facts_options(owner.database(), query)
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
        service::metrics::{QueryReadTestGate, current_test_database},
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
    async fn legacy_management_reads_share_fact_admission_and_never_reuse_results() {
        let database = current_test_database("legacy-management-admission.sqlite").await;
        let metrics = Arc::new(MetricsService::new(
            database.runtime(),
            MetricsConfig::default(),
        ));
        let gate = QueryReadTestGate::new();
        metrics.set_statistics_query_test_gate(Some(gate.clone()));
        let mut reads = Vec::new();
        for kind in 0..4 {
            let owner = metrics.clone();
            reads.push(tokio::spawn(async move {
                match kind {
                    0 => {
                        owner.management_overview().await.unwrap();
                    }
                    1 => {
                        owner.management_dashboard(0, 1).await.unwrap();
                    }
                    2 => {
                        owner.provider_runtime(0, 1).await.unwrap();
                    }
                    _ => {
                        owner.usage_metrics(0, 1).await.unwrap();
                    }
                }
            }));
        }
        tokio::time::timeout(Duration::from_secs(2), async {
            while metrics.statistics_query_test_snapshot() != (4, 2) || gate.entered() != 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        gate.release();
        tokio::time::timeout(Duration::from_secs(2), async {
            while gate.entered() != 4 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        gate.release();
        for read in reads {
            read.await.unwrap();
        }
        metrics.set_statistics_query_test_gate(None);
        assert_eq!(metrics.statistics_query_test_started(), 4);
        for _ in 0..2 {
            metrics.request_stats(0, 1).await.unwrap();
        }
        assert_eq!(metrics.statistics_query_test_started(), 6);
        metrics.close_query_reads();
        assert!(matches!(
            metrics.management_overview().await,
            Err(super::super::MetricsError::ReadBusy)
        ));
        database.runtime().close_and_drain().await;
    }

    #[tokio::test]
    async fn every_operations_page_and_options_read_uses_its_own_shared_admission_slot() {
        let database = current_test_database("operations-shared-adapter.sqlite").await;
        let metrics = Arc::new(MetricsService::new(
            database.runtime(),
            MetricsConfig::default(),
        ));
        let mut connection =
            cyder_database::test_support::SqliteFixtureConnection::connect(database.database_url())
                .unwrap();
        let received = connection
            .get_result::<Received>("SELECT received_at FROM request_record WHERE record_id=1001")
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
        let expected = StatisticsRepository::operations_facts_snapshot(&database, expected_query)
            .await
            .unwrap();
        assert!(expected.current.totals.totals.requests.total().unwrap() > 0);
        let gate = QueryReadTestGate::new();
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
        tokio::time::timeout(Duration::from_secs(1), async {
            while metrics.statistics_query_test_snapshot() != (3, 2) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let owner = metrics.clone();
        let other = tokio::spawn(async move {
            owner
                .read_statistics(|| async { Ok(serde_json::json!({"safe":true})) })
                .await
                .unwrap()
        });
        tokio::task::yield_now().await;
        assert_eq!(
            gate.entered(),
            2,
            "each independent page holds one slot and queued options wait"
        );
        gate.release();
        gate.release();
        let a = pages.remove(0).await.unwrap();
        let b = pages.remove(0).await.unwrap();
        assert!(
            !Arc::ptr_eq(&a, &b),
            "equal requests never share a computed result"
        );
        assert_eq!(
            a["current"]["totals"]["requests"]["total"],
            expected
                .current
                .totals
                .totals
                .requests
                .total()
                .unwrap()
                .to_string()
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
            while gate.entered() != 4 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        gate.release();
        assert_eq!(other.await.unwrap()["safe"], true);
        assert_eq!(metrics.statistics_query_test_snapshot().1, 0);
        metrics.set_statistics_query_test_gate(None);
        database.runtime().close_and_drain().await;
    }
}
