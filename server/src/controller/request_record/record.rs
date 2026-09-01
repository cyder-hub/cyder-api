use super::*;

#[derive(Deserialize, Debug, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct RequestRecordQueryParams {
    request_id: Option<String>,
    client_request_id: Option<String>,
    api_key_id: Option<i64>,
    provider_id: Option<i64>,
    model_id: Option<i64>,
    source_id: Option<i64>,
    provider_key_id: Option<i64>,
    logical_model_id: Option<i64>,
    requested_model_namespace: Option<RequestedModelNamespace>,
    requested_model_variant: Option<RequestedModelVariant>,
    operation: Option<RequestOperation>,
    status: Option<RequestRecordStatus>,
    stream_mode: Option<RequestStreamMode>,
    downstream_protocol: Option<DownstreamProtocol>,
    upstream_protocol: Option<UpstreamProtocol>,
    terminal_stage: Option<ExecutionStage>,
    visibility: Option<ResponseVisibility>,
    error_code: Option<ProxyErrorCode>,
    received_at_from: Option<i64>,
    received_at_to: Option<i64>,
    total_duration_ms_min: Option<i64>,
    total_duration_ms_max: Option<i64>,
    known_token_lower_bound_min: Option<i64>,
    known_token_lower_bound_max: Option<i64>,
    cursor: Option<String>,
    limit: Option<i64>,
}

impl TryFrom<RequestRecordQueryParams> for RequestRecordListInput {
    type Error = ManagerApiError;

    fn try_from(value: RequestRecordQueryParams) -> Result<Self, Self::Error> {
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
                request_id,
                client_request_id: value.client_request_id,
                api_key_id: value.api_key_id,
                provider_id: value.provider_id,
                model_id: value.model_id,
                source_id: value.source_id,
                provider_key_id: value.provider_key_id,
                logical_model_id: value.logical_model_id,
                requested_model_namespace: value.requested_model_namespace,
                requested_model_variant: value.requested_model_variant,
                operation: value.operation,
                status: value.status,
                stream_mode: value.stream_mode,
                downstream_protocol: value.downstream_protocol,
                upstream_protocol: value.upstream_protocol,
                terminal_stage: value.terminal_stage,
                visibility: value.visibility,
                error_code: value.error_code,
                received_at_from: value.received_at_from,
                received_at_to: value.received_at_to,
                total_duration_ms_min: value.total_duration_ms_min,
                total_duration_ms_max: value.total_duration_ms_max,
                known_token_lower_bound_min: value.known_token_lower_bound_min,
                known_token_lower_bound_max: value.known_token_lower_bound_max,
            },
            cursor: value.cursor,
            limit: value.limit,
        })
    }
}

pub(super) async fn list_request_records(
    State(app_state): State<std::sync::Arc<AppState>>,
    query: Result<Query<RequestRecordQueryParams>, QueryRejection>,
) -> Result<HttpResult<RequestRecordListView>, ManagerApiError> {
    let Query(params) = query.map_err(|error| {
        ManagerApiError::ParamInvalid(Some(format!("invalid query parameters: {error}")))
    })?;
    let view = app_state
        .admin()
        .request_record
        .list(params.try_into()?)
        .await?;
    Ok(HttpResult::new(view))
}

pub(super) async fn get_request_record(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
) -> Result<HttpResult<RequestRecordDetailView>, ManagerApiError> {
    let request_id = RequestRecordId::parse(&request_id)
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    let view = app_state
        .admin()
        .request_record
        .get(request_id.as_str())
        .await?;
    Ok(HttpResult::new(view))
}
