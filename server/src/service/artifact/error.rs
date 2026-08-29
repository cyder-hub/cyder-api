use cyder_object_store::{ObjectStoreError, ObjectStoreErrorKind};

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

pub(crate) const fn classify_object_store_error(
    error: &ObjectStoreError,
) -> ArtifactRuntimeErrorClass {
    match error.kind() {
        ObjectStoreErrorKind::Authentication => ArtifactRuntimeErrorClass::Authentication,
        ObjectStoreErrorKind::Authorization => ArtifactRuntimeErrorClass::Authorization,
        ObjectStoreErrorKind::Timeout => ArtifactRuntimeErrorClass::Timeout,
        ObjectStoreErrorKind::Throttled => ArtifactRuntimeErrorClass::Throttled,
        ObjectStoreErrorKind::Transport => ArtifactRuntimeErrorClass::Transport,
        ObjectStoreErrorKind::Tls => ArtifactRuntimeErrorClass::Tls,
        ObjectStoreErrorKind::RedirectRejected => ArtifactRuntimeErrorClass::RedirectRejected,
        ObjectStoreErrorKind::ServiceUnavailable
        | ObjectStoreErrorKind::Capacity
        | ObjectStoreErrorKind::BackendUnavailable => ArtifactRuntimeErrorClass::ServiceUnavailable,
        ObjectStoreErrorKind::InvalidInput | ObjectStoreErrorKind::Protocol => {
            ArtifactRuntimeErrorClass::ProtocolIncompatible
        }
        ObjectStoreErrorKind::NotFound => ArtifactRuntimeErrorClass::NotFound,
        ObjectStoreErrorKind::AlreadyExists | ObjectStoreErrorKind::PreconditionFailed => {
            ArtifactRuntimeErrorClass::Conflict
        }
        ObjectStoreErrorKind::Corrupt => ArtifactRuntimeErrorClass::Corrupt,
        ObjectStoreErrorKind::Cancelled => ArtifactRuntimeErrorClass::Cancelled,
        ObjectStoreErrorKind::Unknown => ArtifactRuntimeErrorClass::Unknown,
    }
}

pub(crate) fn log_object_store_error(error: ObjectStoreError) {
    let class = classify_object_store_error(&error);
    crate::warn_event!(
        "artifact.object_store_operation_failed",
        backend = error.backend().as_str(),
        operation = error.operation().as_str(),
        class = class.as_str(),
        http_status = error.http_status().unwrap_or(0),
        service_code = error.service_code().as_str(),
        attempt = error.attempt(),
        retryable = error.retryable(),
    );
}

#[cfg(test)]
mod tests {
    use cyder_object_store::{BackendKind, ObjectStoreOperation};

    use super::*;

    #[test]
    fn object_store_error_kinds_map_to_stable_runtime_classes() {
        let expected = [
            (
                ObjectStoreErrorKind::InvalidInput,
                ArtifactRuntimeErrorClass::ProtocolIncompatible,
            ),
            (
                ObjectStoreErrorKind::NotFound,
                ArtifactRuntimeErrorClass::NotFound,
            ),
            (
                ObjectStoreErrorKind::AlreadyExists,
                ArtifactRuntimeErrorClass::Conflict,
            ),
            (
                ObjectStoreErrorKind::PreconditionFailed,
                ArtifactRuntimeErrorClass::Conflict,
            ),
            (
                ObjectStoreErrorKind::Cancelled,
                ArtifactRuntimeErrorClass::Cancelled,
            ),
            (
                ObjectStoreErrorKind::Timeout,
                ArtifactRuntimeErrorClass::Timeout,
            ),
            (
                ObjectStoreErrorKind::Authentication,
                ArtifactRuntimeErrorClass::Authentication,
            ),
            (
                ObjectStoreErrorKind::Authorization,
                ArtifactRuntimeErrorClass::Authorization,
            ),
            (
                ObjectStoreErrorKind::Throttled,
                ArtifactRuntimeErrorClass::Throttled,
            ),
            (
                ObjectStoreErrorKind::Transport,
                ArtifactRuntimeErrorClass::Transport,
            ),
            (ObjectStoreErrorKind::Tls, ArtifactRuntimeErrorClass::Tls),
            (
                ObjectStoreErrorKind::RedirectRejected,
                ArtifactRuntimeErrorClass::RedirectRejected,
            ),
            (
                ObjectStoreErrorKind::ServiceUnavailable,
                ArtifactRuntimeErrorClass::ServiceUnavailable,
            ),
            (
                ObjectStoreErrorKind::Protocol,
                ArtifactRuntimeErrorClass::ProtocolIncompatible,
            ),
            (
                ObjectStoreErrorKind::Corrupt,
                ArtifactRuntimeErrorClass::Corrupt,
            ),
            (
                ObjectStoreErrorKind::Capacity,
                ArtifactRuntimeErrorClass::ServiceUnavailable,
            ),
            (
                ObjectStoreErrorKind::BackendUnavailable,
                ArtifactRuntimeErrorClass::ServiceUnavailable,
            ),
            (
                ObjectStoreErrorKind::Unknown,
                ArtifactRuntimeErrorClass::Unknown,
            ),
        ];
        assert_eq!(expected.len(), ObjectStoreErrorKind::ALL.len());
        for (kind, expected_class) in expected {
            let error = ObjectStoreError::new(BackendKind::S3, ObjectStoreOperation::Head, kind);
            let class = classify_object_store_error(&error);
            assert_eq!(class, expected_class);
        }
    }
}
