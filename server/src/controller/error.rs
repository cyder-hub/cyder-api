use axum::{
    Json,
    response::{IntoResponse, Response},
};
use reqwest::StatusCode;
use serde_json::json;

#[derive(Debug)]
pub enum ManagerApiError {
    ParamInvalid(Option<String>),
    DatabaseFatal(Option<String>),
    DatabaseDup(Option<String>),
    NotFound(Option<String>),
    ApiKeySecretUnavailable,
    ProviderApiKeySecretUnavailable,
    ProviderRuntimeRefreshFailed,
    LogicalModelNameConflict {
        name: String,
    },
    LogicalModelRevisionConflict {
        logical_model_id: i64,
        expected_revision: i64,
        actual_revision: i64,
    },
    RuntimeSyncFailed(ManagerRuntimeSyncResource),
    Unauthorized(Option<String>),
    StoreError(Option<String>), // For AppStoreError
    InternalServerError(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRuntimeSyncResource {
    LogicalModel { id: i64, revision: i64 },
    ApiKeyAcl { id: i64, updated_at: i64 },
}

impl From<crate::service::app_state::AppStoreError> for ManagerApiError {
    fn from(err: crate::service::app_state::AppStoreError) -> Self {
        ManagerApiError::StoreError(Some(err.to_string()))
    }
}

impl From<crate::service::admin::auth::AccessCredentialError> for ManagerApiError {
    fn from(error: crate::service::admin::auth::AccessCredentialError) -> Self {
        use crate::service::admin::auth::AccessCredentialError;

        match error {
            AccessCredentialError::EpochMismatchOrUninitialized
            | AccessCredentialError::SessionInvalid => Self::Unauthorized(None),
            AccessCredentialError::Unavailable | AccessCredentialError::SessionUnavailable => {
                Self::StoreError(None)
            }
        }
    }
}

impl From<cyder_database::error::PersistenceError> for ManagerApiError {
    fn from(error: cyder_database::error::PersistenceError) -> Self {
        use cyder_database::error::PersistenceError;

        match error {
            PersistenceError::ParamInvalid(message) => Self::ParamInvalid(message),
            PersistenceError::DatabaseFatal(message) => Self::DatabaseFatal(message),
            PersistenceError::DatabaseDup(message) => Self::DatabaseDup(message),
            PersistenceError::NotFound(message) => Self::NotFound(message),
            PersistenceError::ApiKeySecretUnavailable => Self::ApiKeySecretUnavailable,
            PersistenceError::InternalServerError(message) => Self::InternalServerError(message),
            runtime_error => Self::DatabaseFatal(Some(runtime_error.to_string())),
        }
    }
}

impl From<crate::service::admin::api_key::ApiKeyAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::api_key::ApiKeyAdminError) -> Self {
        use crate::service::admin::api_key::ApiKeyAdminError;

        match error {
            ApiKeyAdminError::Persistence(error) => error.into(),
            ApiKeyAdminError::CreditRuntime(message) => Self::StoreError(message),
            ApiKeyAdminError::SecretUnavailable => Self::ApiKeySecretUnavailable,
            ApiKeyAdminError::Internal(message) => Self::InternalServerError(message),
            ApiKeyAdminError::RuntimeSync { id, updated_at, .. } => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::ApiKeyAcl { id, updated_at })
            }
        }
    }
}

impl From<crate::service::admin::logical_model::LogicalModelAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::logical_model::LogicalModelAdminError) -> Self {
        use crate::service::admin::logical_model::LogicalModelAdminError;
        use cyder_database::logical_model::LogicalModelRepositoryError;

        match error {
            LogicalModelAdminError::Repository(error) => match error {
                LogicalModelRepositoryError::Validation(error) => {
                    Self::ParamInvalid(Some(error.to_string()))
                }
                LogicalModelRepositoryError::NotFound { logical_model_id } => Self::NotFound(Some(
                    format!("Logical Model {logical_model_id} was not found"),
                )),
                LogicalModelRepositoryError::TargetNotFound { target_model_id } => Self::NotFound(
                    Some(format!("physical Model {target_model_id} was not found")),
                ),
                LogicalModelRepositoryError::NameConflict { name } => {
                    Self::LogicalModelNameConflict { name }
                }
                LogicalModelRepositoryError::RevisionConflict {
                    logical_model_id,
                    expected,
                    actual,
                } => Self::LogicalModelRevisionConflict {
                    logical_model_id,
                    expected_revision: expected,
                    actual_revision: actual,
                },
                LogicalModelRepositoryError::Invariant { .. }
                | LogicalModelRepositoryError::Database { .. } => Self::DatabaseFatal(None),
                LogicalModelRepositoryError::Persistence(error) => error.into(),
            },
            LogicalModelAdminError::RuntimeSync { id, revision, .. } => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::LogicalModel { id, revision })
            }
            LogicalModelAdminError::Internal => Self::InternalServerError(None),
        }
    }
}

