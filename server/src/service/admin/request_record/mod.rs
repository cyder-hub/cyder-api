use std::sync::Arc;

use {
    cyder_database::{
        error::PersistenceError,
        request_artifact::PersistedRequestArtifactV4,
        request_record::{
            RequestRecordListFilters, RequestRecordListQuery, RequestRecordRepository,
        },
        runtime::DatabaseRuntime,
    },
    cyder_domain::enums::{
        ActualResponseMode, DownstreamProtocol, ExecutionStage, ProxyErrorCode, RequestOperation,
        RequestRecordStatus, RequestStreamMode, ResponseVisibility, UpstreamProtocol,
    },
    cyder_domain::logical_model::{RequestedModelNamespace, RequestedModelVariant},
    cyder_domain::request_evidence::{
        ArtifactCaptureOutcomeV4, ArtifactKindV4, TransformAction, TransformFailureOrigin,
        TransformReasonCode, TransformSegmentV3,
    },
    cyder_domain::transform_diagnostics::{TransformDiagnosticOutcome, TransformIssueOutcome},
};

mod artifact;
pub(crate) mod diagnostic;
mod record;

pub(crate) use artifact::RequestArtifactListView;
pub(crate) use diagnostic::RequestDiagnosticTimelineView;
pub(crate) use record::{RequestRecordDetailView, RequestRecordListView};

#[derive(Debug, thiserror::Error)]
pub enum RequestRecordReadError {
    #[error("RequestRecord read persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error("RequestRecord persisted read model is inconsistent")]
    InvalidPersistedData(Option<String>),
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

#[derive(Debug, Default)]
pub struct RequestRecordListFiltersInput {
    pub request_id: Option<String>,
    pub client_request_id: Option<String>,
    pub api_key_id: Option<i64>,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub source_id: Option<i64>,
    pub provider_key_id: Option<i64>,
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
    pub transform_outcome: Option<TransformDiagnosticOutcome>,
    pub transform_segment: Option<TransformSegmentV3>,
    pub transform_issue_outcome: Option<TransformIssueOutcome>,
    pub transform_action: Option<TransformAction>,
    pub transform_reason_code: Option<TransformReasonCode>,
    pub transform_failure_origin: Option<TransformFailureOrigin>,
    pub transform_failure_origin_is_null: Option<bool>,
}

#[derive(Debug, Default)]
pub struct RequestRecordListInput {
    pub filters: RequestRecordListFiltersInput,
    pub cursor: Option<String>,
    pub limit: Option<i64>,
}

impl From<RequestRecordListInput> for RequestRecordListQuery {
    fn from(input: RequestRecordListInput) -> Self {
        let filters = input.filters;
        Self {
            filters: RequestRecordListFilters {
                request_id: filters.request_id,
                client_request_id: filters.client_request_id,
                api_key_id: filters.api_key_id,
                provider_id: filters.provider_id,
                model_id: filters.model_id,
                source_id: filters.source_id,
                provider_key_id: filters.provider_key_id,
                logical_model_id: filters.logical_model_id,
                requested_model_namespace: filters.requested_model_namespace,
                requested_model_variant: filters.requested_model_variant,
                operation: filters.operation,
                status: filters.status,
                stream_mode: filters.stream_mode,
                downstream_protocol: filters.downstream_protocol,
                upstream_protocol: filters.upstream_protocol,
                upstream_protocol_is_null: filters.upstream_protocol_is_null,
                terminal_stage: filters.terminal_stage,
                visibility: filters.visibility,
                error_code: filters.error_code,
                received_at_from: filters.received_at_from,
                received_at_to: filters.received_at_to,
                total_duration_ms_min: filters.total_duration_ms_min,
                total_duration_ms_max: filters.total_duration_ms_max,
                known_token_lower_bound_min: filters.known_token_lower_bound_min,
                known_token_lower_bound_max: filters.known_token_lower_bound_max,
                transform_outcome: filters.transform_outcome,
                transform_segment: filters.transform_segment,
                transform_issue_outcome: filters.transform_issue_outcome,
                transform_action: filters.transform_action,
                transform_reason_code: filters.transform_reason_code,
                transform_failure_origin: filters.transform_failure_origin,
                transform_failure_origin_is_null: filters.transform_failure_origin_is_null,
            },
            cursor: input.cursor,
            limit: input.limit,
        }
    }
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
        let page = RequestRecordRepository::list(&self.database, input.into()).await?;
        let mut usage_facts = page.usage_facts;
        let existing_logical_model_ids = page.existing_logical_model_ids;
        let items = page
            .items
            .into_iter()
            .map(|row| {
                let usage_fact = usage_facts.remove(&row.record_id());
                let logical_model_exists = row
                    .logical_model_id()
                    .is_some_and(|id| existing_logical_model_ids.contains(&id));
                record::RequestRecordListItemResponse::try_from((
                    row,
                    usage_fact,
                    logical_model_exists,
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RequestRecordListView {
            items,
            next_cursor: page.next_cursor,
        })
    }

    pub(crate) async fn get(
        &self,
        request_id: &str,
    ) -> Result<RequestRecordDetailView, RequestRecordReadError> {
        let (row, usage_fact) =
            RequestRecordRepository::get_with_usage_fact_by_request_id(&self.database, request_id)
                .await?;
        let logical_model_ids = row.logical_model_id.into_iter().collect::<Vec<_>>();
        let existing = RequestRecordRepository::load_existing_logical_model_ids(
            &self.database,
            &logical_model_ids,
        )
        .await?;
        let logical_model_exists = logical_model_ids
            .first()
            .is_some_and(|id| existing.contains(id));
        (row, usage_fact, logical_model_exists).try_into()
    }

    pub(crate) async fn diagnostics(
        &self,
        request_id: &str,
    ) -> Result<RequestDiagnosticTimelineView, RequestRecordReadError> {
        RequestRecordRepository::get_diagnostics_by_request_id(&self.database, request_id)
            .await?
            .try_into()
    }

    pub(crate) async fn artifacts(
        &self,
        request_id: &str,
    ) -> Result<RequestArtifactListView, RequestArtifactListReadError> {
        let mut context =
            RequestRecordRepository::get_artifact_record_context(&self.database, request_id)
                .await
                .map_err(|error| match error {
                    PersistenceError::NotFound(_) => RequestArtifactListReadError::RecordNotFound,
                    _ => RequestArtifactListReadError::StorageUnavailable,
                })?;
        if context.artifacts.len() > ArtifactKindV4::ALL.len() {
            return Err(RequestArtifactListReadError::StorageUnavailable);
        }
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
        let context =
            RequestRecordRepository::get_artifact_record_context(&self.database, request_id)
                .await
                .map_err(|error| match error {
                    PersistenceError::NotFound(_) => {
                        RequestArtifactContentReadError::RecordNotFound
                    }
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
        if artifact.initial_manifest.capture_outcome() == ArtifactCaptureOutcomeV4::Failed {
            return Err(RequestArtifactContentReadError::CaptureFailed);
        }
        Ok(artifact)
    }
}

#[cfg(test)]
mod tests;
