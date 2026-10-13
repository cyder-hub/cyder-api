use super::MetricsError;
use crate::{
    config::{MetricsConfig, QueryReadConfig},
    service::query_read::{QueryReadError, QueryReadExecutor},
};
use cyder_database::{
    query_v2::{ProviderRuntimeV2, RequestStatV2},
    runtime::DatabaseRuntime,
    statistics::StatisticsRepository,
};
use std::{future::Future, sync::Arc};

pub struct MetricsService {
    database: Arc<DatabaseRuntime>,
    config: MetricsConfig,
    query_reads: QueryReadExecutor,
}
impl std::fmt::Debug for MetricsService {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MetricsService")
            .finish_non_exhaustive()
    }
}
impl MetricsService {
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(database: Arc<DatabaseRuntime>, config: MetricsConfig) -> Self {
        Self::new_with_query_read(database, config, QueryReadConfig::default())
    }
    pub(crate) fn new_with_query_read(
        database: Arc<DatabaseRuntime>,
        config: MetricsConfig,
        query_read: QueryReadConfig,
    ) -> Self {
        let query_reads = QueryReadExecutor::new(Arc::clone(&database), query_read.timeout());
        Self {
            database,
            config,
            query_reads,
        }
    }
    pub fn config(&self) -> &MetricsConfig {
        &self.config
    }
    pub(crate) fn database(&self) -> &DatabaseRuntime {
        &self.database
    }
    pub(crate) async fn read_statistics<F, Fut>(
        &self,
        fetch: F,
    ) -> Result<Arc<serde_json::Value>, QueryReadError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<serde_json::Value, String>> + Send + 'static,
    {
        self.query_reads.query(fetch).await
    }

    pub(crate) fn close_query_reads(&self) {
        self.query_reads.close();
    }
    pub(crate) async fn read_personal<T, F, Fut>(
        &self,
        fetch: F,
    ) -> Result<serde_json::Value, crate::service::self_account::SelfAccountError>
    where
        T: serde::Serialize + Send + 'static,
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, crate::service::self_account::SelfAccountError>>
            + Send
            + 'static,
    {
        use crate::service::self_account::SelfAccountError;
        let value = self
            .query_reads
            .query(|| async move {
                Ok(fetch().await.and_then(|v| {
                    serde_json::to_value(v).map_err(|_| SelfAccountError::Unavailable)
                }))
            })
            .await
            .map_err(|e| match e {
                QueryReadError::Busy => SelfAccountError::QueryBusy,
                QueryReadError::Timeout => SelfAccountError::QueryTimeout,
                QueryReadError::Backend(_) => SelfAccountError::Unavailable,
            })?;
        Arc::try_unwrap(value).map_err(|_| SelfAccountError::Unavailable)?
    }

