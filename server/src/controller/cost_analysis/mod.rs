use std::sync::Arc;

use axum::{
    Json,
    body::{Body, Bytes},
    extract::{State, rejection::JsonRejection},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};

use crate::{
    service::{
        app_state::{AppState, StateRouter, create_state_router},
        cost_analysis::{
            AMOUNT_OUT_OF_RANGE_CODE, CostAnalysisError, CostAnalysisExportFile,
            CostAnalysisExportPreview, CostAnalysisExportPreviewRequest, CostAnalysisExportRequest,
            CostAnalysisFacetsRequest, CostAnalysisFacetsResponse,
            CostAnalysisPeriodSummaryRequest, CostAnalysisPeriodSummaryResponse,
            CostAnalysisQueryRequest, CostAnalysisQueryResponse, CostAnalysisRebuildRequest,
            CostAnalysisRebuildResult, CostAnalysisReconciliationRequest,
            CostAnalysisReconciliationResult, CostAnalysisRequestsRequest,
            CostAnalysisRequestsResponse, CostAnalysisStatus, CostAnalysisUsdBackfillRequest,
            EXPORT_TOO_LARGE_CODE, PROJECTION_UNAVAILABLE_CODE, QUERY_SCOPE_TOO_LARGE_CODE,
            REBUILD_IN_PROGRESS_CODE, USD_BACKFILL_ALREADY_RUNNING_CODE, USD_BACKFILL_NO_WORK_CODE,
            USD_BACKFILL_SHUTTING_DOWN_CODE, UsdBackfillStartError,
        },
    },
    utils::HttpResult,
};

#[derive(Debug)]
struct CostAnalysisHttpError {
    status: StatusCode,
    code: usize,
    message: String,
    data: Option<serde_json::Value>,
}

impl CostAnalysisHttpError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1001,
            message: message.into(),
            data: None,
        }
    }

    fn domain(status: StatusCode, code: u16, message: &'static str) -> Self {
        Self {
            status,
            code: usize::from(code),
            message: message.into(),
            data: None,
        }
    }

    fn domain_with_data(
        status: StatusCode,
        code: u16,
        message: &'static str,
        data: serde_json::Value,
    ) -> Self {
        Self {
            status,
            code: usize::from(code),
            message: message.into(),
            data: Some(data),
        }
    }

    fn internal(message: &'static str) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: message.into(),
            data: None,
        }
    }
}

impl From<CostAnalysisError> for CostAnalysisHttpError {
    fn from(error: CostAnalysisError) -> Self {
        match error {
            CostAnalysisError::InvalidRequest(message) => Self::invalid(message),
            CostAnalysisError::QueryScopeTooLarge => Self::domain(
                StatusCode::UNPROCESSABLE_ENTITY,
                QUERY_SCOPE_TOO_LARGE_CODE,
                "QUERY_SCOPE_TOO_LARGE",
            ),
            CostAnalysisError::ProjectionUnavailable => Self::domain(
                StatusCode::SERVICE_UNAVAILABLE,
                PROJECTION_UNAVAILABLE_CODE,
                "COST_ANALYSIS_PROJECTION_UNAVAILABLE",
            ),
            CostAnalysisError::ExportTooLarge => Self::domain(
                StatusCode::UNPROCESSABLE_ENTITY,
                EXPORT_TOO_LARGE_CODE,
                "EXPORT_SCOPE_TOO_LARGE",
            ),
            CostAnalysisError::RebuildInProgress => Self::domain(
                StatusCode::CONFLICT,
                REBUILD_IN_PROGRESS_CODE,
                "COST_ANALYSIS_REBUILD_IN_PROGRESS",
            ),
            CostAnalysisError::AmountOutOfRange => Self::domain(
                StatusCode::UNPROCESSABLE_ENTITY,
                AMOUNT_OUT_OF_RANGE_CODE,
                "COST_ANALYSIS_AMOUNT_OUT_OF_RANGE",
            ),
            CostAnalysisError::ProjectionIntegrity => {
                crate::error_event!("cost_analysis.manager_projection_integrity_failed");
                Self::internal("Cost analysis projection integrity check failed")
            }
            CostAnalysisError::Storage => {
                crate::error_event!("cost_analysis.manager_storage_failed");
                Self::internal("Cost analysis operation failed")
            }
        }
    }
}

impl From<UsdBackfillStartError> for CostAnalysisHttpError {
    fn from(error: UsdBackfillStartError) -> Self {
        match error {
            UsdBackfillStartError::AlreadyRunning(run) => Self::domain_with_data(
                StatusCode::CONFLICT,
                USD_BACKFILL_ALREADY_RUNNING_CODE,
                "USD_BACKFILL_ALREADY_RUNNING",
                serde_json::to_value(run).unwrap_or_else(|_| serde_json::json!({})),
            ),
            UsdBackfillStartError::NoWork => Self::domain(
                StatusCode::UNPROCESSABLE_ENTITY,
                USD_BACKFILL_NO_WORK_CODE,
                "USD_BACKFILL_NO_WORK",
            ),
            UsdBackfillStartError::ShuttingDown => Self::domain(
                StatusCode::SERVICE_UNAVAILABLE,
                USD_BACKFILL_SHUTTING_DOWN_CODE,
                "USD_BACKFILL_SHUTTING_DOWN",
            ),
            UsdBackfillStartError::Storage(_) => {
                crate::error_event!("cost_analysis.usd_backfill_start_failed");
                Self::internal("USD backfill operation failed")
            }
        }
    }
}

