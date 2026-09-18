use std::sync::Arc;

use cyder_database::{
    error::PersistenceError,
    runtime::DatabaseRuntime,
    transform_diagnostics::{
        TransformDiagnosticsGlobalSummary as DatabaseGlobalSummary, TransformDiagnosticsRepository,
        TransformIssueAggregate as DatabaseIssueAggregate,
        TransformOutcomeBucket as DatabaseOutcomeBucket,
        TransformProviderApiDiagnosticsSignal as DatabaseProviderApiSignal,
    },
};
use cyder_domain::{
    enums::{DownstreamProtocol, UpstreamProtocol},
    request_evidence::{
        TransformAction, TransformFailureOrigin, TransformProjectionOutcome, TransformReasonCode,
    },
};
use serde::Serialize;

use crate::service::metrics::provider_runtime::ProviderRuntimeWindow;

#[derive(Debug, thiserror::Error)]
pub enum TransformDiagnosticsAdminError {
    #[error("Transform diagnostics window boundary is invalid")]
    InvalidWindowBoundary,
    #[error("Transform diagnostics persistence operation failed")]
    Persistence(#[from] PersistenceError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TransformDiagnosticsWindow {
    pub window: ProviderRuntimeWindow,
    pub window_start: i64,
    pub window_end: i64,
}

impl TransformDiagnosticsWindow {
    pub fn evaluate(
        window: ProviderRuntimeWindow,
        window_end: i64,
    ) -> Result<Self, TransformDiagnosticsAdminError> {
        let duration_ms = i64::try_from(window.duration_seconds())
            .ok()
            .and_then(|seconds| seconds.checked_mul(1_000))
            .ok_or(TransformDiagnosticsAdminError::InvalidWindowBoundary)?;
        let window_start = window_end
            .checked_sub(duration_ms)
            .filter(|start| *start >= 0)
            .ok_or(TransformDiagnosticsAdminError::InvalidWindowBoundary)?;
        Ok(Self {
            window,
            window_start,
            window_end,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransformOutcomeBucket {
    pub outcome: TransformProjectionOutcome,
    pub request_count: i64,
}

impl From<DatabaseOutcomeBucket> for TransformOutcomeBucket {
    fn from(value: DatabaseOutcomeBucket) -> Self {
        Self {
            outcome: value.outcome,
            request_count: value.request_count,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransformIssueAggregate {
    pub downstream_protocol: DownstreamProtocol,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub outcome: TransformProjectionOutcome,
    pub action: TransformAction,
    pub reason_code: TransformReasonCode,
    pub failure_origin: Option<TransformFailureOrigin>,
    pub affected_request_count: i64,
    pub occurrence_count: i64,
}

impl From<DatabaseIssueAggregate> for TransformIssueAggregate {
    fn from(value: DatabaseIssueAggregate) -> Self {
        Self {
            downstream_protocol: value.downstream_protocol,
            upstream_protocol: value.upstream_protocol,
            outcome: value.outcome,
            action: value.action,
            reason_code: value.reason_code,
            failure_origin: value.failure_origin,
            affected_request_count: value.affected_request_count,
            occurrence_count: value.occurrence_count,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransformDiagnosticsSummary {
    #[serde(flatten)]
    pub evaluated_window: TransformDiagnosticsWindow,
    pub scope_request_count: i64,
    pub classified_request_count: i64,
    pub not_reached_request_count: i64,
    pub attention_request_count: i64,
    pub outcomes: Vec<TransformOutcomeBucket>,
    pub top_issues: Vec<TransformIssueAggregate>,
}

impl TransformDiagnosticsSummary {
    fn from_database(
        evaluated_window: TransformDiagnosticsWindow,
        value: DatabaseGlobalSummary,
    ) -> Self {
        Self {
            evaluated_window,
            scope_request_count: value.scope_request_count,
            classified_request_count: value.classified_request_count,
            not_reached_request_count: value.not_reached_request_count,
            attention_request_count: value.attention_request_count,
            outcomes: value.outcomes.into_iter().map(Into::into).collect(),
            top_issues: value.top_issues.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransformProviderApiDiagnosticsSignal {
    pub provider_id: i64,
    pub channel_api: cyder_domain::channel::ChannelApiIdentity,
    pub scope_request_count: i64,
    pub classified_request_count: i64,
    pub not_reached_request_count: i64,
    pub attention_request_count: i64,
    pub highest_attention_outcome: Option<TransformProjectionOutcome>,
    pub highest_attention_request_count: i64,
}

impl From<DatabaseProviderApiSignal> for TransformProviderApiDiagnosticsSignal {
    fn from(value: DatabaseProviderApiSignal) -> Self {
        Self {
            provider_id: value.provider_id,
            channel_api: value.channel_api,
            scope_request_count: value.scope_request_count,
            classified_request_count: value.classified_request_count,
            not_reached_request_count: value.not_reached_request_count,
            attention_request_count: value.attention_request_count,
            highest_attention_outcome: value.highest_attention_outcome,
            highest_attention_request_count: value.highest_attention_request_count,
        }
    }
}

impl TransformProviderApiDiagnosticsSignal {
    pub fn empty(provider_id: i64, channel_api: cyder_domain::channel::ChannelApiIdentity) -> Self {
        Self {
            provider_id,
            channel_api,
            scope_request_count: 0,
            classified_request_count: 0,
            not_reached_request_count: 0,
            attention_request_count: 0,
            highest_attention_outcome: None,
            highest_attention_request_count: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TransformProviderApiDiagnosticsSnapshot {
    #[serde(flatten)]
    pub evaluated_window: TransformDiagnosticsWindow,
    pub signals: Vec<TransformProviderApiDiagnosticsSignal>,
}

pub struct TransformDiagnosticsAdminService {
    database: Arc<DatabaseRuntime>,
}

impl TransformDiagnosticsAdminService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self { database }
    }

    #[cfg(test)]
    pub(crate) fn database(&self) -> &Arc<DatabaseRuntime> {
        &self.database
    }

    pub async fn global_summary(
        &self,
        window: ProviderRuntimeWindow,
        window_end: i64,
    ) -> Result<TransformDiagnosticsSummary, TransformDiagnosticsAdminError> {
        let evaluated_window = TransformDiagnosticsWindow::evaluate(window, window_end)?;
        let summary = TransformDiagnosticsRepository::global_summary(
            &self.database,
            evaluated_window.window_start,
            evaluated_window.window_end,
        )
        .await
        .map_err(|error| {
            crate::error_event!(
                "transform_diagnostics.global_summary_failed",
                window_start = evaluated_window.window_start,
                window_end = evaluated_window.window_end
            );
            TransformDiagnosticsAdminError::Persistence(error)
        })?;
        Ok(TransformDiagnosticsSummary::from_database(
            evaluated_window,
            summary,
        ))
    }

    pub async fn dashboard_summary(
        &self,
        window_end: i64,
    ) -> Result<TransformDiagnosticsSummary, TransformDiagnosticsAdminError> {
        self.global_summary(ProviderRuntimeWindow::OneHour, window_end)
            .await
    }

    pub async fn provider_api_signals(
        &self,
        window: ProviderRuntimeWindow,
        window_end: i64,
    ) -> Result<TransformProviderApiDiagnosticsSnapshot, TransformDiagnosticsAdminError> {
        let evaluated_window = TransformDiagnosticsWindow::evaluate(window, window_end)?;
        let signals = TransformDiagnosticsRepository::provider_api_signals(
            &self.database,
            evaluated_window.window_start,
            evaluated_window.window_end,
        )
        .await
        .map_err(|error| {
            crate::error_event!(
                "transform_diagnostics.provider_api_signals_failed",
                window_start = evaluated_window.window_start,
                window_end = evaluated_window.window_end
            );
            TransformDiagnosticsAdminError::Persistence(error)
        })?
        .into_iter()
        .map(Into::into)
        .collect();
        Ok(TransformProviderApiDiagnosticsSnapshot {
            evaluated_window,
            signals,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cyder_database::{TestDatabase, error::PersistenceError};

    use super::*;
    use crate::{config::MetricsConfig, service::app_state::create_test_app_state};

    const WINDOWS: [(ProviderRuntimeWindow, i64); 4] = [
        (ProviderRuntimeWindow::FifteenMinutes, 900_000),
        (ProviderRuntimeWindow::OneHour, 3_600_000),
        (ProviderRuntimeWindow::SixHours, 21_600_000),
        (ProviderRuntimeWindow::TwentyFourHours, 86_400_000),
    ];

    #[test]
    fn transform_diagnostics_windows_are_exact_half_open_and_checked() {
        let window_end = 1_700_000_000_123_i64;
        for (window, duration_ms) in WINDOWS {
            let evaluated = TransformDiagnosticsWindow::evaluate(window, window_end).unwrap();
            assert_eq!(evaluated.window, window);
            assert_eq!(evaluated.window_start, window_end - duration_ms);
            assert_eq!(evaluated.window_end, window_end);
            assert_eq!(evaluated.window_end - evaluated.window_start, duration_ms);
        }

        let epoch_boundary =
            TransformDiagnosticsWindow::evaluate(ProviderRuntimeWindow::FifteenMinutes, 900_000)
                .unwrap();
        assert_eq!(epoch_boundary.window_start, 0);
        assert!(matches!(
            TransformDiagnosticsWindow::evaluate(ProviderRuntimeWindow::FifteenMinutes, 899_999,),
            Err(TransformDiagnosticsAdminError::InvalidWindowBoundary)
        ));
        assert!(matches!(
            TransformDiagnosticsWindow::evaluate(ProviderRuntimeWindow::TwentyFourHours, i64::MIN,),
            Err(TransformDiagnosticsAdminError::InvalidWindowBoundary)
        ));
    }

    #[tokio::test]
    async fn transform_diagnostics_dashboard_forces_one_hour_and_serializes_absolute_bounds() {
        let database =
            TestDatabase::new_sqlite_default("r84-admin-transform-dashboard.sqlite").await;
        database.insert_request_record_fixture(84).await;
        let service = TransformDiagnosticsAdminService::new(database.runtime());
        let summary = service.dashboard_summary(3_600_100).await.unwrap();
        assert_eq!(
            summary.evaluated_window.window,
            ProviderRuntimeWindow::OneHour
        );
        assert_eq!(summary.evaluated_window.window_start, 100);
        assert_eq!(summary.evaluated_window.window_end, 3_600_100);
        assert_eq!(summary.scope_request_count, 1);
        assert_eq!(summary.classified_request_count, 0);
        assert_eq!(summary.not_reached_request_count, 1);
        assert_eq!(summary.outcomes.len(), 3);

        let json = serde_json::to_value(summary).unwrap();
        assert_eq!(json["window"], "1h");
        assert_eq!(json["window_start"], 100);
        assert_eq!(json["window_end"], 3_600_100);
        assert!(json["scope_request_count"].is_i64());
    }

    #[tokio::test]
    async fn transform_diagnostics_is_independent_of_metrics_enablement() {
        let database =
            TestDatabase::new_sqlite_default("r84-admin-transform-metrics-off.sqlite").await;
        database.insert_request_record_fixture(85).await;
        let app_state = create_test_app_state(database.clone()).await;
        let app_state = Arc::new((*app_state).clone().with_metrics_config_for_test(
            MetricsConfig {
                enabled: false,
                request_record_query_fallback_enabled: false,
                ..MetricsConfig::default()
            },
        ));
        assert!(!app_state.metrics().config().enabled);
        let summary = app_state
            .admin()
            .transform_diagnostics
            .dashboard_summary(3_600_100)
            .await
            .unwrap();
        assert_eq!(summary.scope_request_count, 1);
        assert_eq!(summary.not_reached_request_count, 1);
    }

    #[tokio::test]
    async fn transform_diagnostics_propagates_database_unavailability() {
        let database =
            TestDatabase::new_sqlite_default("r84-admin-transform-unavailable.sqlite").await;
        let runtime = database.runtime();
        let service = TransformDiagnosticsAdminService::new(Arc::clone(&runtime));
        runtime.close_and_drain().await;
        assert!(matches!(
            service.dashboard_summary(3_600_100).await,
            Err(TransformDiagnosticsAdminError::Persistence(
                PersistenceError::ShuttingDown
            ))
        ));
    }
}
