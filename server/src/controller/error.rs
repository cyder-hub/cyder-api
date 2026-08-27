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
    Unauthorized(Option<String>),
    StoreError(Option<String>), // For AppStoreError
    InternalServerError(Option<String>),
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

impl From<crate::database::error::PersistenceError> for ManagerApiError {
    fn from(error: crate::database::error::PersistenceError) -> Self {
        use crate::database::error::PersistenceError;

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
            _ => {}
        }
        let (status, error_code, error_message) = match self {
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
}

#[cfg(test)]
mod tests {
    use axum::{body::to_bytes, http::StatusCode, response::IntoResponse};

    use super::ManagerApiError;
    use crate::database::error::PersistenceError;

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
}
