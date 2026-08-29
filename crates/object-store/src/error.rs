use std::{error::Error as StdError, fmt};

use crate::store::BackendKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectStoreOperation {
    Construct,
    Startup,
    Capacity,
    Head,
    OpenRead,
    BeginWrite,
    AppendWrite,
    FinishWrite,
    AbortWrite,
    Delete,
    Scan,
    CreateMultipart,
    UploadPart,
    CompleteMultipart,
    AbortMultipart,
}

impl ObjectStoreOperation {
    pub const ALL: [Self; 15] = [
        Self::Construct,
        Self::Startup,
        Self::Capacity,
        Self::Head,
        Self::OpenRead,
        Self::BeginWrite,
        Self::AppendWrite,
        Self::FinishWrite,
        Self::AbortWrite,
        Self::Delete,
        Self::Scan,
        Self::CreateMultipart,
        Self::UploadPart,
        Self::CompleteMultipart,
        Self::AbortMultipart,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Construct => "CONSTRUCT",
            Self::Startup => "STARTUP",
            Self::Capacity => "CAPACITY",
            Self::Head => "HEAD",
            Self::OpenRead => "OPEN_READ",
            Self::BeginWrite => "BEGIN_WRITE",
            Self::AppendWrite => "APPEND_WRITE",
            Self::FinishWrite => "FINISH_WRITE",
            Self::AbortWrite => "ABORT_WRITE",
            Self::Delete => "DELETE",
            Self::Scan => "SCAN",
            Self::CreateMultipart => "CREATE_MULTIPART",
            Self::UploadPart => "UPLOAD_PART",
            Self::CompleteMultipart => "COMPLETE_MULTIPART",
            Self::AbortMultipart => "ABORT_MULTIPART",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectStoreErrorKind {
    InvalidInput,
    NotFound,
    AlreadyExists,
    PreconditionFailed,
    Cancelled,
    Timeout,
    Authentication,
    Authorization,
    Throttled,
    Transport,
    Tls,
    RedirectRejected,
    ServiceUnavailable,
    Protocol,
    Corrupt,
    Capacity,
    BackendUnavailable,
    Unknown,
}

impl ObjectStoreErrorKind {
    pub const ALL: [Self; 18] = [
        Self::InvalidInput,
        Self::NotFound,
        Self::AlreadyExists,
        Self::PreconditionFailed,
        Self::Cancelled,
        Self::Timeout,
        Self::Authentication,
        Self::Authorization,
        Self::Throttled,
        Self::Transport,
        Self::Tls,
        Self::RedirectRejected,
        Self::ServiceUnavailable,
        Self::Protocol,
        Self::Corrupt,
        Self::Capacity,
        Self::BackendUnavailable,
        Self::Unknown,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidInput => "INVALID_INPUT",
            Self::NotFound => "NOT_FOUND",
            Self::AlreadyExists => "ALREADY_EXISTS",
            Self::PreconditionFailed => "PRECONDITION_FAILED",
            Self::Cancelled => "CANCELLED",
            Self::Timeout => "TIMEOUT",
            Self::Authentication => "AUTHENTICATION",
            Self::Authorization => "AUTHORIZATION",
            Self::Throttled => "THROTTLED",
            Self::Transport => "TRANSPORT",
            Self::Tls => "TLS",
            Self::RedirectRejected => "REDIRECT_REJECTED",
            Self::ServiceUnavailable => "SERVICE_UNAVAILABLE",
            Self::Protocol => "PROTOCOL",
            Self::Corrupt => "CORRUPT",
            Self::Capacity => "CAPACITY",
            Self::BackendUnavailable => "BACKEND_UNAVAILABLE",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ServiceErrorCode {
    AccessDenied,
    ConditionalConflict,
    ExpiredCredential,
    InvalidCredential,
    MissingContainer,
    MissingObject,
    PreconditionFailed,
    RequestTimeout,
    ServiceUnavailable,
    SlowDown,
    #[default]
    Unknown,
}

impl ServiceErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AccessDenied => "AccessDenied",
            Self::ConditionalConflict => "ConditionalConflict",
            Self::ExpiredCredential => "ExpiredCredential",
            Self::InvalidCredential => "InvalidCredential",
            Self::MissingContainer => "MissingContainer",
            Self::MissingObject => "MissingObject",
            Self::PreconditionFailed => "PreconditionFailed",
            Self::RequestTimeout => "RequestTimeout",
            Self::ServiceUnavailable => "ServiceUnavailable",
            Self::SlowDown => "SlowDown",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ObjectStoreError {
    backend: BackendKind,
    operation: ObjectStoreOperation,
    kind: ObjectStoreErrorKind,
    http_status: Option<u16>,
    service_code: ServiceErrorCode,
    attempt: u8,
    retryable: bool,
}

impl ObjectStoreError {
    pub fn new(
        backend: BackendKind,
        operation: ObjectStoreOperation,
        kind: ObjectStoreErrorKind,
    ) -> Self {
        Self {
            backend,
            operation,
            kind,
            http_status: None,
            service_code: ServiceErrorCode::Unknown,
            attempt: 1,
            retryable: false,
        }
    }

    pub fn with_transport_facts(
        mut self,
        http_status: Option<u16>,
        service_code: ServiceErrorCode,
        attempt: u8,
        retryable: bool,
    ) -> Self {
        self.http_status = http_status.filter(|status| (100..=599).contains(status));
        self.service_code = service_code;
        self.attempt = attempt.max(1);
        self.retryable = retryable;
        self
    }

    pub const fn backend(&self) -> BackendKind {
        self.backend
    }

    pub const fn operation(&self) -> ObjectStoreOperation {
        self.operation
    }

    pub const fn kind(&self) -> ObjectStoreErrorKind {
        self.kind
    }

    pub const fn http_status(&self) -> Option<u16> {
        self.http_status
    }

    pub const fn service_code(&self) -> ServiceErrorCode {
        self.service_code
    }

    pub const fn attempt(&self) -> u8 {
        self.attempt
    }

    pub const fn retryable(&self) -> bool {
        self.retryable
    }
}

impl fmt::Debug for ObjectStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ObjectStoreError")
            .field("backend", &self.backend)
            .field("operation", &self.operation.as_str())
            .field("kind", &self.kind.as_str())
            .field("http_status", &self.http_status)
            .field("service_code", &self.service_code)
            .field("attempt", &self.attempt)
            .field("retryable", &self.retryable)
            .finish()
    }
}

impl fmt::Display for ObjectStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "object-store {} operation failed ({})",
            self.operation.as_str(),
            self.kind.as_str()
        )
    }
}

impl StdError for ObjectStoreError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_structured_error_debug_and_display_is_low_cardinality() {
        for backend in [BackendKind::Local, BackendKind::S3] {
            for operation in ObjectStoreOperation::ALL {
                for kind in ObjectStoreErrorKind::ALL {
                    let error = ObjectStoreError::new(backend, operation, kind)
                        .with_transport_facts(Some(503), ServiceErrorCode::SlowDown, 3, true);
                    let output = format!("{error:?} {error}");
                    for forbidden in [
                        "https://private-endpoint.example",
                        "private-bucket",
                        "private/prefix",
                        "objects/v1/private-key",
                        "/srv/private-root",
                        "private-request",
                        "private-payload",
                        "private-hash",
                        "private-access-key",
                        "private-secret-key",
                    ] {
                        assert!(!output.contains(forbidden));
                    }
                }
            }
        }
    }
}
