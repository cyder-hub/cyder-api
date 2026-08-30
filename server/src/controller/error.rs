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
    LogicalModelTargetInUse {
        resource_type: &'static str,
        resource_id: i64,
        references: Vec<ManagerLogicalModelTargetReference>,
    },
    LifecycleStateConflict {
        operation: cyder_domain::logical_model::lifecycle::LifecycleOperation,
        root: cyder_domain::logical_model::lifecycle::LifecycleRoot,
    },
    RuntimeSyncFailed(ManagerRuntimeSyncResource),
    Unauthorized(Option<String>),
    StoreError(Option<String>), // For AppStoreError
    InternalServerError(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ManagerLogicalModelTargetReference {
    pub logical_model_id: i64,
    pub target_model_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManagerRuntimeSyncResource {
    LogicalModel {
        id: i64,
        revision: i64,
    },
    ApiKeyAcl {
        id: i64,
        updated_at: i64,
    },
    Model {
        receipt: crate::service::admin::model::ModelAdminCommitReceipt,
    },
    Lifecycle {
        receipt: crate::service::admin::lifecycle::LifecycleAdminCommitReceipt,
        failures: Vec<crate::service::admin::lifecycle::LifecycleRuntimeSyncFailure>,
    },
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

impl From<crate::service::admin::lifecycle::LifecycleAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::lifecycle::LifecycleAdminError) -> Self {
        use crate::service::admin::lifecycle::LifecycleAdminError;
        use cyder_database::logical_model_lifecycle::LifecycleRepositoryError;

        match error {
            LifecycleAdminError::Repository(error) => match error {
                LifecycleRepositoryError::Validation(error) => {
                    Self::ParamInvalid(Some(error.to_string()))
                }
                LifecycleRepositoryError::LogicalValidation(error) => {
                    Self::ParamInvalid(Some(error.to_string()))
                }
                LifecycleRepositoryError::Fingerprint(error) => {
                    Self::ParamInvalid(Some(error.to_string()))
                }
                LifecycleRepositoryError::NotFound { kind, id } => Self::NotFound(Some(format!(
                    "lifecycle {kind:?} resource {id} was not found"
                ))),
                LifecycleRepositoryError::NameConflict { name } => {
                    Self::LogicalModelNameConflict { name }
                }
                LifecycleRepositoryError::RevisionConflict {
                    logical_model_id,
                    expected,
                    actual,
                } => Self::LogicalModelRevisionConflict {
                    logical_model_id,
                    expected_revision: expected,
                    actual_revision: actual,
                },
                LifecycleRepositoryError::LifecycleStateConflict { operation, root } => {
                    Self::LifecycleStateConflict { operation, root }
                }
                LifecycleRepositoryError::Invariant { .. }
                | LifecycleRepositoryError::Database { .. } => Self::DatabaseFatal(None),
                LifecycleRepositoryError::Persistence(error) => error.into(),
            },
            LifecycleAdminError::Persistence(error) => error.into(),
            LifecycleAdminError::RuntimeSync { receipt, failures } => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::Lifecycle { receipt, failures })
            }
            LifecycleAdminError::Internal => Self::InternalServerError(None),
        }
    }
}

impl From<crate::service::admin::model::ModelAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::model::ModelAdminError) -> Self {
        use crate::service::admin::model::ModelAdminError;

        match error {
            ModelAdminError::Persistence(error) => error.into(),
            ModelAdminError::LogicalModelReferences {
                model_id,
                logical_model_ids,
            } => Self::LogicalModelTargetInUse {
                resource_type: "MODEL",
                resource_id: model_id,
                references: logical_model_ids
                    .into_iter()
                    .map(|logical_model_id| ManagerLogicalModelTargetReference {
                        logical_model_id,
                        target_model_id: model_id,
                    })
                    .collect(),
            },
            ModelAdminError::Invariant(message) => Self::DatabaseFatal(message),
            ModelAdminError::RuntimeSync { receipt } => {
                Self::RuntimeSyncFailed(ManagerRuntimeSyncResource::Model { receipt })
            }
            ModelAdminError::Internal => Self::InternalServerError(None),
        }
    }
}