impl IntoResponse for CostAnalysisHttpError {
    fn into_response(self) -> Response {
        let mut body = serde_json::json!({
            "code": self.code,
            "msg": self.message,
        });
        if let Some(data) = self.data {
            body["data"] = data;
        }
        (self.status, Json(body)).into_response()
    }
}

fn json_payload<T>(payload: Result<Json<T>, JsonRejection>) -> Result<T, CostAnalysisHttpError> {
    payload
        .map(|Json(payload)| payload)
        .map_err(|error| CostAnalysisHttpError::invalid(format!("invalid JSON body: {error}")))
}

async fn status(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<CostAnalysisStatus>, CostAnalysisHttpError> {
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .status()
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn facets(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisFacetsRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisFacetsResponse>, CostAnalysisHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .facets(request, app_state.cost_analysis_timezone())
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn query(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisQueryRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisQueryResponse>, CostAnalysisHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .query(request, app_state.cost_analysis_timezone())
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn period_summary(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisPeriodSummaryRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisPeriodSummaryResponse>, CostAnalysisHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .period_summary(request, app_state.cost_analysis_timezone())
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn requests(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisRequestsRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisRequestsResponse>, CostAnalysisHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .requests(request, app_state.cost_analysis_timezone())
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn export_preview(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisExportPreviewRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisExportPreview>, CostAnalysisHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .export_preview(request, app_state.cost_analysis_timezone())
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn export(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisExportRequest>, JsonRejection>,
) -> Result<Response, CostAnalysisHttpError> {
    let request = json_payload(payload)?;
    let export = app_state
        .cost_analysis()
        .export(request, app_state.cost_analysis_timezone())
        .await
        .map_err(CostAnalysisHttpError::from)?;
    export_response(export)
}

fn export_response(export: CostAnalysisExportFile) -> Result<Response, CostAnalysisHttpError> {
    let content_length = export.content_length();
    let content_disposition = HeaderValue::from_str(&format!(
        "attachment; filename=\"{}\"",
        export.download_name()
    ))
    .map_err(|_| CostAnalysisHttpError::internal("Cost analysis export failed"))?;
    let (file, temp_path) = export.into_parts();
    let body = Body::from_stream(async_stream::stream! {
        let _temp_path = temp_path;
        let mut file = tokio::fs::File::from_std(file);
        let mut buffer = vec![0_u8; 64 * 1024];
        loop {
            match tokio::io::AsyncReadExt::read(&mut file, &mut buffer).await {
                Ok(0) => break,
                Ok(read) => yield Ok::<Bytes, std::io::Error>(Bytes::copy_from_slice(&buffer[..read])),
                Err(error) => {
                    yield Err(error);
                    break;
                }
            }
        }
    });
    let mut response = Response::new(body);
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    response
        .headers_mut()
        .insert(header::CONTENT_DISPOSITION, content_disposition);
    response.headers_mut().insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&content_length.to_string())
            .map_err(|_| CostAnalysisHttpError::internal("Cost analysis export failed"))?,
    );
    Ok(response)
}

async fn reconciliation_preview(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisReconciliationRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisReconciliationResult>, CostAnalysisHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .preview_reconciliation(request)
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn reconciliation_run(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisReconciliationRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisReconciliationResult>, CostAnalysisHttpError> {
    let request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .run_reconciliation(request)
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn rebuild(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisRebuildRequest>, JsonRejection>,
) -> Result<HttpResult<CostAnalysisRebuildResult>, CostAnalysisHttpError> {
    let _request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .start_rebuild()
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn usd_backfill_start(
    State(app_state): State<Arc<AppState>>,
    payload: Result<Json<CostAnalysisUsdBackfillRequest>, JsonRejection>,
) -> Result<HttpResult<cyder_database::cost_usd::CostUsdBackfillRun>, CostAnalysisHttpError> {
    let _request = json_payload(payload)?;
    Ok(HttpResult::new(
        app_state
            .start_usd_backfill()
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

async fn usd_backfill_status(
    State(app_state): State<Arc<AppState>>,
) -> Result<HttpResult<Option<cyder_database::cost_usd::CostUsdBackfillRun>>, CostAnalysisHttpError>
{
    Ok(HttpResult::new(
        app_state
            .cost_analysis()
            .usd_backfill_status()
            .await
            .map_err(|_| CostAnalysisHttpError::internal("USD backfill operation failed"))?,
    ))
}

pub(super) fn create_cost_analysis_router() -> StateRouter {
    create_state_router().nest(
        "/cost-analysis",
        create_state_router()
            .route("/status", get(status))
            .route("/facets", post(facets))
            .route("/query", post(query))
            .route("/period-summary", post(period_summary))
            .route("/requests", post(requests))
            .route("/export/preview", post(export_preview))
            .route("/export", post(export))
            .route("/reconciliation/preview", post(reconciliation_preview))
            .route("/reconciliation/run", post(reconciliation_run))
            .route("/rebuild", post(rebuild))
            .route(
                "/usd-backfill",
                post(usd_backfill_start).get(usd_backfill_status),
            )
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}

#[cfg(test)]
mod tests;
