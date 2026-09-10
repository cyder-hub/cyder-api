use std::sync::Arc;

use crate::{
    controller::auth::authorize_secret_governance_command,
    service::{
        admin::portable_config::codec::CodecError,
        admin::portable_config::{
            CryptoError, PortableConfigApplyExpected, PortableConfigApplyServiceError,
            PortableConfigExport, PortableConfigExportError, PortableConfigModuleMetadata,
            PortableConfigPreviewError, PortableConfigTargetNonEmptySummary, UntrustedMetadata,
            inspect_outer,
        },
        app_state::{AppState, StateRouter, create_state_router},
    },
    utils::{HttpResult, auth::ManagerAuthContext},
};
use axum::{
    Extension, Json,
    body::Body,
    extract::{DefaultBodyLimit, Multipart, State, rejection::JsonRejection},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{TimeZone, Utc};
use cyder_domain::portable_config::MAX_PACKAGE_BYTES;
use serde::{Deserialize, Deserializer, Serialize, de};

const PORTABLE_CONFIG_ROUTE_BODY_LIMIT_BYTES: usize = MAX_PACKAGE_BYTES + 128 * 1024;
const PORTABLE_CONFIG_JSON_BODY_LIMIT_BYTES: usize = 16 * 1024;
const PORTABLE_CONFIG_FILE_FIELD: &str = "file";
const PORTABLE_CONFIG_PASSPHRASE_FIELD: &str = "passphrase";
const PORTABLE_CONFIG_PREVIEW_CONTRACT_VERSION_FIELD: &str = "preview_contract_version";
const PORTABLE_CONFIG_MANIFEST_ID_FIELD: &str = "manifest_id";
const PORTABLE_CONFIG_PACKAGE_DIGEST_FIELD: &str = "package_digest";
const PORTABLE_CONFIG_PLAN_FINGERPRINT_FIELD: &str = "plan_fingerprint";
const PORTABLE_CONFIG_MAX_PASSPHRASE_BYTES: usize = 512;
const PORTABLE_CONFIG_MAX_EXPECTED_FIELD_BYTES: usize = 256;
const PORTABLE_CONFIG_MIME: &str = "application/vnd.cyder.portable-config";
const RETRY_AFTER_ONE: &str = "1";

const EXPORTED_KEYS_HEADER: &str = "X-Cyder-Portable-Config-Exported-Keys";
const SKIPPED_DISABLED_KEYS_HEADER: &str = "X-Cyder-Portable-Config-Skipped-Disabled-Keys";
const SKIPPED_DELETED_KEYS_HEADER: &str = "X-Cyder-Portable-Config-Skipped-Deleted-Keys";
const SKIPPED_EXPIRED_KEYS_HEADER: &str = "X-Cyder-Portable-Config-Skipped-Expired-Keys";
const SKIPPED_INVALID_CREDENTIAL_KEYS_HEADER: &str =
    "X-Cyder-Portable-Config-Skipped-Invalid-Credential-Keys";

#[derive(Debug, Serialize)]
struct PortableConfigInspectResponse {
    structure: String,
    versions: PortableConfigVersionsResponse,
    exported_at: i64,
    modules: Vec<PortableConfigModuleMetadata>,
    file_size: u64,
    ciphertext_len: u64,
    digest: String,
    checks: PortableConfigInspectChecks,
}

#[derive(Debug, Serialize)]
struct PortableConfigVersionsResponse {
    container: u16,
    resource_schema: u16,
}

#[derive(Debug, Serialize)]
struct PortableConfigInspectChecks {
    structure: &'static str,
    digest: &'static str,
    compatibility: &'static str,
}

#[derive(Debug)]
struct PortableConfigExportRequest {
    passphrase: String,
}

impl<'de> Deserialize<'de> for PortableConfigExportRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct ExportRequestVisitor;

        impl<'de> de::Visitor<'de> for ExportRequestVisitor {
            type Value = PortableConfigExportRequest;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("an object containing exactly one passphrase field")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: de::MapAccess<'de>,
            {
                let mut passphrase = None;
                while let Some(field) = map.next_key::<String>()? {
                    if field != "passphrase" {
                        return Err(de::Error::unknown_field(&field, &["passphrase"]));
                    }
                    if passphrase.is_some() {
                        return Err(de::Error::duplicate_field("passphrase"));
                    }
                    passphrase = Some(map.next_value()?);
                }
                let passphrase =
                    passphrase.ok_or_else(|| de::Error::missing_field("passphrase"))?;
                Ok(PortableConfigExportRequest { passphrase })
            }
        }

        deserializer.deserialize_map(ExportRequestVisitor)
    }
}

