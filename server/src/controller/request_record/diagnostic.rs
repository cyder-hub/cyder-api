use super::*;

pub(super) async fn get_request_record_diagnostics(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<RequestDiagnosticTimelineView>, ManagerApiError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(ManagerApiError::ParamInvalid(Some(
            "diagnostics does not accept query parameters".to_string(),
        )));
    }
    let request_id = RequestRecordId::parse(&request_id)
        .map_err(|error| ManagerApiError::ParamInvalid(Some(error.to_string())))?;
    let view = app_state
        .admin()
        .request_record
        .diagnostics(request_id.as_str())
        .await?;
    Ok(HttpResult::new(view))
}
