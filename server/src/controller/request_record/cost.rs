use super::*;

#[derive(Debug)]
pub(super) struct CostFactHttpError {
    status: StatusCode,
    code: usize,
    message: String,
}

impl CostFactHttpError {
    fn validation(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1514,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: 1515,
            message: message.into(),
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: "CostFact operation failed".to_string(),
        }
    }
}

impl IntoResponse for CostFactHttpError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(serde_json::json!({
                "code": self.code,
                "msg": self.message,
            })),
        )
            .into_response()
    }
}

pub(super) async fn get_request_record_cost_facts(
    State(app_state): State<std::sync::Arc<AppState>>,
    Path(request_id): Path<String>,
    RawQuery(raw_query): RawQuery,
) -> Result<HttpResult<serde_json::Value>, Response> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(
            CostFactHttpError::validation("cost-facts does not accept query parameters")
                .into_response(),
        );
    }
    let request_id = RequestRecordId::parse(&request_id)
        .map_err(|error| CostFactHttpError::validation(error.to_string()).into_response())?;
    let source = app_state.clone();
    let view = app_state
        .metrics()
        .read_record(move || async move { source.admin().cost_fact.get(request_id.as_str()).await })
        .await
        .map_err(|error| match error {
            RequestRecordReadError::QueryBusy | RequestRecordReadError::QueryTimeout => {
                ManagerApiError::from(error).into_response()
            }
            RequestRecordReadError::Persistence(
                cyder_database::error::PersistenceError::NotFound(message),
            ) => CostFactHttpError::not_found(
                message.unwrap_or_else(|| "RequestRecord was not found".into()),
            )
            .into_response(),
            _ => CostFactHttpError::internal().into_response(),
        })?;
    Ok(HttpResult::new(view))
}