#[derive(Debug)]
enum PortableConfigHttpError {
    InvalidRequest,
    Codec(CodecError),
    Export(PortableConfigExportErrorKind),
    Preview(PortableConfigPreviewErrorKind),
    TargetNotEmpty(PortableConfigTargetNonEmptySummary),
    Apply(PortableConfigApplyErrorKind),
    StatusUnavailable,
}

#[derive(Debug, Clone, Copy)]
enum PortableConfigExportErrorKind {
    SnapshotUnavailable,
    NothingToExport,
    SecretUnavailable,
    ManifestInvalid,
    Crypto(CryptoError),
}

#[derive(Debug, Clone, Copy)]
enum PortableConfigPreviewErrorKind {
    SnapshotUnavailable,
    ManifestInvalid,
    DependencyInvalid,
    DomainInvalid,
    SemanticUnsupported,
    Crypto(CryptoError),
}

#[derive(Debug, Clone, Copy)]
enum PortableConfigApplyErrorKind {
    PreviewMismatch,
    TargetChanged,
    ApplyConflict,
    OperationUnavailable,
}

impl From<CodecError> for PortableConfigHttpError {
    fn from(error: CodecError) -> Self {
        Self::Codec(error)
    }
}

impl From<PortableConfigExportError> for PortableConfigHttpError {
    fn from(error: PortableConfigExportError) -> Self {
        let error = match error {
            PortableConfigExportError::Snapshot(_) => {
                PortableConfigExportErrorKind::SnapshotUnavailable
            }
            PortableConfigExportError::NothingToExport => {
                PortableConfigExportErrorKind::NothingToExport
            }
            PortableConfigExportError::ProviderSecretUnavailable => {
                PortableConfigExportErrorKind::SecretUnavailable
            }
            PortableConfigExportError::DomainValue
            | PortableConfigExportError::ManifestInvalid(_)
            | PortableConfigExportError::CountOverflow => {
                PortableConfigExportErrorKind::ManifestInvalid
            }
            PortableConfigExportError::Crypto(error) => {
                PortableConfigExportErrorKind::Crypto(error)
            }
        };
        Self::Export(error)
    }
}

impl From<PortableConfigPreviewError> for PortableConfigHttpError {
    fn from(error: PortableConfigPreviewError) -> Self {
        use crate::service::admin::portable_config::PortableConfigDeepParseError;
        use crate::service::admin::portable_config::PortableConfigPlannerError;

        match error {
            PortableConfigPreviewError::DeepParse(error) => match error {
                PortableConfigDeepParseError::Crypto(error) => {
                    Self::Preview(PortableConfigPreviewErrorKind::Crypto(error))
                }
                PortableConfigDeepParseError::Planner(error) => match error {
                    PortableConfigPlannerError::ManifestInvalid => {
                        Self::Preview(PortableConfigPreviewErrorKind::ManifestInvalid)
                    }
                    PortableConfigPlannerError::DependencyInvalid => {
                        Self::Preview(PortableConfigPreviewErrorKind::DependencyInvalid)
                    }
                    PortableConfigPlannerError::DomainInvalid => {
                        Self::Preview(PortableConfigPreviewErrorKind::DomainInvalid)
                    }
                    PortableConfigPlannerError::SemanticUnsupported => {
                        Self::Preview(PortableConfigPreviewErrorKind::SemanticUnsupported)
                    }
                },
            },
            PortableConfigPreviewError::TargetNotEmpty(summary) => Self::TargetNotEmpty(summary),
            PortableConfigPreviewError::Repository(_) => {
                Self::Preview(PortableConfigPreviewErrorKind::SnapshotUnavailable)
            }
            PortableConfigPreviewError::InvalidPreviewTime
            | PortableConfigPreviewError::FingerprintSerialization => Self::InvalidRequest,
        }
    }
}

