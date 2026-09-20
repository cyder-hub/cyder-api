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

use crate::service::metrics::types::ProviderRuntimeWindow;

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
    use super::*;

    #[test]
    fn diagnostic_windows_are_exact_and_checked() {
        let evaluated =
            TransformDiagnosticsWindow::evaluate(ProviderRuntimeWindow::OneHour, 3_600_100)
                .unwrap();
        assert_eq!(evaluated.window_start, 100);
        assert_eq!(evaluated.window_end, 3_600_100);
        assert!(
            TransformDiagnosticsWindow::evaluate(ProviderRuntimeWindow::OneHour, 3_599_999,)
                .is_err()
        );
    }
}