    pub(crate) async fn read_record<T, F, Fut>(
        &self,
        fetch: F,
    ) -> Result<serde_json::Value, crate::service::admin::request_record::RequestRecordReadError>
    where
        T: serde::Serialize + Send + 'static,
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<
                Output = Result<T, crate::service::admin::request_record::RequestRecordReadError>,
            > + Send
            + 'static,
    {
        use crate::service::admin::request_record::RequestRecordReadError;
        let value = self
            .query_reads
            .query(|| async move {
                Ok(Box::pin(fetch()).await.and_then(|v| {
                    serde_json::to_value(v).map_err(|_| {
                        RequestRecordReadError::Persistence(
                            cyder_database::error::PersistenceError::InternalServerError(Some(
                                "record query failed".into(),
                            )),
                        )
                    })
                }))
            })
            .await
            .map_err(|e| match e {
                QueryReadError::Busy => RequestRecordReadError::QueryBusy,
                QueryReadError::Timeout => RequestRecordReadError::QueryTimeout,
                QueryReadError::Backend(_) => RequestRecordReadError::Persistence(
                    cyder_database::error::PersistenceError::InternalServerError(Some(
                        "record query failed".into(),
                    )),
                ),
            })?;
        Arc::try_unwrap(value).map_err(|_| {
            RequestRecordReadError::Persistence(
                cyder_database::error::PersistenceError::InternalServerError(Some(
                    "record query failed".into(),
                )),
            )
        })?
    }
    pub(crate) async fn drain_query_reads_until(&self, deadline: tokio::time::Instant) -> bool {
        self.query_reads.drain_until(deadline).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_statistics_query_test_gate(
        &self,
        gate: Option<Arc<crate::service::query_read::QueryReadTestGate>>,
    ) {
        self.query_reads.set_test_gate(gate);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn statistics_query_test_snapshot(&self) -> (usize, usize) {
        self.query_reads.test_snapshot()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn statistics_query_test_started(&self) -> u64 {
        self.query_reads.test_started()
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn close_statistics_reads_for_test(&self) {
        self.close_query_reads();
    }

    async fn read_facts<T, F, Fut>(&self, fetch: F) -> Result<T, MetricsError>
    where
        T: Clone + Send + Sync + 'static,
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, cyder_database::error::PersistenceError>> + Send + 'static,
    {
        self.query_reads
            .query(|| async move { fetch().await.map_err(|e| e.to_string()) })
            .await
            .map(|v| (*v).clone())
            .map_err(|e| match e {
                QueryReadError::Busy => MetricsError::ReadBusy,
                QueryReadError::Timeout => MetricsError::ReadTimeout,
                QueryReadError::Backend(message) => MetricsError::ReadFailed(message),
            })
    }
    pub async fn management_overview(
        &self,
    ) -> Result<cyder_database::statistics::facts::FactManagementOverview, MetricsError> {
        let db = Arc::clone(&self.database);
        self.read_facts(move || async move {
            StatisticsRepository::management_facts_overview(&db).await
        })
        .await
    }
    pub async fn management_dashboard(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<cyder_database::statistics::facts::FactDashboard, MetricsError> {
        cyder_database::statistics::facts::validate_management_range(from_ms, to_ms)?;
        let db = Arc::clone(&self.database);
        self.read_facts(move || async move {
            StatisticsRepository::management_facts_dashboard(&db, from_ms, to_ms).await
        })
        .await
    }
    pub async fn request_stats(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<RequestStatV2, MetricsError> {
        cyder_database::statistics::facts::validate_management_range(from_ms, to_ms)?;
        let db = Arc::clone(&self.database);
        self.read_facts(move || async move {
            StatisticsRepository::management_facts_requests(&db, from_ms, to_ms).await
        })
        .await
    }
    pub async fn provider_runtime(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<ProviderRuntimeV2>, MetricsError> {
        cyder_database::statistics::facts::validate_management_range(from_ms, to_ms)?;
        let db = Arc::clone(&self.database);
        self.read_facts(move || async move {
            StatisticsRepository::management_facts_providers(&db, from_ms, to_ms).await
        })
        .await
    }
    pub async fn usage_metrics(
        &self,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Vec<cyder_database::statistics::facts::FactUsageMetric>, MetricsError> {
        cyder_database::statistics::facts::validate_management_usage_range(from_ms, to_ms)?;
        let db = Arc::clone(&self.database);
        self.read_facts(move || async move {
            StatisticsRepository::management_facts_usage(&db, from_ms, to_ms).await
        })
        .await
    }
}

#[cfg(test)]
#[path = "current_statistics_tests.rs"]
pub(super) mod current_statistics_tests;

#[cfg(test)]
mod record_admission_tests {
    use super::*;
    #[tokio::test]
    async fn records_personal_and_statistics_share_two_slots_and_preserve_domain_errors() {
        let db = cyder_database::TestDatabase::new_sqlite_default("record-admission.sqlite").await;
        let metrics = Arc::new(MetricsService::new(db.runtime(), MetricsConfig::default()));
        let gate = crate::service::query_read::QueryReadTestGate::new();
        metrics.set_statistics_query_test_gate(Some(gate.clone()));
        let m = metrics.clone();
        let record = tokio::spawn(async move {
            m.read_record(|| async {
                Ok::<_, crate::service::admin::request_record::RequestRecordReadError>(
                    serde_json::json!({"record":1}),
                )
            })
            .await
        });
        let m = metrics.clone();
        let personal = tokio::spawn(async move {
            m.read_personal(|| async {
                Ok::<_, crate::service::self_account::SelfAccountError>(
                    serde_json::json!({"personal":1}),
                )
            })
            .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while gate.entered() < 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let m = metrics.clone();
        let statistics = tokio::spawn(async move {
            m.read_statistics(|| async { Ok(serde_json::json!({"statistics":1})) })
                .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while metrics.statistics_query_test_snapshot().0 < 3 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(gate.entered(), 2);
        assert_eq!(metrics.statistics_query_test_snapshot(), (3, 2));
        gate.release();
        assert_eq!(
            record.await.unwrap().unwrap(),
            serde_json::json!({"record":1})
        );
        assert_eq!(
            personal.await.unwrap().unwrap(),
            serde_json::json!({"personal":1})
        );
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while gate.entered() < 3 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        gate.release();
        assert_eq!(
            *statistics.await.unwrap().unwrap(),
            serde_json::json!({"statistics":1})
        );
        metrics.set_statistics_query_test_gate(None);
        let error = metrics
            .read_record(|| async {
                Err::<serde_json::Value, _>(
                    crate::service::admin::request_record::RequestRecordReadError::InvalidInput(
                        Some("invalid scope".into()),
                    ),
                )
            })
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            crate::service::admin::request_record::RequestRecordReadError::InvalidInput(_)
        ));
        metrics.close_query_reads();
        assert!(
            metrics
                .drain_query_reads_until(
                    tokio::time::Instant::now() + std::time::Duration::from_secs(2)
                )
                .await
        );
        db.runtime().close_and_drain().await;
    }
}
