use std::{collections::HashMap, sync::Arc};

use chrono::Utc;
use cyder_database::{
    error::PersistenceError,
    query_v2::{
        QueryV2Repository, RequestCostComponentV2, RequestCostLineV2, RequestCreditSettlementV2,
        RequestCursorV2, RequestDiagnosticV2, RequestImageResultV2, RequestListFiltersV2,
        RequestNumberedPageV2, RequestPageV2, RequestReadBoundaryV2, RequestSummaryV2,
        RequestUsageQuantityV2, RequestUsdProjectionV3, RequestWalletDebitV1,
    },
    request_artifact::{PersistedRequestArtifactV4, RequestArtifactV4Repository},
    runtime::DatabaseRuntime,
    user::UserRepository,
};
use cyder_domain::{
    channel::{ChannelApiId, ChannelType},
    enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamProtocol,
    },
    logical_model::{RequestedModelNamespace, RequestedModelVariant},
    request_evidence::{
        ArtifactKindV4, TransformAction, TransformFailureOrigin, TransformProjectionOutcome,
        TransformReasonCode, TransformSegmentV3,
    },
    statistics::{operations::*, quality::QualityFailureCategory},
};
use serde::Serialize;

mod artifact;

pub(crate) use artifact::{RequestArtifactAccessOpenError, RequestArtifactListView};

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
    pub stream_mode: Option<RequestStreamMode>,
    pub downstream_protocol: Option<DownstreamProtocol>,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub upstream_protocol_is_null: Option<bool>,
    pub terminal_stage: Option<ExecutionStage>,
    pub visibility: Option<ResponseVisibility>,
    pub error_code: Option<ProxyErrorCode>,
    pub received_at_from: Option<i64>,
    pub received_at_to: Option<i64>,
    pub total_duration_ms_min: Option<i64>,
    pub total_duration_ms_max: Option<i64>,
    pub known_token_lower_bound_min: Option<i64>,
    pub known_token_lower_bound_max: Option<i64>,
    pub transform_outcome: Option<TransformProjectionOutcome>,
    pub transform_segment: Option<TransformSegmentV3>,
    pub transform_issue_outcome: Option<TransformProjectionOutcome>,
    pub transform_action: Option<TransformAction>,
    pub transform_reason_code: Option<TransformReasonCode>,
    pub transform_failure_origin: Option<TransformFailureOrigin>,
    pub transform_failure_origin_is_null: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestRecordSourceFilter {
    Standard,
    AdminDiagnostic,
}

impl RequestRecordListFiltersInput {
    fn has_unsupported_filter(&self) -> bool {
        self.stream_mode.is_some()
            || self.upstream_protocol.is_some()
            || self.upstream_protocol_is_null.is_some()
            || self.terminal_stage.is_some()
    }

