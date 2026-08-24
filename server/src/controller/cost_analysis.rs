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
            CostAnalysisFacetsRequest, CostAnalysisFacetsResponse, CostAnalysisQueryRequest,
            CostAnalysisQueryResponse, CostAnalysisRebuildRequest, CostAnalysisRebuildResult,
            CostAnalysisReconciliationRequest, CostAnalysisReconciliationResult,
            CostAnalysisRequestsRequest, CostAnalysisRequestsResponse, CostAnalysisStatus,
            EXPORT_TOO_LARGE_CODE, PROJECTION_UNAVAILABLE_CODE, QUERY_SCOPE_TOO_LARGE_CODE,
            REBUILD_IN_PROGRESS_CODE,
        },
    },
    utils::HttpResult,
};

#[derive(Debug)]
struct CostAnalysisHttpError {
    status: StatusCode,
    code: usize,
    message: String,
}

impl CostAnalysisHttpError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: 1001,
            message: message.into(),
        }
    }

    fn domain(status: StatusCode, code: u16, message: &'static str) -> Self {
        Self {
            status,
            code: usize::from(code),
            message: message.into(),
        }
    }

    fn internal(message: &'static str) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: 1100,
            message: message.into(),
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

impl IntoResponse for CostAnalysisHttpError {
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
            .cost_analysis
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
            .cost_analysis
            .facets(request, app_state.cost_analysis_timezone)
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
            .cost_analysis
            .query(request, app_state.cost_analysis_timezone)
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
            .cost_analysis
            .requests(request, app_state.cost_analysis_timezone)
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
            .cost_analysis
            .export_preview(request, app_state.cost_analysis_timezone)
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
        .cost_analysis
        .export(request, app_state.cost_analysis_timezone)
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
            .cost_analysis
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
            .cost_analysis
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
            .cost_analysis
            .start_rebuild()
            .await
            .map_err(CostAnalysisHttpError::from)?,
    ))
}

pub fn create_cost_analysis_router() -> StateRouter {
    create_state_router().nest(
        "/cost-analysis",
        create_state_router()
            .route("/status", get(status))
            .route("/facets", post(facets))
            .route("/query", post(query))
            .route("/requests", post(requests))
            .route("/export/preview", post(export_preview))
            .route("/export", post(export))
            .route("/reconciliation/preview", post(reconciliation_preview))
            .route("/reconciliation/run", post(reconciliation_run))
            .route("/rebuild", post(rebuild))
            .method_not_allowed_fallback(|| async { StatusCode::NOT_FOUND }),
    )
}

#[cfg(test)]
mod tests {
    use std::{net::SocketAddr, sync::Arc};