impl From<PortableConfigApplyServiceError> for PortableConfigHttpError {
    fn from(error: PortableConfigApplyServiceError) -> Self {
        match error {
            PortableConfigApplyServiceError::InvalidRequest => Self::InvalidRequest,
            PortableConfigApplyServiceError::PreviewMismatch => {
                Self::Apply(PortableConfigApplyErrorKind::PreviewMismatch)
            }
            PortableConfigApplyServiceError::DeepParse(error) => {
                Self::from(PortableConfigPreviewError::DeepParse(error))
            }
            PortableConfigApplyServiceError::TargetChanged => {
                Self::Apply(PortableConfigApplyErrorKind::TargetChanged)
            }
            PortableConfigApplyServiceError::ApplyConflict => {
                Self::Apply(PortableConfigApplyErrorKind::ApplyConflict)
            }
            PortableConfigApplyServiceError::OperationUnavailable => {
                Self::Apply(PortableConfigApplyErrorKind::OperationUnavailable)
            }
            PortableConfigApplyServiceError::RestartRequired => {
                Self::Apply(PortableConfigApplyErrorKind::OperationUnavailable)
            }
        }
    }
}

impl IntoResponse for PortableConfigHttpError {
    fn into_response(self) -> Response {
        let details = match &self {
            Self::TargetNotEmpty(summary) => Some(serde_json::json!(summary)),
            _ => None,
        };
        let (status, code, message, retry_after) = self.contract();
        let body = match details {
            Some(details) => serde_json::json!({
                "code": code,
                "msg": message,
                "details": details,
            }),
            None => serde_json::json!({
                "code": code,
                "msg": message,
            }),
        };
        let mut response = (status, Json(body)).into_response();
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        if let Some(retry_after) = retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static(retry_after));
        }
        response
    }
}

