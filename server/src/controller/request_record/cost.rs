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

impl From<CostFactAdminError> for CostFactHttpError {
    fn from(error: CostFactAdminError) -> Self {
        if error.is_request_not_found() {
            Self::not_found(error.to_string())
        } else {
            Self::internal()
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
) -> Result<HttpResult<CostFactView>, CostFactHttpError> {
    if raw_query.is_some_and(|query| !query.is_empty()) {
        return Err(CostFactHttpError::validation(
            "cost-facts does not accept query parameters",
        ));
    }
    let request_id = RequestRecordId::parse(&request_id)
        .map_err(|error| CostFactHttpError::validation(error.to_string()))?;
    let view = app_state
        .admin()
        .cost_fact
        .get(request_id.as_str())
        .await
        .map_err(CostFactHttpError::from)?;
    Ok(HttpResult::new(view))
}
