use std::{error::Error as StdError, io};

use aws_sdk_s3::error::{ProvideErrorMetadata, SdkError};

use crate::{
    BackendKind, ObjectStoreError, ObjectStoreErrorKind, ObjectStoreOperation, ServiceErrorCode,
};

pub(super) const S3_MAX_ATTEMPTS: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum S3FailureKind {
    Construction,
    Timeout,
    Transport,
    Tls,
    Protocol,
    Service,
    #[cfg(test)]
    Cancelled,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct S3FailureObservation {
    pub kind: S3FailureKind,
    pub http_status: Option<u16>,
    pub service_code: ServiceErrorCode,
}

pub(super) fn sdk_error<E>(operation: ObjectStoreOperation, error: &SdkError<E>) -> ObjectStoreError
where
    E: ProvideErrorMetadata,
{
    let http_status = error
        .raw_response()
        .map(|response| response.status().as_u16());
    let service_code = service_code(error.code());
    let kind = match error {
        SdkError::ConstructionFailure(_) => S3FailureKind::Construction,
        SdkError::TimeoutError(_) => S3FailureKind::Timeout,
        SdkError::DispatchFailure(dispatch) if dispatch.is_timeout() => S3FailureKind::Timeout,
        SdkError::DispatchFailure(dispatch)
            if dispatch
                .as_connector_error()
                .is_some_and(dispatch_has_tls_io) =>
        {
            S3FailureKind::Tls
        }
        SdkError::DispatchFailure(dispatch) if dispatch.is_user() => S3FailureKind::Protocol,
        SdkError::DispatchFailure(_) => S3FailureKind::Transport,
        SdkError::ResponseError(_) => S3FailureKind::Protocol,
        SdkError::ServiceError(_) => S3FailureKind::Service,
        _ => S3FailureKind::Unknown,
    };
    observed_error(
        operation,
        S3FailureObservation {
            kind,
            http_status,
            service_code,
        },
    )
}

pub(super) fn observed_error(
    operation: ObjectStoreOperation,
    observation: S3FailureObservation,
) -> ObjectStoreError {
    let status = observation
        .http_status
        .filter(|status| (100..=599).contains(status));
    let kind = classify(observation.kind, status, observation.service_code);
    let retryable = retryable(kind, status);
    ObjectStoreError::new(BackendKind::S3, operation, kind).with_transport_facts(
        status,
        observation.service_code,
        if retryable { S3_MAX_ATTEMPTS } else { 1 },
        retryable,
    )
}

pub(super) fn protocol_error(operation: ObjectStoreOperation) -> ObjectStoreError {
    observed_error(
        operation,
        S3FailureObservation {
            kind: S3FailureKind::Protocol,
            http_status: None,
            service_code: ServiceErrorCode::Unknown,
        },
    )
}

pub(super) fn transport_error(operation: ObjectStoreOperation) -> ObjectStoreError {
    observed_error(
        operation,
        S3FailureObservation {
            kind: S3FailureKind::Transport,
            http_status: None,
            service_code: ServiceErrorCode::Unknown,
        },
    )
}

pub(super) fn timeout_error(operation: ObjectStoreOperation) -> ObjectStoreError {
    observed_error(
        operation,
        S3FailureObservation {
            kind: S3FailureKind::Timeout,
            http_status: None,
            service_code: ServiceErrorCode::RequestTimeout,
        },
    )
}

pub(super) fn condition_error(
    mut error: ObjectStoreError,
    condition: &crate::ObjectWriteCondition,
) -> ObjectStoreError {
    if error.kind() == ObjectStoreErrorKind::PreconditionFailed
        && matches!(condition, crate::ObjectWriteCondition::IfAbsent)
    {
        error = ObjectStoreError::new(
            BackendKind::S3,
            error.operation(),
            ObjectStoreErrorKind::AlreadyExists,
        )
        .with_transport_facts(
            error.http_status(),
            error.service_code(),
            error.attempt(),
            false,
        );
    }
    error
}

fn service_code(value: Option<&str>) -> ServiceErrorCode {
    match value {
        Some("AccessDenied") => ServiceErrorCode::AccessDenied,
        Some("ConditionalRequestConflict") => ServiceErrorCode::ConditionalConflict,
        Some("ExpiredToken") => ServiceErrorCode::ExpiredCredential,
        Some("InvalidAccessKeyId" | "SignatureDoesNotMatch") => ServiceErrorCode::InvalidCredential,
        Some("NoSuchBucket") => ServiceErrorCode::MissingContainer,
        Some("NoSuchKey") => ServiceErrorCode::MissingObject,
        Some("PreconditionFailed") => ServiceErrorCode::PreconditionFailed,
        Some("RequestTimeout") => ServiceErrorCode::RequestTimeout,
        Some("InternalError" | "ServiceUnavailable") => ServiceErrorCode::ServiceUnavailable,
        Some("SlowDown" | "Throttling") => ServiceErrorCode::SlowDown,
        _ => ServiceErrorCode::Unknown,
    }
}

fn classify(
    failure: S3FailureKind,
    status: Option<u16>,
    code: ServiceErrorCode,
) -> ObjectStoreErrorKind {
    use ObjectStoreErrorKind as Kind;
    use ServiceErrorCode as Code;

    match failure {
        #[cfg(test)]
        S3FailureKind::Cancelled => return Kind::Cancelled,
        S3FailureKind::Timeout => return Kind::Timeout,
        S3FailureKind::Tls => return Kind::Tls,
        S3FailureKind::Transport => return Kind::Transport,
        S3FailureKind::Construction | S3FailureKind::Protocol => return Kind::Protocol,
        S3FailureKind::Unknown => return Kind::Unknown,
        S3FailureKind::Service => {}
    }
    if status.is_some_and(|status| (300..=399).contains(&status)) {
        return Kind::RedirectRejected;
    }
    if code == Code::MissingContainer {
        return Kind::ServiceUnavailable;
    }
    match status {
        Some(401) => return Kind::Authentication,
        Some(403) => {
            return if matches!(code, Code::InvalidCredential | Code::ExpiredCredential) {
                Kind::Authentication
            } else {
                Kind::Authorization
            };
        }
        Some(404) => return Kind::NotFound,
        Some(409 | 412) => return Kind::PreconditionFailed,
        Some(429) => return Kind::Throttled,
        Some(status) if status >= 500 => return Kind::ServiceUnavailable,
        _ => {}
    }
    match code {
        Code::InvalidCredential | Code::ExpiredCredential => Kind::Authentication,
        Code::AccessDenied => Kind::Authorization,
        Code::RequestTimeout => Kind::Timeout,
        Code::SlowDown => Kind::Throttled,
        Code::ServiceUnavailable | Code::MissingContainer => Kind::ServiceUnavailable,
        Code::MissingObject => Kind::NotFound,
        Code::ConditionalConflict | Code::PreconditionFailed => Kind::PreconditionFailed,
        Code::Unknown => Kind::Unknown,
    }
}

fn retryable(kind: ObjectStoreErrorKind, status: Option<u16>) -> bool {
    matches!(
        kind,
        ObjectStoreErrorKind::Timeout
            | ObjectStoreErrorKind::Throttled
            | ObjectStoreErrorKind::Transport
            | ObjectStoreErrorKind::Tls
            | ObjectStoreErrorKind::ServiceUnavailable
    ) && !matches!(status, Some(300..=399 | 409 | 412))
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

    fn service(status: u16, service_code: ServiceErrorCode) -> S3FailureObservation {
        S3FailureObservation {
            kind: S3FailureKind::Service,
            http_status: Some(status),
            service_code,
        }
    }

    #[test]
    fn status_service_and_retry_mapping_is_closed_and_redacted() {
        let cases = [
            (
                service(401, ServiceErrorCode::Unknown),
                ObjectStoreErrorKind::Authentication,
                false,
            ),
            (
                service(403, ServiceErrorCode::AccessDenied),
                ObjectStoreErrorKind::Authorization,
                false,
            ),
            (
                service(403, ServiceErrorCode::InvalidCredential),
                ObjectStoreErrorKind::Authentication,
                false,
            ),
            (
                service(404, ServiceErrorCode::MissingObject),
                ObjectStoreErrorKind::NotFound,
                false,
            ),
            (
                service(409, ServiceErrorCode::ConditionalConflict),
                ObjectStoreErrorKind::PreconditionFailed,
                false,
            ),
            (
                service(412, ServiceErrorCode::PreconditionFailed),
                ObjectStoreErrorKind::PreconditionFailed,
                false,
            ),
            (
                service(429, ServiceErrorCode::SlowDown),
                ObjectStoreErrorKind::Throttled,
                true,
            ),
            (
                service(503, ServiceErrorCode::ServiceUnavailable),
                ObjectStoreErrorKind::ServiceUnavailable,
                true,
            ),
        ];
        for (observation, expected, retryable) in cases {
            let error = observed_error(ObjectStoreOperation::FinishWrite, observation);
            assert_eq!(error.kind(), expected);
            assert_eq!(error.retryable(), retryable);
            let output = format!("{error:?} {error}");
            for forbidden in [
                "https://private.example",
                "private-bucket",
                "private/prefix",
                "objects/v1/private",
                "private-secret",
            ] {
                assert!(!output.contains(forbidden));
            }
        }
    }

    #[test]
    fn only_if_absent_maps_precondition_to_already_exists() {
        let error = observed_error(
            ObjectStoreOperation::FinishWrite,
            service(412, ServiceErrorCode::PreconditionFailed),
        );
        assert_eq!(
            condition_error(error, &crate::ObjectWriteCondition::IfAbsent).kind(),
            ObjectStoreErrorKind::AlreadyExists
        );
        assert_eq!(
            condition_error(
                error,
                &crate::ObjectWriteCondition::IfMatch(crate::EntityTag::try_new("etag").unwrap())
            )
            .kind(),
            ObjectStoreErrorKind::PreconditionFailed
        );
    }

    #[test]
    fn synthetic_transport_timeout_and_cancel_classes_are_exact() {
        for (failure, expected, retryable) in [
            (S3FailureKind::Timeout, ObjectStoreErrorKind::Timeout, true),
            (
                S3FailureKind::Transport,
                ObjectStoreErrorKind::Transport,
                true,
            ),
            (S3FailureKind::Tls, ObjectStoreErrorKind::Tls, true),
            (
                S3FailureKind::Cancelled,
                ObjectStoreErrorKind::Cancelled,
                false,
            ),
        ] {
            let error = observed_error(
                ObjectStoreOperation::UploadPart,
                S3FailureObservation {
                    kind: failure,
                    http_status: None,
                    service_code: ServiceErrorCode::Unknown,
                },
            );
            assert_eq!(error.kind(), expected);
            assert_eq!(error.retryable(), retryable);
        }
    }
}