impl From<crate::service::admin::model::ModelAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::model::ModelAdminError) -> Self {
        use crate::service::admin::model::ModelAdminError;

        match error {
            ModelAdminError::Persistence(error) => error.into(),
            ModelAdminError::Invariant(message) => Self::DatabaseFatal(message),
        }
    }
}

impl From<crate::service::admin::provider::ProviderAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::provider::ProviderAdminError) -> Self {
        use crate::service::admin::provider::ProviderAdminError;

        match error {
            ProviderAdminError::Persistence(error) => error.into(),
            ProviderAdminError::InvalidInput(message) => Self::ParamInvalid(message),
            ProviderAdminError::NotFound(message) => Self::NotFound(message),
            ProviderAdminError::CredentialUnavailable => Self::ProviderApiKeySecretUnavailable,
            ProviderAdminError::RuntimeRefreshFailed => Self::ProviderRuntimeRefreshFailed,
            ProviderAdminError::Invariant(message) => Self::DatabaseFatal(message),
        }
    }
}

impl From<crate::service::admin::request_patch::RequestPatchAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::request_patch::RequestPatchAdminError) -> Self {
        use crate::service::admin::request_patch::RequestPatchAdminError;

        match error {
            RequestPatchAdminError::Persistence(error) => error.into(),
            RequestPatchAdminError::InvalidInput(message) => Self::ParamInvalid(message),
        }
    }
}

impl From<crate::service::admin::request_record::RequestRecordReadError> for ManagerApiError {
    fn from(error: crate::service::admin::request_record::RequestRecordReadError) -> Self {
        use crate::service::admin::request_record::RequestRecordReadError;

        match error {
            RequestRecordReadError::Persistence(error) => error.into(),
            RequestRecordReadError::InvalidPersistedData(message) => {
                Self::InternalServerError(message)
            }
        }
    }
}

impl From<crate::service::metrics::MetricsError> for ManagerApiError {
    fn from(error: crate::service::metrics::MetricsError) -> Self {
        use crate::service::metrics::MetricsError;

        match error {
            MetricsError::Persistence(error) => error.into(),
            MetricsError::InvalidInput(message) => Self::ParamInvalid(message),
        }
    }
}

impl From<crate::service::request_patch::RequestPatchCacheError> for ManagerApiError {
    fn from(error: crate::service::request_patch::RequestPatchCacheError) -> Self {
        use crate::service::request_patch::RequestPatchCacheError;

        match error {
            RequestPatchCacheError::Validation(error) => Self::ParamInvalid(error.into_message()),
            RequestPatchCacheError::InvalidInput(message) => Self::ParamInvalid(message),
        }
    }
}

impl IntoResponse for ManagerApiError {
    fn into_response(self) -> Response {
        match &self {
            ManagerApiError::DatabaseFatal(_) => {
                crate::error_event!("manager.database_operation_failed");
            }
            ManagerApiError::StoreError(_) => {
                crate::error_event!("manager.store_operation_failed");
            }
            ManagerApiError::RuntimeSyncFailed(resource) => {
                crate::error_event!(
                    "manager.runtime_sync_failed",
                    committed = true,
                    resource = runtime_sync_resource_name(resource),
                );
            }
            _ => {}
        }
        match self {
            ManagerApiError::LogicalModelNameConflict { name } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1210,
                        "symbol": "LOGICAL_MODEL_NAME_CONFLICT",
                        "msg": "Logical Model name is already in use",
                        "name": name,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::LogicalModelRevisionConflict {
                logical_model_id,
                expected_revision,
                actual_revision,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1211,
                        "symbol": "LOGICAL_MODEL_REVISION_CONFLICT",
                        "msg": "Logical Model revision is stale",
                        "logical_model_id": logical_model_id,
                        "expected_revision": expected_revision,
                        "actual_revision": actual_revision,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::RuntimeSyncFailed(resource) => {
                let resource = match resource {
                    ManagerRuntimeSyncResource::LogicalModel { id, revision } => json!({
                        "type": "LOGICAL_MODEL",
                        "id": id,
                        "revision": revision,
                    }),
                    ManagerRuntimeSyncResource::ApiKeyAcl { id, updated_at } => json!({
                        "type": "API_KEY_ACL",
                        "id": id,
                        "updated_at": updated_at,
                    }),
                };
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({
                        "code": 1202,
                        "symbol": "RUNTIME_SYNC_FAILED",
                        "msg": "database mutation committed, but the runtime snapshot is fail-closed",
                        "committed": true,
                        "resource": resource,
                    })),
                )
                    .into_response();
            }
            error => return simple_manager_error_response(error),
        }
    }
}