    use axum::{
        body::{Body, to_bytes},
        extract::ConnectInfo,
        http::{Method, Request, StatusCode, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::{
        config::ClientIdentityConfig,
        controller::create_manager_router,
        database::TestDatabase,
        ingress::client_identity::ClientIdentityResolver,
        service::app_state::{AppState, create_test_app_state},
    };

    use super::*;

    async fn send(
        app_state: &Arc<AppState>,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let response = send_response(app_state, method, uri, body).await;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = serde_json::from_slice(&bytes)
            .unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        (status, body)
    }

    async fn send_response(
        app_state: &Arc<AppState>,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(
                body.map(|value| Body::from(serde_json::to_vec(&value).unwrap()))
                    .unwrap_or_else(Body::empty),
            )
            .unwrap();
        create_cost_analysis_router()
            .with_state(Arc::clone(app_state))
            .oneshot(request)
            .await
            .unwrap()
    }

    fn scope() -> Value {
        json!({
            "range": {"start_time": 1, "end_time": 2},
            "timezone": "UTC",
            "filters": {}
        })
    }

    #[tokio::test]
    async fn nine_routes_have_strict_methods_json_and_csv_contracts() {
        let database =
            TestDatabase::new_sqlite_default("r75-cost-analysis-controller.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let (status_code, status_body) =
            send(&app_state, Method::GET, "/cost-analysis/status", None).await;
        assert_eq!(status_code, StatusCode::OK);
        assert_eq!(status_body["code"], 0);

        for (path, body) in [
            ("/cost-analysis/facets", json!({"scope": scope()})),
            (
                "/cost-analysis/query",
                json!({"scope": scope(), "interval": "DAY", "top_n": 5}),
            ),
            (
                "/cost-analysis/requests",
                json!({"scope": scope(), "cursor": null, "limit": 50}),
            ),
            (
                "/cost-analysis/reconciliation/preview",
                json!({"range": {"start_time": 1, "end_time": 2}, "limit": 1}),
            ),
            (
                "/cost-analysis/reconciliation/run",
                json!({"range": {"start_time": 1, "end_time": 2}, "limit": 1}),
            ),
        ] {
            let (status, body) = send(&app_state, Method::POST, path, Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
            assert_eq!(body["code"], 0, "{path}: {body}");
        }

        let (wrong_method, _) = send(&app_state, Method::GET, "/cost-analysis/query", None).await;
        assert_eq!(wrong_method, StatusCode::NOT_FOUND);

        let (preview_status, preview) = send(
            &app_state,
            Method::POST,
            "/cost-analysis/export/preview",
            Some(json!({"scope": scope()})),
        )
        .await;
        assert_eq!(preview_status, StatusCode::OK, "{preview}");
        assert_eq!(preview["data"]["exact_row_count"], 0);
        assert_eq!(preview["data"]["contains_sensitive_metadata"], true);
        let fingerprint = preview["data"]["filter_fingerprint"]
            .as_str()
            .unwrap()
            .to_string();
        let response = send_response(
            &app_state,
            Method::POST,
            "/cost-analysis/export",
            Some(json!({
                "scope": scope(),
                "filter_fingerprint": fingerprint,
            })),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/csv; charset=utf-8"
        );
        assert!(
            response
                .headers()
                .get(header::CONTENT_DISPOSITION)
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("attachment; filename=\"cyder-cost-analysis-")
        );
        let declared_length = response
            .headers()
            .get(header::CONTENT_LENGTH)
            .unwrap()
            .to_str()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let csv = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(csv.len(), declared_length);
        assert!(csv.starts_with(b"request_id,cost_event_at_ms,cost_event_at_utc,"));

        let (mismatch_status, mismatch) = send(
            &app_state,
            Method::POST,
            "/cost-analysis/export",
            Some(json!({
                "scope": scope(),
                "filter_fingerprint": "scope-was-mutated",
            })),
        )
        .await;
        assert_eq!(mismatch_status, StatusCode::BAD_REQUEST);
        assert_eq!(mismatch["code"], 1001);
        let (mutation_status, mutation) = send(
            &app_state,
            Method::POST,
            "/cost-analysis/export",
            Some(json!({
                "scope": {
                    "range": {"start_time": 1, "end_time": 2},
                    "timezone": "UTC",
                    "filters": {"provider_id": 99}
                },
                "filter_fingerprint": preview["data"]["filter_fingerprint"],
            })),
        )
        .await;
        assert_eq!(mutation_status, StatusCode::BAD_REQUEST);
        assert_eq!(mutation["code"], 1001);
        let (wrong_export_method, _) =
            send(&app_state, Method::GET, "/cost-analysis/export", None).await;
        assert_eq!(wrong_export_method, StatusCode::NOT_FOUND);

        let (unknown, body) = send(
            &app_state,
            Method::POST,
            "/cost-analysis/facets",
            Some(json!({"scope": scope(), "workspace_id": 1})),
        )
        .await;
        assert_eq!(unknown, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], 1001);
        let (rebuild_unknown, rebuild_body) = send(
            &app_state,
            Method::POST,
            "/cost-analysis/rebuild",
            Some(json!({"force": true})),
        )
        .await;
        assert_eq!(rebuild_unknown, StatusCode::BAD_REQUEST);
        assert_eq!(rebuild_body["code"], 1001);
        let (export_unknown, export_unknown_body) = send(
            &app_state,
            Method::POST,
            "/cost-analysis/export/preview",
            Some(json!({"scope": scope(), "raw_payload": true})),
        )
        .await;
        assert_eq!(export_unknown, StatusCode::BAD_REQUEST);
        assert_eq!(export_unknown_body["code"], 1001);
    }

    #[tokio::test]
    async fn export_releases_single_database_connection_before_body_and_cancel_cleans_tempfile() {
        let database = TestDatabase::new_sqlite(
            "r75-cost-analysis-export-release.sqlite",
            1,
            crate::config::DatabaseIoConfig::default(),
        )
        .await;
        let app_state = create_test_app_state(database).await;
        let preview_request: CostAnalysisExportPreviewRequest =
            serde_json::from_value(json!({"scope": scope()})).unwrap();
        let preview = app_state
            .cost_analysis
            .export_preview(preview_request, app_state.cost_analysis_timezone)
            .await
            .unwrap();
        let export_request: CostAnalysisExportRequest = serde_json::from_value(json!({
            "scope": scope(),
            "filter_fingerprint": preview.filter_fingerprint,
        }))
        .unwrap();
        let export = app_state
            .cost_analysis
            .export(export_request, app_state.cost_analysis_timezone)
            .await
            .unwrap();
        let path = export.path().to_path_buf();
        assert!(path.exists());

        tokio::time::timeout(
            std::time::Duration::from_millis(250),
            app_state.cost_analysis.status(),
        )
        .await
        .expect("the only database connection must be released before the first body byte")
        .unwrap();

        let response = export_response(export).unwrap();
        assert!(path.exists());
        drop(response);
        assert!(
            !path.exists(),
            "cancelled body must remove its temporary file"
        );
    }

    #[tokio::test]
    async fn manager_route_requires_access_auth_and_always_sets_no_store() {
        let database = TestDatabase::new_sqlite_default("r75-cost-analysis-auth.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let tokens = app_state
            .admin
            .auth
            .bootstrap("cost analysis controller auth password")
            .await
            .unwrap();
        let mut request = Request::builder()
            .method(Method::GET)
            .uri("/manager/api/cost-analysis/status")
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_200))));
        let response = create_manager_router(
            Arc::clone(&app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        )
        .with_state(Arc::clone(&app_state))
        .oneshot(request)
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1431);

        let mut request = Request::builder()
            .method(Method::GET)
            .uri("/manager/api/cost-analysis/status")
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", tokens.access_token),
            )
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_200))));
        let response = create_manager_router(
            Arc::clone(&app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        )
        .with_state(Arc::clone(&app_state))
        .oneshot(request)
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );

        let preview_request: CostAnalysisExportPreviewRequest =
            serde_json::from_value(json!({"scope": scope()})).unwrap();
        let preview = app_state
            .cost_analysis
            .export_preview(preview_request, app_state.cost_analysis_timezone)
            .await
            .unwrap();
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/manager/api/cost-analysis/export")
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", tokens.access_token),
            )
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                serde_json::to_vec(&json!({
                    "scope": scope(),
                    "filter_fingerprint": preview.filter_fingerprint,
                }))
                .unwrap(),
            ))
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 31_200))));
        let response = create_manager_router(
            Arc::clone(&app_state),
            Arc::new(ClientIdentityResolver::new(&ClientIdentityConfig::default())),
        )
        .with_state(app_state)
        .oneshot(request)
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        assert_eq!(
            response.headers().get(header::CONTENT_TYPE).unwrap(),
            "text/csv; charset=utf-8"
        );
    }

    #[tokio::test]
    async fn cost_analysis_error_status_code_and_safe_message_contract_is_stable() {
        let cases = [
            (
                CostAnalysisError::InvalidRequest("invalid timezone".into()),
                StatusCode::BAD_REQUEST,
                1001,
                "invalid timezone",
            ),
            (
                CostAnalysisError::QueryScopeTooLarge,
                StatusCode::UNPROCESSABLE_ENTITY,
                1517,
                "QUERY_SCOPE_TOO_LARGE",
            ),
            (
                CostAnalysisError::ProjectionUnavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                1518,
                "COST_ANALYSIS_PROJECTION_UNAVAILABLE",
            ),
            (
                CostAnalysisError::ExportTooLarge,
                StatusCode::UNPROCESSABLE_ENTITY,
                1519,
                "EXPORT_SCOPE_TOO_LARGE",
            ),
            (
                CostAnalysisError::RebuildInProgress,
                StatusCode::CONFLICT,
                1520,
                "COST_ANALYSIS_REBUILD_IN_PROGRESS",
            ),
            (
                CostAnalysisError::AmountOutOfRange,
                StatusCode::UNPROCESSABLE_ENTITY,
                1521,
                "COST_ANALYSIS_AMOUNT_OUT_OF_RANGE",
            ),
            (
                CostAnalysisError::ProjectionIntegrity,
                StatusCode::INTERNAL_SERVER_ERROR,
                1100,
                "Cost analysis projection integrity check failed",
            ),
            (
                CostAnalysisError::Storage,
                StatusCode::INTERNAL_SERVER_ERROR,
                1100,
                "Cost analysis operation failed",
            ),
        ];
        for (error, expected_status, expected_code, expected_message) in cases {
            let response = CostAnalysisHttpError::from(error).into_response();
            assert_eq!(response.status(), expected_status);
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["code"], expected_code);
            assert_eq!(body["msg"], expected_message);
            assert!(!body.to_string().contains("postgres://"));
            assert!(!body.to_string().contains("/private/"));
        }
    }

    #[test]
    fn manager_cost_analysis_openapi_matches_all_routes_dtos_errors_and_no_store() {
        let document: serde_yaml::Value = serde_yaml::from_str(include_str!(
            "../../../docs/openapi/manager-cost-analysis.openapi.yaml"
        ))
        .expect("manager Cost Analysis OpenAPI should parse");
        assert_eq!(document["openapi"].as_str(), Some("3.1.0"));
        assert_eq!(document["info"]["version"].as_str(), Some("1.0.0-pre.1"));
        assert_eq!(
            document["x-cyder-default-cache-control"].as_str(),
            Some("no-store")
        );
        let expected_operations = [
            (
                "/ai/manager/api/cost-analysis/status",
                "get",
                Vec::<u64>::new(),
            ),
            (
                "/ai/manager/api/cost-analysis/facets",
                "post",
                vec![1517, 1518, 1521],
            ),
            (
                "/ai/manager/api/cost-analysis/query",
                "post",
                vec![1517, 1518, 1521],
            ),
            (
                "/ai/manager/api/cost-analysis/requests",
                "post",
                vec![1518, 1521],
            ),
            (
                "/ai/manager/api/cost-analysis/export/preview",
                "post",
                vec![1518],
            ),
            (
                "/ai/manager/api/cost-analysis/export",
                "post",
                vec![1518, 1519],
            ),
            (
                "/ai/manager/api/cost-analysis/reconciliation/preview",
                "post",
                vec![1520],
            ),
            (
                "/ai/manager/api/cost-analysis/reconciliation/run",
                "post",
                vec![1520],
            ),
            ("/ai/manager/api/cost-analysis/rebuild", "post", vec![1520]),
        ];
        let operation_count = document["paths"]
            .as_mapping()
            .unwrap()
            .values()
            .map(|path| {
                path.as_mapping()
                    .unwrap()
                    .keys()
                    .filter_map(serde_yaml::Value::as_str)
                    .filter(|method| matches!(*method, "get" | "post" | "put" | "delete"))
                    .count()
            })
            .sum::<usize>();
        assert_eq!(operation_count, 9);
        for (path, method, expected_domain_codes) in expected_operations {
            let operation = &document["paths"][path][method];
            assert!(operation.is_mapping(), "missing {method} {path}");
            let codes = operation["x-cyder-error-codes"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_u64)
                .collect::<Vec<_>>();
            assert!(codes.contains(&1100), "{method} {path}");
            assert!(codes.contains(&1431), "{method} {path}");
            assert_eq!(
                codes
                    .iter()
                    .copied()
                    .filter(|code| (1517..=1521).contains(code))
                    .collect::<Vec<_>>(),
                expected_domain_codes,
                "{method} {path}",
            );
            let success_ref = operation["responses"]["200"]["$ref"].as_str().unwrap();
            let response_name = success_ref.rsplit('/').next().unwrap();
            assert_eq!(
                document["components"]["responses"][response_name]["headers"]
                    ["Cache-Control"]["$ref"]
                    .as_str(),
                Some("#/components/headers/NoStore"),
            );
        }
        for schema in [
            "CostAnalysisFilter",
            "CostAnalysisScopeRequest",
            "CostAnalysisFacetsRequest",
            "CostAnalysisQueryRequest",
            "CostAnalysisRequestsRequest",
            "CostAnalysisExportPreviewRequest",
            "CostAnalysisExportRequest",
            "CostAnalysisExportPreview",
            "CostAnalysisReconciliationRequest",
            "CostAnalysisRebuildRequest",
            "CostAnalysisStatus",
            "CostAnalysisQueryResponse",
            "CostRequestDetail",
        ] {
            assert_eq!(
                document["components"]["schemas"][schema]["additionalProperties"].as_bool(),
                Some(false),
                "{schema} must be closed",
            );
        }
        assert_eq!(
            document["components"]["schemas"]["ProjectionMode"]["enum"]
                .as_sequence()
                .unwrap()
                .iter()
                .filter_map(serde_yaml::Value::as_str)
                .collect::<Vec<_>>(),
            ["READY", "REBUILDING", "REBUILD_FAILED"],
        );
        assert_eq!(
            document["components"]["schemas"]["RatingStatus"]["enum"]
                .as_sequence()
                .unwrap()
                .len(),
            5,
        );
        assert_eq!(
            document["components"]["schemas"]["GapCode"]["enum"]
                .as_sequence()
                .unwrap()
                .len(),
            14,
        );
        assert_eq!(
            document["components"]["schemas"]["AmountPicos"]["format"].as_str(),
            Some("int64"),
        );
        assert_eq!(
            document["components"]["schemas"]["AmountMicros"]["maximum"].as_u64(),
            Some(9_007_199_254_740_991),
        );

        let json = serde_json::to_value(&document).unwrap();
        assert_local_refs_resolve(&json, &json);
    }

    fn assert_local_refs_resolve(root: &Value, value: &Value) {
        match value {
            Value::Object(object) => {
                if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
                    let pointer = reference
                        .strip_prefix('#')
                        .expect("OpenAPI references must remain document-local");
                    assert!(
                        root.pointer(pointer).is_some(),
                        "unresolved $ref {reference}"
                    );
                }
                for child in object.values() {
                    assert_local_refs_resolve(root, child);
                }
            }
            Value::Array(array) => {
                for child in array {
                    assert_local_refs_resolve(root, child);
                }
            }
            _ => {}
        }
    }
}
