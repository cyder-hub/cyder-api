use super::*;
use cyder_domain::{
    enums::ActualResponseMode,
    statistics::{operations::*, quality::QualityFailureCategory},
};

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum RecordGroupKind {
    Physical,
    Logical,
    PhysicalDirect,
    Unknown,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum RequestSourceQuery {
    Standard,
    AdminDiagnostic,
}

#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct RequestRecordQueryParams {
    view: Option<OperationsView>,
    grouping: Option<OperationsGrouping>,
    group_kind: Option<RecordGroupKind>,
    #[serde(default, deserialize_with = "historical_key_id")]
    group_id: Option<i64>,
    #[serde(default, deserialize_with = "historical_key_id")]
    primary_model_id: Option<i64>,
    response_mode: Option<ActualResponseMode>,
    source: Option<OperationsTrafficSource>,
    failure_category: Option<QualityFailureCategory>,
    request_source: Option<RequestSourceQuery>,
    request_id: Option<String>,
    client_request_id: Option<String>,
    user_id: Option<i64>,
    #[serde(default, deserialize_with = "historical_key_id")]
    api_key_id: Option<i64>,
    provider_id: Option<i64>,
    model_id: Option<i64>,
    channel_type: Option<cyder_domain::channel::ChannelType>,
    api_id: Option<cyder_domain::channel::ChannelApiId>,
    provider_credential_id: Option<i64>,
    logical_model_id: Option<i64>,
    requested_model_namespace: Option<RequestedModelNamespace>,
    requested_model_variant: Option<RequestedModelVariant>,
    operation: Option<RequestOperation>,
    status: Option<RequestRecordStatus>,
    stream_mode: Option<RequestStreamMode>,
    downstream_protocol: Option<DownstreamProtocol>,
    upstream_protocol: Option<UpstreamProtocol>,
    upstream_protocol_is_null: Option<bool>,
    terminal_stage: Option<ExecutionStage>,
    visibility: Option<ResponseVisibility>,
    error_code: Option<ProxyErrorCode>,
    received_at_from: Option<i64>,
    received_at_to: Option<i64>,
    total_duration_ms_min: Option<i64>,
    total_duration_ms_max: Option<i64>,
    known_token_lower_bound_min: Option<i64>,
    known_token_lower_bound_max: Option<i64>,
    transform_outcome: Option<TransformProjectionOutcome>,
    transform_segment: Option<TransformSegmentV3>,
    transform_issue_outcome: Option<TransformProjectionOutcome>,
    transform_action: Option<TransformAction>,
    transform_reason_code: Option<TransformReasonCode>,
    transform_failure_origin: Option<TransformFailureOrigin>,
    transform_failure_origin_is_null: Option<bool>,
    cursor: Option<String>,
    limit: Option<i64>,
    page: Option<i64>,
    page_size: Option<i64>,
    snapshot_at: Option<i64>,
}

fn historical_key_id<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<i64>, D::Error> {
    use serde::de::Error;
    Option::<String>::deserialize(deserializer)?
        .map(|text| {
            text.parse::<i64>()
                .ok()
                .filter(|id| *id > 0 && id.to_string() == text)
                .ok_or_else(|| D::Error::custom("expected a canonical positive historical Key ID"))
        })
        .transpose()
}

impl TryFrom<RequestRecordQueryParams> for RequestRecordListInput {
    type Error = ManagerApiError;

    fn try_from(value: RequestRecordQueryParams) -> Result<Self, Self::Error> {
        let group = match (value.group_kind, value.group_id) {
            (None, None) => None,
            (Some(RecordGroupKind::Physical), Some(id)) => Some(OperationsGroup::Physical(id)),
            (Some(RecordGroupKind::Logical), Some(id)) => Some(OperationsGroup::Logical(id)),
            (Some(RecordGroupKind::PhysicalDirect), None) => Some(OperationsGroup::PhysicalDirect),
            (Some(RecordGroupKind::Unknown), None) => Some(OperationsGroup::Unknown),
            _ => {
                return Err(ManagerApiError::ParamInvalid(Some(
                    "group kind and identity do not match".into(),
                )));
            }
        };
        let request_id = value
            .request_id
            .map(|request_id| {
                RequestRecordId::parse(&request_id)
                    .map(|request_id| request_id.as_str().to_string())
                    .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))
            })
            .transpose()?;
        Ok(Self {
            filters: RequestRecordListFiltersInput {
                view: value.view,
                grouping: value.grouping,
                group,
                primary_model_id: value.primary_model_id,
                response_mode: value.response_mode,
                source: value.source,
                failure_category: value.failure_category,
                request_source: value.request_source.map(|source| match source {
                    RequestSourceQuery::Standard => RequestRecordSourceFilter::Standard,
                    RequestSourceQuery::AdminDiagnostic => {
                        RequestRecordSourceFilter::AdminDiagnostic
                    }
                }),
                request_id,
                client_request_id: value.client_request_id,
                user_id: value.user_id,
                api_key_id: value.api_key_id,
                provider_id: value.provider_id,
                model_id: value.model_id,
                channel_type: value.channel_type,
                api_id: value.api_id,
                provider_credential_id: value.provider_credential_id,
                logical_model_id: value.logical_model_id,
                requested_model_namespace: value.requested_model_namespace,
                requested_model_variant: value.requested_model_variant,
                operation: value.operation,
                status: value.status,
                stream_mode: value.stream_mode,
                downstream_protocol: value.downstream_protocol,
                upstream_protocol: value.upstream_protocol,
                upstream_protocol_is_null: value.upstream_protocol_is_null,
                terminal_stage: value.terminal_stage,
                visibility: value.visibility,
                error_code: value.error_code,
                received_at_from: value.received_at_from,
                received_at_to: value.received_at_to,
                total_duration_ms_min: value.total_duration_ms_min,
                total_duration_ms_max: value.total_duration_ms_max,
                known_token_lower_bound_min: value.known_token_lower_bound_min,
                known_token_lower_bound_max: value.known_token_lower_bound_max,
                transform_outcome: value.transform_outcome,
                transform_segment: value.transform_segment,
                transform_issue_outcome: value.transform_issue_outcome,
                transform_action: value.transform_action,
                transform_reason_code: value.transform_reason_code,
                transform_failure_origin: value.transform_failure_origin,
                transform_failure_origin_is_null: value.transform_failure_origin_is_null,
            },
            cursor: value.cursor,
            limit: value.limit,
            page: value.page,
            page_size: value.page_size,
            snapshot_at: value.snapshot_at,
        })
    }
}

pub(super) async fn list_request_records(
    State(app_state): State<std::sync::Arc<AppState>>,
    query: Result<Query<RequestRecordQueryParams>, QueryRejection>,
) -> Result<HttpResult<serde_json::Value>, ManagerApiError> {
    let Query(params) = query.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid query parameters: {error}")))
    })?;
    let input = params.try_into()?;
    let source = app_state.clone();
    let view = app_state
        .metrics()
        .read_record(move || {
            Box::pin(async move { source.admin().request_record.list(input).await })
        })
        .await?;
    Ok(HttpResult::new(view))
}

pub(super) async fn get_request_record(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
) -> Result<HttpResult<serde_json::Value>, ManagerApiError> {
    let request_id = RequestRecordId::parse(&request_id)
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    let source = app_state.clone();
    let view = app_state
        .metrics()
        .read_record(move || {
            Box::pin(async move { source.admin().request_record.get(request_id.as_str()).await })
        })
        .await?;
    Ok(HttpResult::new(view))
}