fn runtime_sync_resource_name(resource: &ManagerRuntimeSyncResource) -> &'static str {
    match resource {
        ManagerRuntimeSyncResource::LogicalModel { .. } => "logical_model",
        ManagerRuntimeSyncResource::ApiKeyAcl { .. } => "api_key_acl",
    }
}

fn simple_manager_error_response(error: ManagerApiError) -> Response {
    let (status, error_code, error_message) = match error {
            ManagerApiError::ParamInvalid(msg) => (
                StatusCode::BAD_REQUEST,
                1001,
                msg.unwrap_or("request params invalid".to_string()),
            ),
            ManagerApiError::DatabaseFatal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                1100,
                "database operation failed".to_string(),
            ),
            ManagerApiError::DatabaseDup(msg) => (
                StatusCode::BAD_REQUEST,
                1101,
                msg.unwrap_or("some unique keys have conflicted".to_string()),
            ),
            ManagerApiError::NotFound(msg) => (
                StatusCode::NOT_FOUND,
                1002,
                msg.unwrap_or("data not found".to_string()),
            ),
            ManagerApiError::ApiKeySecretUnavailable => (
                StatusCode::CONFLICT,
                1004,
                "api key secret is unavailable".to_string(),
            ),
            ManagerApiError::ProviderApiKeySecretUnavailable => (
                StatusCode::CONFLICT,
                1005,
                "provider API key secret is unavailable; replace the credential".to_string(),
            ),
            ManagerApiError::ProviderRuntimeRefreshFailed => (
                StatusCode::SERVICE_UNAVAILABLE,
                1201,
                "provider configuration was committed, but runtime refresh failed; the provider is fail-closed"
                    .to_string(),
            ),
            ManagerApiError::LogicalModelNameConflict { .. }
            | ManagerApiError::LogicalModelRevisionConflict { .. }
            | ManagerApiError::RuntimeSyncFailed(_) => {
                unreachable!("structured Manager errors are handled before simple errors")
            }
            ManagerApiError::Unauthorized(msg) => (
                StatusCode::UNAUTHORIZED,
                1003,
                msg.unwrap_or("Unauthorized".to_string()),
            ),
            ManagerApiError::StoreError(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                1200, // New error code category for store errors
                "application cache/store operation failed".to_string(),
            ),
            ManagerApiError::InternalServerError(msg) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                0,
                msg.unwrap_or("internal server error".to_string()),
            ),
        };
    let body = Json(json!({
        "code": error_code,
        "msg": error_message,
    }));
    (status, body).into_response()
}

#[cfg(test)]
mod tests {
    use axum::{body::to_bytes, http::StatusCode, response::IntoResponse};

    use super::{ManagerApiError, ManagerRuntimeSyncResource};
    use cyder_database::error::PersistenceError;