    fn into_v2(self) -> RequestListFiltersV2 {
        let operations = (self.view.is_some()
            || self.grouping.is_some()
            || self.group.is_some()
            || self.primary_model_id.is_some()
            || self.response_mode.is_some()
            || self.source.is_some()
            || self.failure_category.is_some())
        .then(
            || cyder_database::statistics::StatisticsOperationsRecordSelection {
                selection: OperationsSelection {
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
                },
                group: self.group,
            },
        );
        let legacy = operations.is_none();
        RequestListFiltersV2 {
            operations,
            request_source: self.request_source.map(|value| match value {
                RequestRecordSourceFilter::Standard => "STANDARD".to_string(),
                RequestRecordSourceFilter::AdminDiagnostic => "ADMIN_DIAGNOSTIC".to_string(),
            }),
            request_id: self.request_id,
            client_request_id: self.client_request_id,
            api_key_id: self.api_key_id.filter(|_| legacy),
            user_id: self.user_id.filter(|_| legacy),
            provider_id: self.provider_id.filter(|_| legacy),
            model_id: self.model_id.filter(|_| legacy),
            channel_type: self.channel_type.map(|value| value.as_str().to_string()),
            api_id: self
                .api_id
                .filter(|_| legacy)
                .map(|value| value.as_str().to_string()),
            provider_credential_id: self.provider_credential_id,
            logical_model_id: self.logical_model_id.filter(|_| legacy),
            requested_model_namespace: self.requested_model_namespace.map(|value| match value {
                RequestedModelNamespace::Direct => "PHYSICAL".into(),
                RequestedModelNamespace::Logical => "LOGICAL".into(),
                RequestedModelNamespace::Unknown => "__UNKNOWN__".into(),
            }),
            requested_model_variant: self.requested_model_variant.map(|value| match value {
                RequestedModelVariant::Base => "BASE".into(),
                RequestedModelVariant::Suffix => "SUFFIX".into(),
                RequestedModelVariant::Unknown => "__UNKNOWN__".into(),
            }),
            operation: self
                .operation
                .filter(|_| legacy)
                .map(|value| value.as_str().to_string()),
            status: self
                .status
                .filter(|_| legacy)
                .map(|value| value.as_str().to_string()),
            downstream_protocol: self.downstream_protocol.filter(|_| legacy).map(
                |value| match value {
                    DownstreamProtocol::Openai => "OPENAI".into(),
                    DownstreamProtocol::Responses => "RESPONSES".into(),
                    DownstreamProtocol::Anthropic => "ANTHROPIC".into(),
                    DownstreamProtocol::Gemini => "GEMINI".into(),
                },
            ),
            visibility: self.visibility.map(|value| value.as_str().to_string()),
            error_code: self.error_code.map(|value| value.as_str().to_string()),
            received_at_from: self.received_at_from,
            received_at_to: self.received_at_to,
            total_duration_ms_min: self.total_duration_ms_min,
            total_duration_ms_max: self.total_duration_ms_max,
            known_token_lower_bound_min: self.known_token_lower_bound_min,
            known_token_lower_bound_max: self.known_token_lower_bound_max,
            transform_outcome: self
                .transform_outcome
                .map(|value| value.as_str().to_string()),
            transform_segment: self.transform_segment.map(|value| match value {
                TransformSegmentV3::Request => "REQUEST".into(),
                TransformSegmentV3::NonStreamResponse => "RESPONSE".into(),
                TransformSegmentV3::StreamResponse => "STREAM_RESPONSE".into(),
            }),
            transform_issue_outcome: self
                .transform_issue_outcome
                .map(|value| value.as_str().to_string()),
            transform_action: self
                .transform_action
                .map(|value| value.as_str().to_ascii_uppercase()),
            transform_reason_code: self
                .transform_reason_code
                .map(|value| value.as_str().to_ascii_uppercase()),
            transform_failure_origin: self
                .transform_failure_origin
                .map(|value| value.as_str().to_ascii_uppercase()),
            transform_failure_origin_is_null: self.transform_failure_origin_is_null,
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
    items: Vec<ManagerRequestSummary>,
    next_cursor: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
    total: Option<i64>,
    snapshot_at: Option<i64>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
struct ManagerRequestSummary {
    #[serde(flatten)]
    request: RequestSummaryV2,
    user_id: i64,
    user_name: String,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestRecordDetailView {
    #[serde(flatten)]
    request: ManagerRequestSummary,
    usage_quantities: Vec<RequestUsageQuantityV2>,
    image_results: Vec<RequestImageResultV2>,
    cost_components: Vec<RequestCostComponentV2>,
    cost_lines: Vec<RequestCostLineV2>,
    credit_settlement: Option<RequestCreditSettlementV2>,
    wallet_debit: Option<RequestWalletDebitV1>,
    valuation_usd: Option<RequestUsdProjectionV3>,
    wallet_usd: Option<RequestUsdProjectionV3>,
    diagnostics: Vec<RequestDiagnosticV2>,
    sensitive_content: Option<cyder_domain::sensitive_content::SensitiveContentSummaryV1>,
}

#[derive(Serialize, Debug, PartialEq, Eq)]
pub(crate) struct RequestDiagnosticTimelineView {
    diagnostics_schema_version: u16,
    request_id: String,
    events: Vec<RequestDiagnosticV2>,
}

pub struct RequestRecordReadService {
    database: Arc<DatabaseRuntime>,
    operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
}

impl RequestRecordReadService {
    pub(crate) fn new(
        database: Arc<DatabaseRuntime>,
        operation_audit: Arc<crate::service::operation_audit::OperationAuditService>,
    ) -> Self {
        Self {
            database,
            operation_audit,
        }
    }

    async fn with_user_attribution(
        &self,
        items: Vec<RequestSummaryV2>,
    ) -> Result<Vec<ManagerRequestSummary>, RequestRecordReadError> {
        let ids = items.iter().map(|item| item.record_id).collect::<Vec<_>>();
        let attributions = UserRepository::request_attributions(&self.database, &ids).await?;
        let mut by_record = attributions
            .into_iter()
            .map(|item| (item.record_id, item))
            .collect::<HashMap<_, _>>();
        items
            .into_iter()
            .map(|request| {
                let user = by_record.remove(&request.record_id).ok_or_else(|| {
                    RequestRecordReadError::Persistence(PersistenceError::DatabaseFatal(Some(
                        format!("request {} has no User attribution", request.record_id),
                    )))
                })?;
                Ok(ManagerRequestSummary {
                    request,
                    user_id: user.user_id,
                    user_name: user.nickname,
                })
            })
            .collect()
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
        if input.filters.has_unsupported_filter() {
            return Err(RequestRecordReadError::InvalidInput(Some(
                "the requested legacy record filter is not part of the R10.2 query contract".into(),
            )));
        }
        let numbered =
            input.page.is_some() || input.page_size.is_some() || input.snapshot_at.is_some();
        if numbered {
            if input.cursor.is_some() || input.limit.is_some() {
                return Err(RequestRecordReadError::InvalidInput(Some(
                    "numbered pagination cannot be combined with cursor pagination".into(),
                )));
            }
            let RequestNumberedPageV2 {
                items,
                page,
                page_size,
                total,
                snapshot_at,
            } = QueryV2Repository::list_requests_numbered(
                &self.database,
                input.filters.into_v2(),
                input
                    .snapshot_at
                    .unwrap_or_else(|| Utc::now().timestamp_millis().max(0)),
                input.page.unwrap_or(1),
                input.page_size.unwrap_or(50),
            )
            .await?;
            return Ok(RequestRecordListView {
                items: self.with_user_attribution(items).await?,
                next_cursor: None,
                page: Some(page),
                page_size: Some(page_size),
                total: Some(total),
                snapshot_at: Some(snapshot_at),
            });
        }
        let mut filters_without_request_id = input.filters.clone();
        let request_id = filters_without_request_id.request_id.take();
        if let Some(request_id) = request_id
            && filters_without_request_id == RequestRecordListFiltersInput::default()
        {
            let item = QueryV2Repository::get_request(&self.database, request_id).await?;
            return Ok(RequestRecordListView {
                snapshot_at: Some(item.received_at),
                items: self.with_user_attribution(vec![item]).await?,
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
        let Some(cutoff) = QueryV2Repository::capture_request_boundary(&self.database).await?
        else {
            return Ok(RequestRecordListView {
                items: Vec::new(),
                next_cursor: None,
                page: None,
                page_size: None,
                total: Some(0),
                snapshot_at: input.snapshot_at,
            });
        };
        let after = input.cursor.as_deref().map(parse_cursor).transpose()?;
        let RequestPageV2 { items, next } = QueryV2Repository::list_requests(
            &self.database,
            RequestReadBoundaryV2 { cutoff, after },
            input.limit.unwrap_or(50),
        )
        .await?;
        Ok(RequestRecordListView {
            snapshot_at: Some(cutoff.received_at),
            next_cursor: next.map(format_cursor),
            items: self.with_user_attribution(items).await?,
            page: None,
            page_size: None,
            total: None,
        })
    }

    pub(crate) async fn get(
        &self,
        request_id: &str,
    ) -> Result<RequestRecordDetailView, RequestRecordReadError> {
        Box::pin(async move {
            let request =
                QueryV2Repository::get_request(&self.database, request_id.to_owned()).await?;
            let (
                usage_quantities,
                image_results,
                cost_components,
                cost_lines,
                credit_settlement,
                wallet_debit,
                valuation_usd,
                wallet_usd,
                diagnostics,
                sensitive_content,
            ) = tokio::try_join!(
                QueryV2Repository::load_usage_quantities(&self.database, request.record_id),
                QueryV2Repository::load_image_results(&self.database, request.record_id),
                QueryV2Repository::load_cost_components(&self.database, request.record_id),
                QueryV2Repository::load_cost_lines(&self.database, request.record_id),
                QueryV2Repository::load_credit_settlement(&self.database, request.record_id),
                QueryV2Repository::load_wallet_debit(&self.database, request.record_id),
                QueryV2Repository::load_usd_projection(
                    &self.database,
                    request.record_id,
                    "VALUATION"
                ),
                QueryV2Repository::load_usd_projection(
                    &self.database,
                    request.record_id,
                    "WALLET_DEBIT"
                ),
                QueryV2Repository::load_diagnostics(&self.database, request.record_id),
                crate::service::request_evidence::sensitive_content::load_summary(
                    &self.database,
                    request_id.to_owned()
                ),
            )?;
            let mut projected = self.with_user_attribution(vec![request]).await?;
            Ok(RequestRecordDetailView {
                request: projected.remove(0),
                usage_quantities,
                image_results,
                cost_components,
                cost_lines,
                credit_settlement,
                wallet_debit,
                valuation_usd,
                wallet_usd,
                diagnostics,
                sensitive_content,
            })
        })
        .await
    }

    pub(crate) async fn diagnostics(
        &self,
        request_id: &str,
    ) -> Result<RequestDiagnosticTimelineView, RequestRecordReadError> {
        let request = QueryV2Repository::get_request(&self.database, request_id.to_owned()).await?;
        let events = QueryV2Repository::load_diagnostics(&self.database, request.record_id).await?;
        Ok(RequestDiagnosticTimelineView {
            diagnostics_schema_version: 17,
            request_id: request_id.to_owned(),
            events,
        })
    }

    pub(crate) async fn artifacts(
        &self,
        request_id: &str,
    ) -> Result<RequestArtifactListView, RequestArtifactListReadError> {
        let mut context =
            RequestArtifactV4Repository::get_record_context(&self.database, request_id)
                .await
                .map_err(|error| match error {
                    PersistenceError::NotFound(_) => RequestArtifactListReadError::RecordNotFound,
                    _ => RequestArtifactListReadError::StorageUnavailable,
                })?;
        context
            .artifacts
            .sort_by_key(|artifact| artifact.initial_manifest.artifact_kind().canonical_order());
        Ok(RequestArtifactListView::from_context(request_id, context))
    }

    pub(crate) async fn artifact(
        &self,
        request_id: &str,
        artifact_kind: ArtifactKindV4,
    ) -> Result<PersistedRequestArtifactV4, RequestArtifactContentReadError> {
        let context = RequestArtifactV4Repository::get_record_context(&self.database, request_id)
            .await
            .map_err(|error| match error {
                PersistenceError::NotFound(_) => RequestArtifactContentReadError::RecordNotFound,
                _ => RequestArtifactContentReadError::StorageUnavailable,
            })?;
        let artifact = context
            .artifacts
            .into_iter()
            .find(|artifact| artifact.initial_manifest.artifact_kind() == artifact_kind)
            .ok_or(RequestArtifactContentReadError::StageNotFormed {
                operation: context.operation,
                actual_response_mode: context.actual_response_mode,
                downstream_http_status: context.downstream_http_status,
            })?;
        if artifact.initial_manifest.capture_outcome()
            == cyder_domain::request_evidence::ArtifactCaptureOutcomeV4::Failed
        {
            return Err(RequestArtifactContentReadError::CaptureFailed);
        }
        Ok(artifact)
    }
}

fn parse_cursor(value: &str) -> Result<RequestCursorV2, RequestRecordReadError> {
    let (received_at, record_id) = value.split_once(':').ok_or_else(|| {
        RequestRecordReadError::InvalidInput(Some("invalid request cursor".into()))
    })?;
    Ok(RequestCursorV2 {
        received_at: received_at.parse().map_err(|_| {
            RequestRecordReadError::InvalidInput(Some("invalid request cursor".into()))
        })?,
        record_id: record_id.parse().map_err(|_| {
            RequestRecordReadError::InvalidInput(Some("invalid request cursor".into()))
        })?,
    })
}

fn format_cursor(value: RequestCursorV2) -> String {
    format!("{}:{}", value.received_at, value.record_id)
}
