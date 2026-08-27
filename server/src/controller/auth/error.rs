use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BootstrapStatusHttpError {
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BootstrapHttpError {
    AlreadyInitialized,
    InvalidRequest,
    Busy,
    Unavailable,
    Storage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LoginHttpError {
    Uninitialized,
    InvalidPassword,
    Busy,
    SourceRateLimited(u64),
    GlobalRateLimited(u64),
    ManagerTotpUnavailable,
    Unavailable,
    Storage,
    InvalidRequest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ManagerTotpHttpError {
    Required,
    Invalid,
    StepReplayed(u64),
    StepStale(u64),
    SourceRateLimited(u64),
    GlobalRateLimited(u64),
    ChallengeInvalidOrExpired,
    ChallengeAttemptsExhausted,
    Unavailable,
    StateConflict,
    CurrentPasswordInvalid,
    RecoveryCredentialsInvalid,
    Busy,
    Storage,
    RequestInvalid,
    ReauthRequired,
    ReauthMethodChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RotatePasswordHttpError {
    InvalidCurrentPassword,
    InvalidNewPassword,
    SamePassword,
    Busy,
    EpochConflict,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AccessHttpError {
    Invalid,
    Replay,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BrowserBoundaryHttpError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LogoutHttpError {
    InvalidCredential,
    Unavailable,
}

impl IntoResponse for BootstrapStatusHttpError {
    fn into_response(self) -> Response {
        auth_error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            1404,
            "manager credential unavailable",
            false,
        )
    }
}

impl IntoResponse for BootstrapHttpError {
    fn into_response(self) -> Response {
        let (status, code, message, retry) = match self {
            Self::AlreadyInitialized => (
                StatusCode::CONFLICT,
                1401,
                "manager credential already initialized",
                false,
            ),
            Self::InvalidRequest => (
                StatusCode::UNPROCESSABLE_ENTITY,
                1402,
                "password does not satisfy policy",
                false,
            ),
            Self::Busy => (
                StatusCode::TOO_MANY_REQUESTS,
                1403,
                "password operation is busy",
                true,
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1404,
                "manager credential unavailable",
                false,
            ),
            Self::Storage => (
                StatusCode::SERVICE_UNAVAILABLE,
                1405,
                "manager bootstrap unavailable",
                false,
            ),
        };
        auth_error_response(status, code, message, retry)
    }
}

impl IntoResponse for LoginHttpError {
    fn into_response(self) -> Response {
        let (status, code, message, retry_after) = match self {
            Self::Uninitialized => (
                StatusCode::CONFLICT,
                1411,
                "manager credential is not initialized",
                None,
            ),
            Self::InvalidPassword => (
                StatusCode::UNAUTHORIZED,
                1412,
                "invalid manager password",
                None,
            ),
            Self::Busy => (
                StatusCode::TOO_MANY_REQUESTS,
                1413,
                "manager login is temporarily limited",
                Some(1),
            ),
            Self::SourceRateLimited(retry_after) => (
                StatusCode::TOO_MANY_REQUESTS,
                1417,
                "manager login source is temporarily locked",
                Some(retry_after),
            ),
            Self::GlobalRateLimited(retry_after) => (
                StatusCode::TOO_MANY_REQUESTS,
                1418,
                "manager login anomaly protection is active",
                Some(retry_after),
            ),
            Self::ManagerTotpUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1479,
                "manager TOTP unavailable",
                None,
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1414,
                "manager credential unavailable",
                None,
            ),
            Self::Storage => (
                StatusCode::SERVICE_UNAVAILABLE,
                1415,
                "manager login session unavailable",
                None,
            ),
            Self::InvalidRequest => (
                StatusCode::UNPROCESSABLE_ENTITY,
                1416,
                "login request is invalid",
                None,
            ),
        };
        auth_error_response_with_retry_after(status, code, message, retry_after)
    }
}

impl IntoResponse for ManagerTotpHttpError {
    fn into_response(self) -> Response {
        let (status, code, message, retry_after) = match self {
            Self::Required => (
                StatusCode::PRECONDITION_REQUIRED,
                1471,
                "manager TOTP is required",
                None,
            ),
            Self::Invalid => (
                StatusCode::UNAUTHORIZED,
                1472,
                "manager TOTP is invalid",
                None,
            ),
            Self::StepReplayed(retry_after) => (
                StatusCode::CONFLICT,
                1473,
                "manager TOTP step was already used",
                Some(retry_after),
            ),
            Self::StepStale(retry_after) => (
                StatusCode::CONFLICT,
                1474,
                "manager TOTP step is stale",
                Some(retry_after),
            ),
            Self::SourceRateLimited(retry_after) => (
                StatusCode::TOO_MANY_REQUESTS,
                1475,
                "manager TOTP source is temporarily locked",
                Some(retry_after),
            ),
            Self::GlobalRateLimited(retry_after) => (
                StatusCode::TOO_MANY_REQUESTS,
                1476,
                "manager TOTP anomaly protection is active",
                Some(retry_after),
            ),
            Self::ChallengeInvalidOrExpired => (
                StatusCode::UNAUTHORIZED,
                1477,
                "manager TOTP challenge is invalid or expired",
                None,
            ),
            Self::ChallengeAttemptsExhausted => (
                StatusCode::TOO_MANY_REQUESTS,
                1478,
                "manager TOTP challenge attempts are exhausted",
                None,
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1479,
                "manager TOTP unavailable",
                None,
            ),
            Self::StateConflict => (
                StatusCode::CONFLICT,
                1480,
                "manager TOTP state changed concurrently",
                None,
            ),
            Self::CurrentPasswordInvalid => (
                StatusCode::UNAUTHORIZED,
                1481,
                "current manager password is invalid",
                None,
            ),
            Self::RecoveryCredentialsInvalid => (
                StatusCode::UNAUTHORIZED,
                1482,
                "manager TOTP recovery credentials are invalid",
                None,
            ),
            Self::Busy => (
                StatusCode::TOO_MANY_REQUESTS,
                1483,
                "manager TOTP operation is busy",
                Some(1),
            ),
            Self::Storage => (
                StatusCode::SERVICE_UNAVAILABLE,
                1484,
                "manager TOTP storage unavailable",
                None,
            ),
            Self::RequestInvalid => (
                StatusCode::UNPROCESSABLE_ENTITY,
                1485,
                "manager TOTP request is invalid",
                None,
            ),
            Self::ReauthRequired => (
                StatusCode::FORBIDDEN,
                1491,
                "manager secret governance reauthentication is required",
                None,
            ),
            Self::ReauthMethodChanged => (
                StatusCode::CONFLICT,
                1492,
                "manager reauthentication method changed",
                None,
            ),
        };
        auth_error_response_with_retry_after(status, code, message, retry_after)
    }
}

impl IntoResponse for RotatePasswordHttpError {
    fn into_response(self) -> Response {
        let (status, code, message, retry) = match self {
            Self::InvalidCurrentPassword => (
                StatusCode::UNAUTHORIZED,
                1421,
                "current password is invalid",
                false,
            ),
            Self::InvalidNewPassword => (
                StatusCode::UNPROCESSABLE_ENTITY,
                1422,
                "new password does not satisfy policy",
                false,
            ),
            Self::SamePassword => (
                StatusCode::UNPROCESSABLE_ENTITY,
                1423,
                "new password must differ from current password",
                false,
            ),
            Self::Busy => (
                StatusCode::TOO_MANY_REQUESTS,
                1424,
                "password operation is busy",
                true,
            ),
            Self::EpochConflict => (
                StatusCode::CONFLICT,
                1425,
                "manager credential changed concurrently",
                false,
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1426,
                "password rotation unavailable",
                false,
            ),
        };
        auth_error_response(status, code, message, retry)
    }
}

impl IntoResponse for AccessHttpError {
    fn into_response(self) -> Response {
        let (code, message) = match self {
            Self::Invalid => (1441, "manager browser session invalid or expired"),
            Self::Unavailable => (1443, "manager access temporarily unavailable"),
            Self::Replay => (1444, "manager session integrity failure"),
        };
        let status = if matches!(self, Self::Unavailable) {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::UNAUTHORIZED
        };
        auth_error_response(status, code, message, false)
    }
}

impl IntoResponse for BrowserBoundaryHttpError {
    fn into_response(self) -> Response {
        auth_error_response(
            StatusCode::FORBIDDEN,
            1461,
            "manager auth browser request rejected",
            false,
        )
    }
}

impl IntoResponse for LogoutHttpError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::InvalidCredential => (
                StatusCode::UNAUTHORIZED,
                1433,
                "manager credential no longer valid",
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                1451,
                "manager logout unavailable",
            ),
        };
        auth_error_response(status, code, message, false)
    }
}

fn auth_error_response(
    status: StatusCode,
    code: u16,
    message: &'static str,
    retry_after: bool,
) -> Response {
    auth_error_response_with_retry_after(status, code, message, retry_after.then_some(1))
}

fn auth_error_response_with_retry_after(
    status: StatusCode,
    code: u16,
    message: &'static str,
    retry_after: Option<u64>,
) -> Response {
    let mut response = (status, Json(json!({ "code": code, "msg": message }))).into_response();
    if let Some(retry_after) = retry_after {
        if let Ok(value) = HeaderValue::from_str(&retry_after.to_string()) {
            response.headers_mut().insert(RETRY_AFTER, value);
        }
    }
    response
}

impl From<BootstrapError> for BootstrapHttpError {
    fn from(error: BootstrapError) -> Self {
        match error {
            BootstrapError::AlreadyInitialized => Self::AlreadyInitialized,
            BootstrapError::PasswordPolicy(_) => Self::InvalidRequest,
            BootstrapError::Busy => Self::Busy,
            BootstrapError::Unavailable => Self::Unavailable,
            BootstrapError::Storage => Self::Storage,
        }
    }
}

impl From<LoginPasswordError> for LoginHttpError {
    fn from(error: LoginPasswordError) -> Self {
        match error {
            LoginPasswordError::Uninitialized => Self::Uninitialized,
            LoginPasswordError::InvalidPassword => Self::InvalidPassword,
            LoginPasswordError::SourceRateLimited { retry_after } => {
                Self::SourceRateLimited(retry_after)
            }
            LoginPasswordError::GlobalRateLimited { retry_after } => {
                Self::GlobalRateLimited(retry_after)
            }
            LoginPasswordError::Busy => Self::Busy,
            LoginPasswordError::ManagerTotpUnavailable => Self::ManagerTotpUnavailable,
            LoginPasswordError::Unavailable => Self::Unavailable,
            LoginPasswordError::Storage => Self::Storage,
        }
    }
}

impl From<ManagerTotpVerificationError> for ManagerTotpHttpError {
    fn from(error: ManagerTotpVerificationError) -> Self {
        match error {
            ManagerTotpVerificationError::Required => Self::Required,
            ManagerTotpVerificationError::Invalid => Self::Invalid,
            ManagerTotpVerificationError::StepReplayed { retry_after } => {
                Self::StepReplayed(retry_after)
            }
            ManagerTotpVerificationError::StepStale { retry_after } => Self::StepStale(retry_after),
            ManagerTotpVerificationError::SourceRateLimited { retry_after } => {
                Self::SourceRateLimited(retry_after)
            }
            ManagerTotpVerificationError::GlobalRateLimited { retry_after } => {
                Self::GlobalRateLimited(retry_after)
            }
            ManagerTotpVerificationError::ChallengeInvalidOrExpired => {
                Self::ChallengeInvalidOrExpired
            }
            ManagerTotpVerificationError::ChallengeAttemptsExhausted => {
                Self::ChallengeAttemptsExhausted
            }
            ManagerTotpVerificationError::Unavailable => Self::Unavailable,
            ManagerTotpVerificationError::StateConflict => Self::StateConflict,
            ManagerTotpVerificationError::CurrentPasswordInvalid => Self::CurrentPasswordInvalid,
            ManagerTotpVerificationError::RecoveryCredentialsInvalid => {
                Self::RecoveryCredentialsInvalid
            }
            ManagerTotpVerificationError::Busy => Self::Busy,
            ManagerTotpVerificationError::Storage => Self::Storage,
            ManagerTotpVerificationError::RequestInvalid => Self::RequestInvalid,
            ManagerTotpVerificationError::ReauthRequired => Self::ReauthRequired,
            ManagerTotpVerificationError::ReauthMethodChanged => Self::ReauthMethodChanged,
        }
    }
}

impl From<AccessTokenError> for AccessHttpError {
    fn from(error: AccessTokenError) -> Self {
        match error {
            AccessTokenError::Invalid => Self::Invalid,
            AccessTokenError::Replay => Self::Replay,
            AccessTokenError::Unavailable | AccessTokenError::Storage => Self::Unavailable,
        }
    }
}

impl From<LogoutError> for LogoutHttpError {
    fn from(error: LogoutError) -> Self {
        match error {
            LogoutError::InvalidCredential => Self::InvalidCredential,
            LogoutError::Unavailable | LogoutError::Storage => Self::Unavailable,
        }
    }
}