impl From<crate::service::admin::provider::ProviderAdminError> for ManagerApiError {
    fn from(error: crate::service::admin::provider::ProviderAdminError) -> Self {
        use crate::service::admin::provider::ProviderAdminError;

        match error {
            ProviderAdminError::Persistence(error) => error.into(),
            ProviderAdminError::LogicalModelReferences {
                provider_id,
                references,
            } => Self::LogicalModelTargetInUse {
                resource_type: "PROVIDER",
                resource_id: provider_id,
                references: references
                    .into_iter()
                    .map(|reference| ManagerLogicalModelTargetReference {
                        logical_model_id: reference.logical_model_id,
                        target_model_id: reference.target_model_id,
                    })
                    .collect(),
            },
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
            RequestPatchAdminError::RuntimeSync => Self::InternalServerError(None),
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
            ManagerApiError::LogicalModelTargetInUse {
                resource_type,
                resource_id,
                references,
            } => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1212,
                        "symbol": "LOGICAL_MODEL_TARGET_IN_USE",
                        "msg": "resource cannot be deleted while active Logical Models reference its physical Models",
                        "resource": {
                            "type": resource_type,
                            "id": resource_id,
                        },
                        "references": references,
                    })),
                )
                    .into_response();
            }
            ManagerApiError::LifecycleStateConflict { operation, root } => {
                let root_type = lifecycle_root_kind_name(root.kind);
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": 1213,
                        "symbol": "LIFECYCLE_STATE_CONFLICT",
                        "msg": "lifecycle state changed after preview",
                        "reason": "STATE_CHANGED",
                        "operation": operation,
                        "root": {
                            "type": root_type,
                            "id": root.id,
                        },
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
                    ManagerRuntimeSyncResource::Model { receipt } => json!({
                        "type": "MODEL",
                        "receipt": receipt,
                    }),
                    ManagerRuntimeSyncResource::Lifecycle { receipt, failures } => json!({
                        "type": "LIFECYCLE",
                        "receipt": receipt,
                        "failures": failures,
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
        ManagerRuntimeSyncResource::Model { .. } => "model",
        ManagerRuntimeSyncResource::Lifecycle { .. } => "lifecycle",
    }
}

fn lifecycle_root_kind_name(
    kind: cyder_domain::logical_model::lifecycle::LifecycleRootKind,
) -> &'static str {
    use cyder_domain::logical_model::lifecycle::LifecycleRootKind;

    match kind {
        LifecycleRootKind::LogicalModel => "LOGICAL_MODEL",
        LifecycleRootKind::Model => "MODEL",
        LifecycleRootKind::Provider => "PROVIDER",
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
            | ManagerApiError::LogicalModelTargetInUse { .. }
            | ManagerApiError::LifecycleStateConflict { .. }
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

    use super::{ManagerApiError, ManagerLogicalModelTargetReference, ManagerRuntimeSyncResource};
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

        let response = ManagerApiError::LogicalModelTargetInUse {
            resource_type: "PROVIDER",
            resource_id: 71,
            references: vec![
                ManagerLogicalModelTargetReference {
                    logical_model_id: 81,
                    target_model_id: 91,
                },
                ManagerLogicalModelTargetReference {
                    logical_model_id: 82,
                    target_model_id: 92,
                },
            ],
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1212);
        assert_eq!(body["symbol"], "LOGICAL_MODEL_TARGET_IN_USE");
        assert_eq!(
            body["resource"],
            serde_json::json!({"type": "PROVIDER", "id": 71})
        );
        assert_eq!(
            body["references"],
            serde_json::json!([
                {"logical_model_id": 81, "target_model_id": 91},
                {"logical_model_id": 82, "target_model_id": 92}
            ])
        );

        let response = ManagerApiError::from(
            crate::service::admin::model::ModelAdminError::LogicalModelReferences {
                model_id: 93,
                logical_model_ids: vec![83],
            },
        )
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body["resource"],
            serde_json::json!({"type": "MODEL", "id": 93})
        );
        assert_eq!(
            body["references"],
            serde_json::json!([{"logical_model_id": 83, "target_model_id": 93}])
        );

        let response = ManagerApiError::from(
            crate::service::admin::provider::ProviderAdminError::LogicalModelReferences {
                provider_id: 74,
                references: vec![cyder_database::provider::LogicalModelTargetReference {
                    logical_model_id: 84,
                    target_model_id: 94,
                }],
            },
        )
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body["resource"],
            serde_json::json!({"type": "PROVIDER", "id": 74})
        );
        assert_eq!(
            body["references"],
            serde_json::json!([{"logical_model_id": 84, "target_model_id": 94}])
        );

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

        let response =
            ManagerApiError::from(crate::service::admin::model::ModelAdminError::RuntimeSync {
                receipt: crate::service::admin::model::ModelAdminCommitReceipt {
                    resource_kind: "model",
                    resource_id: 81,
                    revision: None,
                },
            })
            .into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1202);
        assert_eq!(body["committed"], true);
        assert_eq!(body["resource"]["type"], "MODEL");
        assert_eq!(body["resource"]["receipt"]["resource_kind"], "model");
        assert_eq!(body["resource"]["receipt"]["resource_id"], 81);

        let response =
            ManagerApiError::from(crate::service::admin::model::ModelAdminError::Internal)
                .into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 0);
        assert_ne!(body["committed"], true);
    }

    #[tokio::test]
    async fn lifecycle_conflict_and_committed_receipt_are_stable_and_redacted() {
        use crate::service::admin::lifecycle::{
            LifecycleAdminCommitReceipt, LifecycleRuntimeSyncFailure,
        };
        use crate::service::catalog::CatalogSyncStage;
        use cyder_domain::logical_model::lifecycle::{
            LifecycleOperation, LifecycleRoot, LifecycleRootKind,
        };

        let response = ManagerApiError::LifecycleStateConflict {
            operation: LifecycleOperation::DeleteModel,
            root: LifecycleRoot {
                kind: LifecycleRootKind::Model,
                id: 91,
            },
        }
        .into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1213);
        assert_eq!(body["symbol"], "LIFECYCLE_STATE_CONFLICT");
        assert_eq!(body["reason"], "STATE_CHANGED");
        assert_eq!(body["operation"], "DELETE_MODEL");
        assert_eq!(body["root"], serde_json::json!({"type": "MODEL", "id": 91}));
        assert!(body.get("state_fingerprint").is_none());

        let response = ManagerApiError::RuntimeSyncFailed(ManagerRuntimeSyncResource::Lifecycle {
            receipt: LifecycleAdminCommitReceipt::QuickPublish {
                logical_model_id: 92,
                revision: 0,
                committed_at: 10,
            },
            failures: vec![LifecycleRuntimeSyncFailure::ModelsCatalog {
                stage: CatalogSyncStage::Publish,
            }],
        })
        .into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], 1202);
        assert_eq!(body["committed"], true);
        assert_eq!(body["resource"]["type"], "LIFECYCLE");
        assert_eq!(body["resource"]["receipt"]["kind"], "QUICK_PUBLISH");
        assert_eq!(body["resource"]["receipt"]["logical_model_id"], 92);
        assert_eq!(
            body["resource"]["failures"][0],
            serde_json::json!({"component": "MODELS_CATALOG", "stage": "PUBLISH"})
        );
        let serialized = serde_json::to_string(&body).unwrap();
        assert!(!serialized.contains("cache failure"));
        assert!(!serialized.contains("state_fingerprint"));
    }
}