    #[tokio::test]
    async fn manager_api_error_status_and_code_contract_is_stable() {
        let cases = [
            (
                ManagerApiError::ParamInvalid(None),
                StatusCode::BAD_REQUEST,
                1001,
            ),
            (
                ManagerApiError::DatabaseFatal(None),
                StatusCode::INTERNAL_SERVER_ERROR,
                1100,
            ),
            (
                ManagerApiError::DatabaseDup(None),
                StatusCode::BAD_REQUEST,
                1101,
            ),
            (ManagerApiError::NotFound(None), StatusCode::NOT_FOUND, 1002),
            (
                ManagerApiError::ApiKeySecretUnavailable,
                StatusCode::CONFLICT,
                1004,
            ),
            (
                ManagerApiError::ProviderApiKeySecretUnavailable,
                StatusCode::CONFLICT,
                1005,
            ),
            (
                ManagerApiError::ProviderRuntimeRefreshFailed,
                StatusCode::SERVICE_UNAVAILABLE,
                1201,
            ),
            (
                ManagerApiError::Unauthorized(None),
                StatusCode::UNAUTHORIZED,
                1003,
            ),
            (
                ManagerApiError::StoreError(None),
                StatusCode::INTERNAL_SERVER_ERROR,
                1200,
            ),
            (
                ManagerApiError::InternalServerError(None),
                StatusCode::INTERNAL_SERVER_ERROR,
                0,
            ),
        ];

        for (error, expected_status, expected_code) in cases {
            let response = error.into_response();
            assert_eq!(response.status(), expected_status);
            let body = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("manager error response body should read");
            let body: serde_json::Value =
                serde_json::from_slice(&body).expect("manager error response should be JSON");
            assert_eq!(body["code"], expected_code);
            assert!(
                body["msg"]
                    .as_str()
                    .is_some_and(|message| !message.is_empty())
            );
        }

        for (error, expected_message, forbidden) in [
            (
                ManagerApiError::DatabaseFatal(Some(
                    "SQL failure in /private/database/path".to_string(),
                )),
                "database operation failed",
                "/private/database/path",
            ),
            (
                ManagerApiError::StoreError(Some(
                    "redis://credential@private-cache.example".to_string(),
                )),
                "application cache/store operation failed",
                "credential@private-cache.example",
            ),
        ] {
            let response = error.into_response();
            assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["msg"], expected_message);
            assert!(!serde_json::to_string(&body).unwrap().contains(forbidden));
        }
    }

    #[tokio::test]
    async fn persistence_errors_map_up_without_changing_manager_wire_categories() {
        let cases = [
            (
                PersistenceError::ParamInvalid(Some("invalid field".to_string())),
                StatusCode::BAD_REQUEST,
                1001,
                "invalid field",
            ),
            (
                PersistenceError::DatabaseDup(Some("duplicate name".to_string())),
                StatusCode::BAD_REQUEST,
                1101,
                "duplicate name",
            ),
            (
                PersistenceError::NotFound(Some("missing model".to_string())),
                StatusCode::NOT_FOUND,
                1002,
                "missing model",
            ),
            (
                PersistenceError::DatabaseFatal(Some("private SQL detail".to_string())),
                StatusCode::INTERNAL_SERVER_ERROR,
                1100,
                "database operation failed",
            ),
        ];

        for (error, expected_status, expected_code, expected_message) in cases {
            let response = ManagerApiError::from(error).into_response();
            assert_eq!(response.status(), expected_status);
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["code"], expected_code);
            assert_eq!(body["msg"], expected_message);
            assert!(
                !serde_json::to_string(&body)
                    .unwrap()
                    .contains("private SQL detail")
            );
        }
    }

    #[tokio::test]
    async fn logical_conflicts_and_runtime_sync_errors_expose_only_recovery_facts() {
        let response = ManagerApiError::LogicalModelNameConflict {
            name: "PublicChat".to_string(),
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1210);
        assert_eq!(body["symbol"], "LOGICAL_MODEL_NAME_CONFLICT");
        assert_eq!(body["name"], "PublicChat");

        let response = ManagerApiError::LogicalModelRevisionConflict {
            logical_model_id: 41,
            expected_revision: 3,
            actual_revision: 4,
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1211);
        assert_eq!(body["logical_model_id"], 41);
        assert_eq!(body["expected_revision"], 3);
        assert_eq!(body["actual_revision"], 4);

        for (resource, expected_type, version_field, version) in [
            (
                ManagerRuntimeSyncResource::LogicalModel {
                    id: 51,
                    revision: 6,
                },
                "LOGICAL_MODEL",
                "revision",
                6,
            ),
            (
                ManagerRuntimeSyncResource::ApiKeyAcl {
                    id: 61,
                    updated_at: 7,
                },
                "API_KEY_ACL",
                "updated_at",
                7,
            ),
        ] {
            let response = ManagerApiError::RuntimeSyncFailed(resource).into_response();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["code"], 1202);
            assert_eq!(body["symbol"], "RUNTIME_SYNC_FAILED");
            assert_eq!(body["committed"], true);
            assert_eq!(body["resource"]["type"], expected_type);
            assert_eq!(body["resource"][version_field], version);
        }

        let api_key_error = crate::service::admin::api_key::ApiKeyAdminError::RuntimeSync {
            id: 71,
            updated_at: 8,
            source: crate::service::catalog::CatalogSyncError {
                stage: crate::service::catalog::CatalogSyncStage::Publish,
                committed: true,
                source: crate::service::app_state::AppStoreError::CacheError(
                    "redis://credential@private-cache.example".to_string(),
                ),
            },
        };
        let response = ManagerApiError::from(api_key_error).into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["resource"]["type"], "API_KEY_ACL");
        assert_eq!(body["resource"]["id"], 71);
        assert_eq!(body["resource"]["updated_at"], 8);
        assert!(!serde_json::to_string(&body).unwrap().contains("credential"));
    }
}