impl PortableConfigHttpError {
    fn contract(self) -> (StatusCode, u16, &'static str, Option<&'static str>) {
        match self {
            Self::InvalidRequest => (
                StatusCode::UNPROCESSABLE_ENTITY,
                1561,
                "portable config request is invalid",
                None,
            ),
            Self::Codec(error) => match error {
                CodecError::TooLarge => (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    1541,
                    "portable config package is too large",
                    None,
                ),
                CodecError::InvalidMagic => (
                    StatusCode::BAD_REQUEST,
                    1542,
                    "portable config package magic is invalid",
                    None,
                ),
                CodecError::InvalidMetadata => (
                    StatusCode::BAD_REQUEST,
                    1543,
                    "portable config metadata is invalid",
                    None,
                ),
                CodecError::UnsupportedVersion => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    1544,
                    "portable config package version is unsupported",
                    None,
                ),
                CodecError::UnsupportedCryptoParameters => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    1545,
                    "portable config crypto parameters are unsupported",
                    None,
                ),
                CodecError::InvalidLength => (
                    StatusCode::BAD_REQUEST,
                    1546,
                    "portable config package length is invalid",
                    None,
                ),
                CodecError::DigestMismatch => (
                    StatusCode::BAD_REQUEST,
                    1547,
                    "portable config package digest does not match",
                    None,
                ),
                CodecError::ManifestInvalid => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    1551,
                    "portable config manifest is invalid",
                    None,
                ),
            },
            Self::Export(error) => match error {
                PortableConfigExportErrorKind::SnapshotUnavailable => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    1558,
                    "portable config operation is unavailable",
                    None,
                ),
                PortableConfigExportErrorKind::NothingToExport => (
                    StatusCode::CONFLICT,
                    1549,
                    "portable config has no exportable resources",
                    None,
                ),
                PortableConfigExportErrorKind::SecretUnavailable => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    1560,
                    "portable config provider secret is unavailable",
                    None,
                ),
                PortableConfigExportErrorKind::ManifestInvalid => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    1551,
                    "portable config manifest is invalid",
                    None,
                ),
                PortableConfigExportErrorKind::Crypto(error) => match error {
                    CryptoError::TooLarge => (
                        StatusCode::PAYLOAD_TOO_LARGE,
                        1541,
                        "portable config package is too large",
                        None,
                    ),
                    CryptoError::Codec(error) => Self::Codec(error).contract(),
                    CryptoError::AuthenticationFailed | CryptoError::InvalidPassphrase => (
                        StatusCode::BAD_REQUEST,
                        1550,
                        "portable config authentication failed",
                        None,
                    ),
                    CryptoError::Busy => (
                        StatusCode::TOO_MANY_REQUESTS,
                        1548,
                        "portable config crypto operation is busy",
                        Some(RETRY_AFTER_ONE),
                    ),
                    CryptoError::ManifestInvalid => (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        1551,
                        "portable config manifest is invalid",
                        None,
                    ),
                    CryptoError::Runtime => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        1558,
                        "portable config operation is unavailable",
                        None,
                    ),
                },
            },
            Self::Preview(error) => match error {
                PortableConfigPreviewErrorKind::SnapshotUnavailable => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    1558,
                    "portable config operation is unavailable",
                    None,
                ),
                PortableConfigPreviewErrorKind::ManifestInvalid => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    1551,
                    "portable config manifest is invalid",
                    None,
                ),
                PortableConfigPreviewErrorKind::DependencyInvalid => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    1552,
                    "portable config manifest dependencies are invalid",
                    None,
                ),
                PortableConfigPreviewErrorKind::DomainInvalid => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    1553,
                    "portable config manifest domain values are invalid",
                    None,
                ),
                PortableConfigPreviewErrorKind::SemanticUnsupported => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    1562,
                    "portable config manifest semantics are unsupported",
                    None,
                ),
                PortableConfigPreviewErrorKind::Crypto(error) => match error {
                    CryptoError::TooLarge => (
                        StatusCode::PAYLOAD_TOO_LARGE,
                        1541,
                        "portable config package is too large",
                        None,
                    ),
                    CryptoError::Codec(error) => Self::Codec(error).contract(),
                    CryptoError::AuthenticationFailed | CryptoError::InvalidPassphrase => (
                        StatusCode::BAD_REQUEST,
                        1550,
                        "portable config authentication failed",
                        None,
                    ),
                    CryptoError::Busy => (
                        StatusCode::TOO_MANY_REQUESTS,
                        1548,
                        "portable config crypto operation is busy",
                        Some(RETRY_AFTER_ONE),
                    ),
                    CryptoError::ManifestInvalid => (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        1551,
                        "portable config manifest is invalid",
                        None,
                    ),
                    CryptoError::Runtime => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        1558,
                        "portable config operation is unavailable",
                        None,
                    ),
                },
            },
            Self::TargetNotEmpty(_) => (
                StatusCode::CONFLICT,
                1554,
                "portable config target is not empty",
                None,
            ),
            Self::Apply(error) => match error {
                PortableConfigApplyErrorKind::PreviewMismatch => (
                    StatusCode::CONFLICT,
                    1555,
                    "portable config preview does not match the submitted package",
                    None,
                ),
                PortableConfigApplyErrorKind::TargetChanged => (
                    StatusCode::CONFLICT,
                    1556,
                    "portable config target changed since preview",
                    None,
                ),
                PortableConfigApplyErrorKind::ApplyConflict => (
                    StatusCode::CONFLICT,
                    1557,
                    "portable config apply conflict requires a new preview",
                    None,
                ),
                PortableConfigApplyErrorKind::OperationUnavailable => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    1558,
                    "portable config operation is unavailable",
                    None,
                ),
            },
            Self::StatusUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1558,
                "portable config operation is unavailable",
                None,
            ),
        }
    }
}

