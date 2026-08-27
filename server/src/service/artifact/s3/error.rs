use std::{error::Error as StdError, fmt, io};

use aws_sdk_s3::error::{ProvideErrorMetadata, SdkError};

pub(crate) const ARTIFACT_S3_MAX_ATTEMPTS: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ArtifactObjectOperation {
    StartupProbe,
    Head,
    Get,
    Put,
    CreateMultipart,
    UploadPart,
    CompleteMultipart,
    AbortMultipart,
    Delete,
    List,
}

impl ArtifactObjectOperation {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 10] = [
        Self::StartupProbe,
        Self::Head,
        Self::Get,
        Self::Put,
        Self::CreateMultipart,
        Self::UploadPart,
        Self::CompleteMultipart,
        Self::AbortMultipart,
        Self::Delete,
        Self::List,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::StartupProbe => "STARTUP_PROBE",
            Self::Head => "HEAD",
            Self::Get => "GET",
            Self::Put => "PUT",
            Self::CreateMultipart => "CREATE_MULTIPART",
            Self::UploadPart => "UPLOAD_PART",
            Self::CompleteMultipart => "COMPLETE_MULTIPART",
            Self::AbortMultipart => "ABORT_MULTIPART",
            Self::Delete => "DELETE",
            Self::List => "LIST",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ArtifactRuntimeErrorClass {
    Authentication,
    Authorization,
    Timeout,
    Throttled,
    Transport,
    Tls,
    RedirectRejected,
    ServiceUnavailable,
    ProtocolIncompatible,
    NotFound,
    Conflict,
    Corrupt,
    Cancelled,
    Unknown,
}

impl ArtifactRuntimeErrorClass {
    pub(crate) const ALL: [Self; 14] = [
        Self::Authentication,
        Self::Authorization,
        Self::Timeout,
        Self::Throttled,
        Self::Transport,
        Self::Tls,
        Self::RedirectRejected,
        Self::ServiceUnavailable,
        Self::ProtocolIncompatible,
        Self::NotFound,
        Self::Conflict,
        Self::Corrupt,
        Self::Cancelled,
        Self::Unknown,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Authentication => "AUTHENTICATION",
            Self::Authorization => "AUTHORIZATION",
            Self::Timeout => "TIMEOUT",
            Self::Throttled => "THROTTLED",
            Self::Transport => "TRANSPORT",
            Self::Tls => "TLS",
            Self::RedirectRejected => "REDIRECT_REJECTED",
            Self::ServiceUnavailable => "SERVICE_UNAVAILABLE",
            Self::ProtocolIncompatible => "PROTOCOL_INCOMPATIBLE",
            Self::NotFound => "NOT_FOUND",
            Self::Conflict => "CONFLICT",
            Self::Corrupt => "CORRUPT",
            Self::Cancelled => "CANCELLED",
            Self::Unknown => "UNKNOWN",
        }
    }

    pub(crate) const fn degrades_storage(self) -> bool {
        !matches!(self, Self::NotFound | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ArtifactS3ServiceCode {
    AccessDenied,
    AuthorizationHeaderMalformed,
    ConditionalRequestConflict,
    ExpiredToken,
    InternalError,
    InvalidAccessKeyId,
    InvalidRequest,
    NoSuchBucket,
    NoSuchKey,
    NotImplemented,
    PermanentRedirect,
    PreconditionFailed,
    RequestTimeout,
    ServiceUnavailable,
    SignatureDoesNotMatch,
    SlowDown,
    TemporaryRedirect,
    Throttling,
    #[default]
    Unknown,
}

impl ArtifactS3ServiceCode {
    pub(crate) fn from_sdk(value: Option<&str>) -> Self {
        match value {
            Some("AccessDenied") => Self::AccessDenied,
            Some("AuthorizationHeaderMalformed") => Self::AuthorizationHeaderMalformed,
            Some("ConditionalRequestConflict") => Self::ConditionalRequestConflict,
            Some("ExpiredToken") => Self::ExpiredToken,
            Some("InternalError") => Self::InternalError,
            Some("InvalidAccessKeyId") => Self::InvalidAccessKeyId,
            Some("InvalidRequest") => Self::InvalidRequest,
            Some("NoSuchBucket") => Self::NoSuchBucket,
            Some("NoSuchKey") => Self::NoSuchKey,
            Some("NotImplemented") => Self::NotImplemented,
            Some("PermanentRedirect") => Self::PermanentRedirect,
            Some("PreconditionFailed") => Self::PreconditionFailed,
            Some("RequestTimeout") => Self::RequestTimeout,
            Some("ServiceUnavailable") => Self::ServiceUnavailable,
            Some("SignatureDoesNotMatch") => Self::SignatureDoesNotMatch,
            Some("SlowDown") => Self::SlowDown,
            Some("TemporaryRedirect") => Self::TemporaryRedirect,
            Some("Throttling") => Self::Throttling,
            _ => Self::Unknown,
        }
    }

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::AccessDenied => "AccessDenied",
            Self::AuthorizationHeaderMalformed => "AuthorizationHeaderMalformed",
            Self::ConditionalRequestConflict => "ConditionalRequestConflict",
            Self::ExpiredToken => "ExpiredToken",
            Self::InternalError => "InternalError",
            Self::InvalidAccessKeyId => "InvalidAccessKeyId",
            Self::InvalidRequest => "InvalidRequest",
            Self::NoSuchBucket => "NoSuchBucket",
            Self::NoSuchKey => "NoSuchKey",
            Self::NotImplemented => "NotImplemented",
            Self::PermanentRedirect => "PermanentRedirect",
            Self::PreconditionFailed => "PreconditionFailed",
            Self::RequestTimeout => "RequestTimeout",
            Self::ServiceUnavailable => "ServiceUnavailable",
            Self::SignatureDoesNotMatch => "SignatureDoesNotMatch",
            Self::SlowDown => "SlowDown",
            Self::TemporaryRedirect => "TemporaryRedirect",
            Self::Throttling => "Throttling",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtifactS3FailureKind {
    Construction,
    Timeout,
    Transport,
    Tls,
    Protocol,
    Service,
    #[cfg(test)]
    Corrupt,
    Cancelled,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactS3FailureObservation {
    pub(crate) kind: ArtifactS3FailureKind,
    pub(crate) http_status: Option<u16>,
    pub(crate) service_code: ArtifactS3ServiceCode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactS3RuntimeError {
    pub(crate) operation: ArtifactObjectOperation,
    pub(crate) class: ArtifactRuntimeErrorClass,
    pub(crate) http_status: Option<u16>,
    pub(crate) service_code: ArtifactS3ServiceCode,
    pub(crate) attempt: u8,
    pub(crate) retryable: bool,
}

impl ArtifactS3RuntimeError {
    pub(crate) fn classify(
        operation: ArtifactObjectOperation,
        attempt: u8,
        observation: ArtifactS3FailureObservation,
    ) -> Self {
        let http_status = observation
            .http_status
            .filter(|status| (100..=599).contains(status));
        let class = classify_error(observation.kind, http_status, observation.service_code);
        Self {
            operation,
            class,
            http_status,
            service_code: observation.service_code,
            attempt: attempt.clamp(1, ARTIFACT_S3_MAX_ATTEMPTS),
            retryable: is_retryable(class, http_status),
        }
    }

    pub(crate) fn from_sdk<E>(
        operation: ArtifactObjectOperation,
        attempt: u8,
        error: &SdkError<E>,
    ) -> Self
    where
        E: ProvideErrorMetadata,
    {
        let http_status = error
            .raw_response()
            .map(|response| response.status().as_u16());
        let service_code = ArtifactS3ServiceCode::from_sdk(error.code());
        let kind = match error {
            SdkError::ConstructionFailure(_) => ArtifactS3FailureKind::Construction,
            SdkError::TimeoutError(_) => ArtifactS3FailureKind::Timeout,
            SdkError::DispatchFailure(dispatch) if dispatch.is_timeout() => {
                ArtifactS3FailureKind::Timeout
            }
            SdkError::DispatchFailure(dispatch)
                if dispatch
                    .as_connector_error()
                    .is_some_and(dispatch_has_tls_io) =>
            {
                ArtifactS3FailureKind::Tls
            }
            SdkError::DispatchFailure(dispatch) if dispatch.is_user() => {
                ArtifactS3FailureKind::Protocol
            }
            SdkError::DispatchFailure(_) => ArtifactS3FailureKind::Transport,
            SdkError::ResponseError(_) => ArtifactS3FailureKind::Protocol,
            SdkError::ServiceError(_) => ArtifactS3FailureKind::Service,
            _ => ArtifactS3FailureKind::Unknown,
        };
        Self::classify(
            operation,
            attempt,
            ArtifactS3FailureObservation {
                kind,
                http_status,
                service_code,
            },
        )
    }

    pub(crate) fn emit_log(self) {
        crate::warn_event!(
            "artifact.s3_operation_failed",
            backend = "S3",
            operation = self.operation.as_str(),
            class = self.class.as_str(),
            http_status = self.http_status.unwrap_or(0),
            service_code = self.service_code.as_str(),
            attempt = self.attempt,
            retryable = self.retryable,
        );
    }
}

impl fmt::Debug for ArtifactS3RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3RuntimeError")
            .field("operation", &self.operation.as_str())
            .field("class", &self.class.as_str())
            .field("http_status", &self.http_status)
            .field("service_code", &self.service_code.as_str())
            .field("attempt", &self.attempt)
            .field("retryable", &self.retryable)
            .finish()
    }
}

impl fmt::Display for ArtifactS3RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Artifact S3 operation failed")
    }
}

impl StdError for ArtifactS3RuntimeError {}

fn classify_error(
    kind: ArtifactS3FailureKind,
    status: Option<u16>,
    code: ArtifactS3ServiceCode,
) -> ArtifactRuntimeErrorClass {
    use ArtifactRuntimeErrorClass as Class;
    use ArtifactS3ServiceCode as Code;

    match kind {
        ArtifactS3FailureKind::Cancelled => return Class::Cancelled,
        #[cfg(test)]
        ArtifactS3FailureKind::Corrupt => return Class::Corrupt,
        ArtifactS3FailureKind::Timeout => return Class::Timeout,
        ArtifactS3FailureKind::Tls => return Class::Tls,
        ArtifactS3FailureKind::Transport => return Class::Transport,
        ArtifactS3FailureKind::Construction | ArtifactS3FailureKind::Protocol => {
            return Class::ProtocolIncompatible;
        }
        ArtifactS3FailureKind::Unknown => return Class::Unknown,
        ArtifactS3FailureKind::Service => {}
    }
    if status.is_some_and(|status| (300..=399).contains(&status)) {
        return Class::RedirectRejected;
    }
    // A missing bucket makes the configured storage namespace unavailable;
    // it must never be mistaken for an individual missing Artifact object.
    if code == Code::NoSuchBucket {
        return Class::ServiceUnavailable;
    }
    match status {
        Some(401) => return Class::Authentication,
        Some(403) => {
            return match code {
                Code::InvalidAccessKeyId | Code::SignatureDoesNotMatch | Code::ExpiredToken => {
                    Class::Authentication
                }
                _ => Class::Authorization,
            };
        }
        Some(404) => return Class::NotFound,
        Some(409 | 412) => return Class::Conflict,
        Some(429) => return Class::Throttled,
        Some(status) if status >= 500 => return Class::ServiceUnavailable,
        _ => {}
    }
    match code {
        Code::InvalidAccessKeyId | Code::SignatureDoesNotMatch | Code::ExpiredToken => {
            Class::Authentication
        }
        Code::AccessDenied => Class::Authorization,
        Code::RequestTimeout => Class::Timeout,
        Code::SlowDown | Code::Throttling => Class::Throttled,
        Code::PermanentRedirect | Code::TemporaryRedirect => Class::RedirectRejected,
        Code::ServiceUnavailable | Code::InternalError => Class::ServiceUnavailable,
        Code::NoSuchBucket => Class::ServiceUnavailable,
        Code::NoSuchKey => Class::NotFound,
        Code::ConditionalRequestConflict | Code::PreconditionFailed => Class::Conflict,
        Code::AuthorizationHeaderMalformed | Code::InvalidRequest | Code::NotImplemented => {
            Class::ProtocolIncompatible
        }
        Code::Unknown => Class::Unknown,
    }
}

fn is_retryable(class: ArtifactRuntimeErrorClass, status: Option<u16>) -> bool {
    (match class {
        ArtifactRuntimeErrorClass::Timeout
        | ArtifactRuntimeErrorClass::Throttled
        | ArtifactRuntimeErrorClass::Transport
        | ArtifactRuntimeErrorClass::Tls
        | ArtifactRuntimeErrorClass::ServiceUnavailable => true,
        ArtifactRuntimeErrorClass::Conflict
        | ArtifactRuntimeErrorClass::RedirectRejected
        | ArtifactRuntimeErrorClass::Authentication
        | ArtifactRuntimeErrorClass::Authorization
        | ArtifactRuntimeErrorClass::ProtocolIncompatible
        | ArtifactRuntimeErrorClass::NotFound
        | ArtifactRuntimeErrorClass::Corrupt
        | ArtifactRuntimeErrorClass::Cancelled
        | ArtifactRuntimeErrorClass::Unknown => false,
    }) && !matches!(status, Some(300..=399 | 409 | 412))
}

fn dispatch_has_tls_io(dispatch: &aws_sdk_s3::error::ConnectorError) -> bool {
    let mut source = dispatch.source();
    while let Some(error) = source {
        if error.downcast_ref::<io::Error>().is_some_and(|error| {
            matches!(
                error.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::Other
            )
        }) {
            return true;
        }
        source = error.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observed(status: u16, code: ArtifactS3ServiceCode) -> ArtifactS3FailureObservation {
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Service,
            http_status: Some(status),
            service_code: code,
        }
    }

    #[test]
    fn all_fourteen_classes_cross_all_ten_operations_without_free_form_data() {
        let forbidden = [
            "https://s3.internal.invalid",
            "artifact-bucket",
            "secret-value",
            "objects/v1/",
        ];
        let mut cells = 0;
        for operation in ArtifactObjectOperation::ALL {
            for class in ArtifactRuntimeErrorClass::ALL {
                let error = ArtifactS3RuntimeError {
                    operation,
                    class,
                    http_status: Some(503),
                    service_code: ArtifactS3ServiceCode::ServiceUnavailable,
                    attempt: ARTIFACT_S3_MAX_ATTEMPTS,
                    retryable: matches!(class, ArtifactRuntimeErrorClass::ServiceUnavailable),
                };
                let debug = format!("{error:?}");
                assert!(debug.contains(operation.as_str()));
                assert!(debug.contains(class.as_str()));
                assert!(forbidden.iter().all(|value| !debug.contains(value)));
                cells += 1;
            }
        }
        assert_eq!(cells, 140);
    }

    #[test]
    fn service_status_code_and_failure_kind_mapping_is_closed_and_exact() {
        let cases = [
            (
                observed(401, ArtifactS3ServiceCode::Unknown),
                ArtifactRuntimeErrorClass::Authentication,
                false,
            ),
            (
                observed(403, ArtifactS3ServiceCode::AccessDenied),
                ArtifactRuntimeErrorClass::Authorization,
                false,
            ),
            (
                observed(403, ArtifactS3ServiceCode::InvalidAccessKeyId),
                ArtifactRuntimeErrorClass::Authentication,
                false,
            ),
            (
                observed(404, ArtifactS3ServiceCode::NoSuchKey),
                ArtifactRuntimeErrorClass::NotFound,
                false,
            ),
            (
                observed(404, ArtifactS3ServiceCode::NoSuchBucket),
                ArtifactRuntimeErrorClass::ServiceUnavailable,
                true,
            ),
            (
                observed(409, ArtifactS3ServiceCode::ConditionalRequestConflict),
                ArtifactRuntimeErrorClass::Conflict,
                false,
            ),
            (
                observed(412, ArtifactS3ServiceCode::PreconditionFailed),
                ArtifactRuntimeErrorClass::Conflict,
                false,
            ),
            (
                observed(429, ArtifactS3ServiceCode::SlowDown),
                ArtifactRuntimeErrorClass::Throttled,
                true,
            ),
            (
                observed(500, ArtifactS3ServiceCode::InternalError),
                ArtifactRuntimeErrorClass::ServiceUnavailable,
                true,
            ),
            (
                observed(503, ArtifactS3ServiceCode::ServiceUnavailable),
                ArtifactRuntimeErrorClass::ServiceUnavailable,
                true,
            ),
            (
                observed(307, ArtifactS3ServiceCode::TemporaryRedirect),
                ArtifactRuntimeErrorClass::RedirectRejected,
                false,
            ),
        ];
        for (observation, class, retryable) in cases {
            let error =
                ArtifactS3RuntimeError::classify(ArtifactObjectOperation::Put, 9, observation);
            assert_eq!(error.class, class);
            assert_eq!(error.retryable, retryable);
            assert_eq!(error.attempt, ARTIFACT_S3_MAX_ATTEMPTS);
        }

        for (kind, class, retryable) in [
            (
                ArtifactS3FailureKind::Timeout,
                ArtifactRuntimeErrorClass::Timeout,
                true,
            ),
            (
                ArtifactS3FailureKind::Transport,
                ArtifactRuntimeErrorClass::Transport,
                true,
            ),
            (
                ArtifactS3FailureKind::Tls,
                ArtifactRuntimeErrorClass::Tls,
                true,
            ),
            (
                ArtifactS3FailureKind::Protocol,
                ArtifactRuntimeErrorClass::ProtocolIncompatible,
                false,
            ),
            (
                ArtifactS3FailureKind::Corrupt,
                ArtifactRuntimeErrorClass::Corrupt,
                false,
            ),
            (
                ArtifactS3FailureKind::Cancelled,
                ArtifactRuntimeErrorClass::Cancelled,
                false,
            ),
        ] {
            let error = ArtifactS3RuntimeError::classify(
                ArtifactObjectOperation::Get,
                1,
                ArtifactS3FailureObservation {
                    kind,
                    http_status: None,
                    service_code: ArtifactS3ServiceCode::Unknown,
                },
            );
            assert_eq!(error.class, class);
            assert_eq!(error.retryable, retryable);
        }
    }

    #[test]
    fn unknown_service_messages_never_become_codes_or_error_text() {
        let code = ArtifactS3ServiceCode::from_sdk(Some(
            "AccessDenied: endpoint=https://secret.invalid credential=secret-value",
        ));
        assert_eq!(code, ArtifactS3ServiceCode::Unknown);
        let error = ArtifactS3RuntimeError::classify(
            ArtifactObjectOperation::StartupProbe,
            1,
            ArtifactS3FailureObservation {
                kind: ArtifactS3FailureKind::Service,
                http_status: Some(418),
                service_code: code,
            },
        );
        assert_eq!(error.class, ArtifactRuntimeErrorClass::Unknown);
        assert_eq!(error.to_string(), "Artifact S3 operation failed");
        assert!(!format!("{error:?}").contains("secret"));
    }

    #[test]
    fn degradation_classes_exclude_only_item_missing_and_cancellation() {
        for class in ArtifactRuntimeErrorClass::ALL {
            assert_eq!(
                class.degrades_storage(),
                !matches!(
                    class,
                    ArtifactRuntimeErrorClass::NotFound | ArtifactRuntimeErrorClass::Cancelled
                )
            );
        }
    }
}
