use std::sync::Arc;

use chrono::Utc;
use cyder_database::{
    error::PersistenceError,
    query::{
        RequestCursor, RequestDetailView, RequestDiagnosticFacts, RequestFilters,
        RequestNumberedPage, RequestPage, RequestQueryRepository, RequestSummary,
    },
    request_artifact::{PersistedRequestArtifact, RequestArtifactRepository},
    runtime::DatabaseRuntime,
};
use cyder_domain::{
    channel::{ChannelApiId, ChannelType},
    enums::{
        ActualResponseMode, DownstreamProtocol, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, ResponseVisibility,
    },
    logical_model::{RequestedModelNamespace, RequestedModelVariant},
    request_evidence::ArtifactKind,
    statistics::{operations::*, quality::QualityFailureCategory},
};
use serde::Serialize;

mod artifact;

pub(crate) use artifact::RequestArtifactListView;

#[derive(Debug, thiserror::Error)]
pub enum RequestRecordReadError {
    #[error("RequestRecord read persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error("RequestRecord read input is invalid")]
    InvalidInput(Option<String>),
    #[error("RequestRecord query capacity exceeded")]
    QueryBusy,
    #[error("RequestRecord query timed out")]
    QueryTimeout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RequestArtifactListReadError {
    #[error("RequestRecord was not found")]
    RecordNotFound,
    #[error("Request Artifact metadata storage is unavailable")]
    StorageUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RequestArtifactContentReadError {
    #[error("RequestRecord was not found")]
    RecordNotFound,
    #[error("Request Artifact stage was not formed")]
    StageNotFormed {
        operation: RequestOperation,
        actual_response_mode: ActualResponseMode,
        downstream_http_status: Option<i32>,
    },
    #[error("Request Artifact capture failed")]
    CaptureFailed,
    #[error("Request Artifact metadata storage is unavailable")]
    StorageUnavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestRecordListFiltersInput {
    pub view: Option<OperationsView>,
    pub grouping: Option<OperationsGrouping>,
    pub group: Option<OperationsGroup>,
    pub primary_model_id: Option<i64>,
    pub response_mode: Option<ActualResponseMode>,
    pub source: Option<OperationsTrafficSource>,
    pub failure_category: Option<QualityFailureCategory>,
    pub request_source: Option<RequestRecordSourceFilter>,
    pub request_transform_status: Option<cyder_domain::request_evidence::facts::TransformStatus>,
    pub response_transform_status: Option<cyder_domain::request_evidence::facts::TransformStatus>,
    pub request_id: Option<String>,
    pub client_request_id: Option<String>,
    pub user_id: Option<i64>,
    pub api_key_id: Option<i64>,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub channel_type: Option<ChannelType>,
    pub api_id: Option<ChannelApiId>,
    pub provider_credential_id: Option<i64>,
    pub logical_model_id: Option<i64>,
    pub requested_model_namespace: Option<RequestedModelNamespace>,
    pub requested_model_variant: Option<RequestedModelVariant>,
    pub operation: Option<RequestOperation>,
    pub status: Option<RequestRecordStatus>,
    pub downstream_protocol: Option<DownstreamProtocol>,
    pub visibility: Option<ResponseVisibility>,
    pub error_code: Option<ProxyErrorCode>,
    pub received_at_from: Option<i64>,
    pub received_at_to: Option<i64>,
    pub total_duration_ms_min: Option<i64>,
    pub total_duration_ms_max: Option<i64>,
    pub money_metric: Option<OperationsMoneyMetric>,
    pub has_tool: Option<bool>,
    pub tool_model_id: Option<i64>,
    pub has_pricing_adjustment: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestRecordSourceFilter {
    Standard,
    AdminDiagnostic,
}

impl RequestRecordListFiltersInput {
    fn into_native(self) -> RequestFilters {
        let operations = (self.view.is_some()
            || self.grouping.is_some()
            || self.group.is_some()
            || self.primary_model_id.is_some()
            || self.response_mode.is_some()
            || self.source.is_some()
            || self.failure_category.is_some())
        .then(|| OperationsSelection {
            view: self.view.unwrap_or_default(),
            grouping: self.grouping.unwrap_or_default(),
            money_metric: OperationsMoneyMetric::Valuation,
            filters: OperationsFilters {
                user_id: self.user_id,
                api_key_id: self.api_key_id,
                physical_model_id: self.model_id,
                primary_model_id: self.primary_model_id,
                logical_model_id: self.logical_model_id,
                provider_id: self.provider_id,
                channel_api: self.api_id,
                protocol: self.downstream_protocol,
                operation: self.operation,
                status: self.status,
                response_mode: self.response_mode,
                source: self.source,
                failure_category: self.failure_category,
            },
        });
        let direct = operations.is_none();
        RequestFilters {
            personal_owner: None,
            operations,
            group: self.group,
            request_source: self.request_source.map(|v| match v {
                RequestRecordSourceFilter::Standard => "STANDARD".into(),
                RequestRecordSourceFilter::AdminDiagnostic => "ADMIN_DIAGNOSTIC".into(),
            }),
            request_transform_status: self
                .request_transform_status
                .map(|value| value.as_str().into()),
            response_transform_status: self
                .response_transform_status
                .map(|value| value.as_str().into()),
            request_id: self.request_id,
            client_request_id: self.client_request_id,
            user_id: self.user_id.filter(|_| direct),
            api_key_id: self.api_key_id.filter(|_| direct),
            provider_id: self.provider_id.filter(|_| direct),
            model_id: self.model_id.filter(|_| direct),
            channel_type: self.channel_type.map(|v| v.as_str().into()),
            api_id: self.api_id.filter(|_| direct).map(|v| v.as_str().into()),
            provider_credential_id: self.provider_credential_id,
            logical_model_id: self.logical_model_id.filter(|_| direct),
            requested_model_namespace: self.requested_model_namespace.map(|v| v.as_str().into()),
            requested_model_variant: self.requested_model_variant.map(|v| v.as_str().into()),
            operation: self.operation.filter(|_| direct).map(|v| v.as_str().into()),
            status: self.status.filter(|_| direct).map(|v| v.as_str().into()),
            downstream_protocol: self
                .downstream_protocol
                .filter(|_| direct)
                .map(|v| match v {
                    DownstreamProtocol::Openai => "OPENAI".into(),
                    DownstreamProtocol::Responses => "RESPONSES".into(),
                    DownstreamProtocol::Anthropic => "ANTHROPIC".into(),
                    DownstreamProtocol::Gemini => "GEMINI".into(),
                }),
            visibility: self.visibility.map(|v| v.as_str().into()),
            error_code: self.error_code.map(|v| v.as_str().into()),
            received_at_from: self.received_at_from,
            received_at_to: self.received_at_to,
            total_duration_ms_min: self.total_duration_ms_min,
            total_duration_ms_max: self.total_duration_ms_max,
            money_metric: self.money_metric.unwrap_or_default(),
            has_tool: self.has_tool,
            tool_model_id: self.tool_model_id,
            has_pricing_adjustment: self.has_pricing_adjustment,
        }
    }
}

#[derive(Debug, Default)]
pub struct RequestRecordListInput {
    pub filters: RequestRecordListFiltersInput,
    pub cursor: Option<String>,
    pub limit: Option<i64>,
    pub page: Option<i64>,
    pub page_size: Option<i64>,
    pub snapshot_at: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestRecordListView {
    items: Vec<RequestSummary>,
    next_cursor: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
    total: Option<i64>,
    snapshot_at: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct RequestDiagnosticCostExemption {
    tool_ordinal: Option<u32>,
    reason: cyder_domain::model_diagnostics::DiagnosticCostExemption,
}

fn diagnostic_cost_exemptions(request: &RequestDetailView) -> Vec<RequestDiagnosticCostExemption> {
    use cyder_domain::model_diagnostics::DiagnosticCostExemption as Exemption;
    if request.summary.diagnostic_actor.is_none()
        || request.summary.record.api_key_id.is_some()
        || request
            .summary
            .record
            .upstream_request_sent_after_ms
            .is_none()
    {
        return Vec::new();
    }
    let primary = request.history.primary.as_ref().map(|owner| {
        (
            None,
            owner,
            request.summary.data.primary_cost_status.as_str(),
        )
    });
    let tools = request
        .tools
        .iter()
        .zip(&request.history.tools)
        .filter_map(|(tool, history)| {
            history.owner.as_ref().map(|owner| {
                (
                    Some(history.tool_ordinal),
                    owner,
                    tool.summary.cost_status.as_str(),
                )
            })
        });
    primary
        .into_iter()
        .chain(tools)
        .filter_map(|(tool_ordinal, owner, status)| {
            (status == "NOT_BILLABLE").then(|| RequestDiagnosticCostExemption {
                tool_ordinal,
                reason: if owner.accounting_mode.includes_cost() {
                    Exemption::NoEffectiveRateCard
                } else {
                    Exemption::CostDisabled
                },
            })
        })
        .collect()
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestRecordDetailView {
    #[serde(flatten)]
    request: RequestDetailView,
    diagnostic_cost_exemptions: Vec<RequestDiagnosticCostExemption>,
    sensitive_content: Option<cyder_domain::sensitive_content::SensitiveContentSummary>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestDiagnosticsView {
    #[serde(flatten)]
    facts: RequestDiagnosticFacts,
    sensitive_content: Option<cyder_domain::sensitive_content::SensitiveContentSummary>,
}

pub struct RequestRecordReadService {
    database: Arc<DatabaseRuntime>,
}

impl RequestRecordReadService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self { database }
    }

    pub(crate) async fn list(
        &self,
        input: RequestRecordListInput,
    ) -> Result<RequestRecordListView, RequestRecordReadError> {
        let filters = &input.filters;
        let kinds = [
            filters.user_id.is_some(),
            filters.api_key_id.is_some(),
            filters.provider_id.is_some(),
            filters.model_id.is_some(),
            filters.logical_model_id.is_some(),
            filters.status.is_some(),
            filters.operation.is_some(),
            filters.received_at_from.is_some(),
            filters.received_at_to.is_some(),
            filters.group.is_some(),
            filters.source.is_some(),
            filters.failure_category.is_some(),
            input.cursor.is_some(),
        ]
        .into_iter()
        .enumerate()
        .fold(0_u32, |mask, (index, present)| {
            mask | (u32::from(present) << index)
        });
        crate::service::performance_log::trace::describe_query(
            filters
                .received_at_to
                .zip(filters.received_at_from)
                .and_then(|(end, start)| end.checked_sub(start))
                .and_then(|span| u64::try_from(span).ok()),
            kinds,
            u32::try_from(input.page_size.or(input.limit).unwrap_or(50)).ok(),
        );
        let result = Box::pin(self.list_inner(input)).await;
        if let Ok(view) = &result {
            crate::service::performance_log::trace::describe_rows(view.items.len() as u64);
        }
        result
    }

    async fn list_inner(
        &self,
        input: RequestRecordListInput,
    ) -> Result<RequestRecordListView, RequestRecordReadError> {
        let numbered =
            input.page.is_some() || input.page_size.is_some() || input.snapshot_at.is_some();
        if numbered {
            if input.cursor.is_some() || input.limit.is_some() {
                return Err(RequestRecordReadError::InvalidInput(Some(
                    "numbered pagination cannot be combined with cursor pagination".into(),
                )));
            }
            let RequestNumberedPage {
                items,
                page,
                page_size,
                total,
                snapshot_at,
            } = RequestQueryRepository::list_numbered(
                &self.database,
                input.filters.into_native(),
                input
                    .snapshot_at
                    .unwrap_or_else(|| Utc::now().timestamp_millis().max(0)),
                input.page.unwrap_or(1),
                input.page_size.unwrap_or(50),
            )
            .await?;
            return Ok(RequestRecordListView {
                items,
                next_cursor: None,
                page: Some(page),
                page_size: Some(page_size),
                total: Some(total),
                snapshot_at: Some(snapshot_at),
            });
        }
        let mut without_id = input.filters.clone();
        let id = without_id.request_id.take();
        if let Some(id) = id
            && without_id == RequestRecordListFiltersInput::default()
        {
            let request = RequestQueryRepository::get_request(&self.database, id).await?;
            return Ok(RequestRecordListView {
                snapshot_at: Some(request.record.received_at),
                items: vec![request],
                next_cursor: None,
                page: None,
                page_size: None,
                total: Some(1),
            });
        }
        if input.filters != RequestRecordListFiltersInput::default() {
            return Err(RequestRecordReadError::InvalidInput(Some(
                "record filters require numbered pagination".into(),
            )));
        }
        let Some(cutoff) = RequestQueryRepository::capture_boundary(&self.database).await? else {
            return Ok(RequestRecordListView {
                items: vec![],
                next_cursor: None,
                page: None,
                page_size: None,
                total: Some(0),
                snapshot_at: input.snapshot_at,
            });
        };
        let after = input.cursor.as_deref().map(parse_cursor).transpose()?;
        let RequestPage { items, next, .. } = RequestQueryRepository::list_cursor(
            &self.database,
            RequestFilters::default(),
            // Cursor pagination keeps its existing root-tuple boundary.
            i64::MAX,
            after,
            Some(cutoff),
            input.limit.unwrap_or(50),
        )
        .await?;
        Ok(RequestRecordListView {
            items,
            next_cursor: next.map(format_cursor),
            page: None,
            page_size: None,
            total: None,
            snapshot_at: Some(cutoff.received_at),
        })
    }
    pub(crate) async fn get(
        &self,
        request_id: &str,
    ) -> Result<RequestRecordDetailView, RequestRecordReadError> {
        let request =
            RequestQueryRepository::get_detail(&self.database, request_id.to_owned()).await?;
        let sensitive_content = crate::service::request_evidence::sensitive_content::load_summary(
            &self.database,
            request_id.to_owned(),
        )
        .await?;
        Ok(RequestRecordDetailView {
            diagnostic_cost_exemptions: diagnostic_cost_exemptions(&request),
            request,
            sensitive_content,
        })
    }
    pub(crate) async fn diagnostics(
        &self,
        request_id: &str,
    ) -> Result<RequestDiagnosticsView, RequestRecordReadError> {
        let facts =
            RequestQueryRepository::get_diagnostics(&self.database, request_id.to_owned()).await?;
        let sensitive_content = crate::service::request_evidence::sensitive_content::load_summary(
            &self.database,
            request_id.to_owned(),
        )
        .await?;
        Ok(RequestDiagnosticsView {
            facts,
            sensitive_content,
        })
    }
    pub(crate) async fn artifacts(
        &self,
        request_id: &str,
    ) -> Result<RequestArtifactListView, RequestArtifactListReadError> {
        let mut context = RequestArtifactRepository::get_record_context(&self.database, request_id)
            .await
            .map_err(|error| match error {
                PersistenceError::NotFound(_) => RequestArtifactListReadError::RecordNotFound,
                _ => RequestArtifactListReadError::StorageUnavailable,
            })?;
        context
            .artifacts
            .sort_by_key(|artifact| artifact.metadata.artifact_kind.canonical_order());
        Ok(RequestArtifactListView::from_context(request_id, context))
    }

    pub(crate) async fn artifact(
        &self,
        request_id: &str,
        artifact_kind: ArtifactKind,
    ) -> Result<PersistedRequestArtifact, RequestArtifactContentReadError> {
        let context = RequestArtifactRepository::get_record_context(&self.database, request_id)
            .await
            .map_err(|error| match error {
                PersistenceError::NotFound(_) => RequestArtifactContentReadError::RecordNotFound,
                _ => RequestArtifactContentReadError::StorageUnavailable,
            })?;
        let artifact = context
            .artifacts
            .into_iter()
            .find(|artifact| artifact.metadata.artifact_kind == artifact_kind)
            .ok_or(RequestArtifactContentReadError::StageNotFormed {
                operation: context.operation,
                actual_response_mode: context.actual_response_mode,
                downstream_http_status: context.downstream_http_status,
            })?;
        if artifact.metadata.capture_outcome()
            == cyder_domain::request_evidence::ArtifactCaptureOutcome::Failed
        {
            return Err(RequestArtifactContentReadError::CaptureFailed);
        }
        Ok(artifact)
    }
}

fn parse_cursor(value: &str) -> Result<RequestCursor, RequestRecordReadError> {
    let (received_at, record_id) = value.split_once(':').ok_or_else(|| {
        RequestRecordReadError::InvalidInput(Some("invalid request cursor".into()))
    })?;
    Ok(RequestCursor {
        received_at: received_at.parse().map_err(|_| {
            RequestRecordReadError::InvalidInput(Some("invalid request cursor".into()))
        })?,
        record_id: record_id.parse().map_err(|_| {
            RequestRecordReadError::InvalidInput(Some("invalid request cursor".into()))
        })?,
    })
}

fn format_cursor(value: RequestCursor) -> String {
    format!("{}:{}", value.received_at, value.record_id)
}