pub(super) fn create_portable_config_router() -> StateRouter {
    let inspect_router = create_state_router()
        .route("/inspect", post(inspect))
        .layer(DefaultBodyLimit::max(
            PORTABLE_CONFIG_ROUTE_BODY_LIMIT_BYTES,
        ));
    let export_router = create_state_router()
        .route("/export", post(export))
        .layer(DefaultBodyLimit::max(PORTABLE_CONFIG_JSON_BODY_LIMIT_BYTES));
    let preview_router = create_state_router()
        .route("/import/preview", post(preview))
        .layer(DefaultBodyLimit::max(
            PORTABLE_CONFIG_ROUTE_BODY_LIMIT_BYTES,
        ));
    let status_router = create_state_router().route("/status", get(status));
    let apply_router = create_state_router()
        .route("/import/apply", post(apply))
        .layer(DefaultBodyLimit::max(
            PORTABLE_CONFIG_ROUTE_BODY_LIMIT_BYTES,
        ));
    create_state_router().nest(
        "/portable-config",
        inspect_router
            .merge(export_router)
            .merge(preview_router)
            .merge(status_router)
            .merge(apply_router),
    )
}

async fn status(State(app_state): State<Arc<AppState>>) -> Response {
    match app_state
        .admin()
        .portable_config_apply
        .status(app_state.portable_config_runtime())
        .await
    {
        Ok(status) => HttpResult::new(status).into_response(),
        Err(_) => PortableConfigHttpError::StatusUnavailable.into_response(),
    }
}

async fn inspect(
    multipart: Result<Multipart, axum::extract::multipart::MultipartRejection>,
) -> Response {
    match inspect_request(multipart).await {
        Ok(metadata) => HttpResult::new(metadata).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn inspect_request(
    multipart: Result<Multipart, axum::extract::multipart::MultipartRejection>,
) -> Result<PortableConfigInspectResponse, PortableConfigHttpError> {
    let multipart = multipart.map_err(|_| PortableConfigHttpError::InvalidRequest)?;
    let file = read_package_file(multipart).await?;
    let metadata = inspect_outer(&file)?;
    Ok(inspect_response(metadata))
}

async fn export(
    State(app_state): State<Arc<AppState>>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    payload: Result<Json<PortableConfigExportRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = authorize_secret_governance_command(&app_state, &auth_context) {
        return response;
    }

    let request = match payload {
        Ok(Json(request)) => request,
        Err(_) => return PortableConfigHttpError::InvalidRequest.into_response(),
    };
    if crate::service::admin::portable_config::normalize_passphrase(&request.passphrase).is_err() {
        return PortableConfigHttpError::InvalidRequest.into_response();
    }

    match app_state
        .admin()
        .portable_config
        .export(&request.passphrase)
        .await
    {
        Ok(export) => export_response(export),
        Err(error) => PortableConfigHttpError::from(error).into_response(),
    }
}

async fn preview(
    State(app_state): State<Arc<AppState>>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    multipart: Result<Multipart, axum::extract::multipart::MultipartRejection>,
) -> Response {
    if let Err(response) = authorize_secret_governance_command(&app_state, &auth_context) {
        return response;
    }

    let (file, passphrase) = match read_preview_multipart(multipart).await {
        Ok(request) => request,
        Err(error) => return error.into_response(),
    };
    let passphrase = match crate::service::admin::portable_config::normalize_passphrase(&passphrase)
    {
        Ok(passphrase) => passphrase,
        Err(_) => return PortableConfigHttpError::InvalidRequest.into_response(),
    };

    match app_state
        .admin()
        .portable_config_preview
        .preview(&passphrase, &file)
        .await
    {
        Ok(preview) => HttpResult::new(preview).into_response(),
        Err(error) => PortableConfigHttpError::from(error).into_response(),
    }
}

async fn apply(
    State(app_state): State<Arc<AppState>>,
    Extension(auth_context): Extension<ManagerAuthContext>,
    multipart: Result<Multipart, axum::extract::multipart::MultipartRejection>,
) -> Response {
    if let Err(response) = authorize_secret_governance_command(&app_state, &auth_context) {
        return response;
    }

    let request = match read_apply_multipart(multipart).await {
        Ok(request) => request,
        Err(error) => return error.into_response(),
    };
    let passphrase =
        match crate::service::admin::portable_config::normalize_passphrase(&request.passphrase) {
            Ok(passphrase) => passphrase,
            Err(_) => return PortableConfigHttpError::InvalidRequest.into_response(),
        };

    let result = app_state
        .admin()
        .portable_config_apply
        .apply(
            app_state.portable_config_runtime(),
            passphrase.as_str(),
            &request.file,
            &request.expected,
        )
        .await;
    match result {
        Ok(response) => HttpResult::new(response).into_response(),
        Err(PortableConfigApplyServiceError::RestartRequired) => {
            crate::controller::ManagerApiError::PortableConfigRestartRequired.into_response()
        }
        Err(error) => PortableConfigHttpError::from(error).into_response(),
    }
}

async fn read_package_file(mut multipart: Multipart) -> Result<Vec<u8>, PortableConfigHttpError> {
    let mut file = None;
    while let Some(mut field) = multipart.next_field().await.map_err(map_multipart_error)? {
        let name = field
            .name()
            .ok_or(PortableConfigHttpError::InvalidRequest)?
            .to_string();
        if name != PORTABLE_CONFIG_FILE_FIELD || file.is_some() {
            return Err(PortableConfigHttpError::InvalidRequest);
        }

        let mut bytes = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(map_multipart_error)? {
            let next_len = bytes
                .len()
                .checked_add(chunk.len())
                .ok_or(PortableConfigHttpError::Codec(CodecError::TooLarge))?;
            if next_len > MAX_PACKAGE_BYTES {
                return Err(PortableConfigHttpError::Codec(CodecError::TooLarge));
            }
            bytes.extend_from_slice(&chunk);
        }
        file = Some(bytes);
    }

    file.ok_or(PortableConfigHttpError::InvalidRequest)
}

async fn read_preview_multipart(
    multipart: Result<Multipart, axum::extract::multipart::MultipartRejection>,
) -> Result<(Vec<u8>, String), PortableConfigHttpError> {
    let mut multipart = multipart.map_err(|_| PortableConfigHttpError::InvalidRequest)?;
    let mut file = None;
    let mut passphrase = None;
    while let Some(mut field) = multipart.next_field().await.map_err(map_multipart_error)? {
        let name = field
            .name()
            .ok_or(PortableConfigHttpError::InvalidRequest)?
            .to_string();
        match name.as_str() {
            PORTABLE_CONFIG_FILE_FIELD => {
                if file.is_some() {
                    return Err(PortableConfigHttpError::InvalidRequest);
                }
                let mut bytes = Vec::new();
                while let Some(chunk) = field.chunk().await.map_err(map_multipart_error)? {
                    let next_len = bytes
                        .len()
                        .checked_add(chunk.len())
                        .ok_or(PortableConfigHttpError::Codec(CodecError::TooLarge))?;
                    if next_len > MAX_PACKAGE_BYTES {
                        return Err(PortableConfigHttpError::Codec(CodecError::TooLarge));
                    }
                    bytes.extend_from_slice(&chunk);
                }
                file = Some(bytes);
            }
            PORTABLE_CONFIG_PASSPHRASE_FIELD => {
                if passphrase.is_some() || field.file_name().is_some() {
                    return Err(PortableConfigHttpError::InvalidRequest);
                }
                let mut bytes = Vec::new();
                while let Some(chunk) = field.chunk().await.map_err(map_multipart_error)? {
                    let next_len = bytes
                        .len()
                        .checked_add(chunk.len())
                        .ok_or(PortableConfigHttpError::InvalidRequest)?;
                    if next_len > PORTABLE_CONFIG_MAX_PASSPHRASE_BYTES {
                        return Err(PortableConfigHttpError::InvalidRequest);
                    }
                    bytes.extend_from_slice(&chunk);
                }
                let value = String::from_utf8(bytes)
                    .map_err(|_| PortableConfigHttpError::InvalidRequest)?;
                passphrase = Some(value);
            }
            _ => return Err(PortableConfigHttpError::InvalidRequest),
        }
    }
    Ok((
        file.ok_or(PortableConfigHttpError::InvalidRequest)?,
        passphrase.ok_or(PortableConfigHttpError::InvalidRequest)?,
    ))
}

struct PortableConfigApplyRequest {
    file: Vec<u8>,
    passphrase: String,
    expected: PortableConfigApplyExpected,
}

async fn read_apply_multipart(
    multipart: Result<Multipart, axum::extract::multipart::MultipartRejection>,
) -> Result<PortableConfigApplyRequest, PortableConfigHttpError> {
    let mut multipart = multipart.map_err(|_| PortableConfigHttpError::InvalidRequest)?;
    let mut file = None;
    let mut passphrase = None;
    let mut preview_contract_version = None;
    let mut manifest_id = None;
    let mut package_digest = None;
    let mut plan_fingerprint = None;

    while let Some(mut field) = multipart.next_field().await.map_err(map_multipart_error)? {
        let name = field
            .name()
            .ok_or(PortableConfigHttpError::InvalidRequest)?
            .to_string();
        match name.as_str() {
            PORTABLE_CONFIG_FILE_FIELD => {
                if file.is_some() {
                    return Err(PortableConfigHttpError::InvalidRequest);
                }
                let mut bytes = Vec::new();
                while let Some(chunk) = field.chunk().await.map_err(map_multipart_error)? {
                    let next_len = bytes
                        .len()
                        .checked_add(chunk.len())
                        .ok_or(PortableConfigHttpError::Codec(CodecError::TooLarge))?;
                    if next_len > MAX_PACKAGE_BYTES {
                        return Err(PortableConfigHttpError::Codec(CodecError::TooLarge));
                    }
                    bytes.extend_from_slice(&chunk);
                }
                file = Some(bytes);
            }
            PORTABLE_CONFIG_PASSPHRASE_FIELD => {
                if passphrase.is_some() || field.file_name().is_some() {
                    return Err(PortableConfigHttpError::InvalidRequest);
                }
                passphrase =
                    Some(read_multipart_text(field, PORTABLE_CONFIG_MAX_PASSPHRASE_BYTES).await?);
            }
            PORTABLE_CONFIG_PREVIEW_CONTRACT_VERSION_FIELD => {
                if preview_contract_version.is_some() || field.file_name().is_some() {
                    return Err(PortableConfigHttpError::InvalidRequest);
                }
                let value =
                    read_multipart_text(field, PORTABLE_CONFIG_MAX_EXPECTED_FIELD_BYTES).await?;
                preview_contract_version = Some(
                    value
                        .parse::<u16>()
                        .map_err(|_| PortableConfigHttpError::InvalidRequest)?,
                );
            }
            PORTABLE_CONFIG_MANIFEST_ID_FIELD => {
                if manifest_id.is_some() || field.file_name().is_some() {
                    return Err(PortableConfigHttpError::InvalidRequest);
                }
                manifest_id = Some(
                    read_multipart_text(field, PORTABLE_CONFIG_MAX_EXPECTED_FIELD_BYTES).await?,
                );
            }
            PORTABLE_CONFIG_PACKAGE_DIGEST_FIELD => {
                if package_digest.is_some() || field.file_name().is_some() {
                    return Err(PortableConfigHttpError::InvalidRequest);
                }
                package_digest = Some(
                    read_multipart_text(field, PORTABLE_CONFIG_MAX_EXPECTED_FIELD_BYTES).await?,
                );
            }
            PORTABLE_CONFIG_PLAN_FINGERPRINT_FIELD => {
                if plan_fingerprint.is_some() || field.file_name().is_some() {
                    return Err(PortableConfigHttpError::InvalidRequest);
                }
                plan_fingerprint = Some(
                    read_multipart_text(field, PORTABLE_CONFIG_MAX_EXPECTED_FIELD_BYTES).await?,
                );
            }
            _ => return Err(PortableConfigHttpError::InvalidRequest),
        }
    }

    Ok(PortableConfigApplyRequest {
        file: file.ok_or(PortableConfigHttpError::InvalidRequest)?,
        passphrase: passphrase.ok_or(PortableConfigHttpError::InvalidRequest)?,
        expected: PortableConfigApplyExpected {
            preview_contract_version: preview_contract_version
                .ok_or(PortableConfigHttpError::InvalidRequest)?,
            manifest_id: manifest_id.ok_or(PortableConfigHttpError::InvalidRequest)?,
            package_digest: package_digest.ok_or(PortableConfigHttpError::InvalidRequest)?,
            plan_fingerprint: plan_fingerprint.ok_or(PortableConfigHttpError::InvalidRequest)?,
        },
    })
}

async fn read_multipart_text(
    mut field: axum::extract::multipart::Field<'_>,
    max_bytes: usize,
) -> Result<String, PortableConfigHttpError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(map_multipart_error)? {
        let next_len = bytes
            .len()
            .checked_add(chunk.len())
            .ok_or(PortableConfigHttpError::InvalidRequest)?;
        if next_len > max_bytes {
            return Err(PortableConfigHttpError::InvalidRequest);
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| PortableConfigHttpError::InvalidRequest)
}

fn map_multipart_error(error: axum::extract::multipart::MultipartError) -> PortableConfigHttpError {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        PortableConfigHttpError::Codec(CodecError::TooLarge)
    } else {
        PortableConfigHttpError::InvalidRequest
    }
}

fn inspect_response(metadata: UntrustedMetadata) -> PortableConfigInspectResponse {
    PortableConfigInspectResponse {
        structure: metadata.structure,
        versions: PortableConfigVersionsResponse {
            container: metadata.container_version,
            resource_schema: metadata.resource_schema_version,
        },
        exported_at: metadata.exported_at,
        modules: metadata.modules,
        file_size: metadata.file_size,
        ciphertext_len: metadata.ciphertext_len,
        digest: metadata.package_digest,
        checks: PortableConfigInspectChecks {
            structure: "VALID",
            digest: "VALID",
            compatibility: "SUPPORTED",
        },
    }
}

fn export_response(export: PortableConfigExport) -> Response {
    let package_len = export.package().len();
    let filename = portable_config_filename(export.exported_at);
    let counts = export.counts;
    let summary = export.downstream_key_selection;
    let mut response = Body::from(export.into_package()).into_response();
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(PORTABLE_CONFIG_MIME),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(value) = HeaderValue::from_str(&package_len.to_string()) {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }

    insert_count_header(headers, EXPORTED_KEYS_HEADER, counts.api_keys);
    insert_count_header(
        headers,
        SKIPPED_DISABLED_KEYS_HEADER,
        summary.skipped_disabled,
    );
    insert_count_header(
        headers,
        SKIPPED_DELETED_KEYS_HEADER,
        summary.skipped_deleted,
    );
    insert_count_header(
        headers,
        SKIPPED_EXPIRED_KEYS_HEADER,
        summary.skipped_expired,
    );
    insert_count_header(
        headers,
        SKIPPED_INVALID_CREDENTIAL_KEYS_HEADER,
        summary.skipped_invalid_credential,
    );
    response
}

fn insert_count_header(headers: &mut axum::http::HeaderMap, name: &str, value: u64) {
    if let Ok(value) = HeaderValue::from_str(&value.to_string()) {
        if let Ok(name) = header::HeaderName::from_bytes(name.as_bytes()) {
            headers.insert(name, value);
        }
    }
}

fn portable_config_filename(exported_at: i64) -> String {
    let timestamp = Utc
        .timestamp_millis_opt(exported_at)
        .single()
        .unwrap_or_else(|| Utc.timestamp_opt(0, 0).single().expect("epoch is valid"));
    format!(
        "cyder-portable-config-{}.cyderpc",
        timestamp.format("%Y%m%dT%H%M%SZ")
    )
}

#[cfg(test)]
mod tests;
