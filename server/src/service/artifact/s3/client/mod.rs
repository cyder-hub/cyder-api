use std::{fmt, sync::Arc, time::Duration};

use aws_sdk_s3::{
    Client,
    config::{
        BehaviorVersion, Config, Credentials, Region, RequestChecksumCalculation,
        ResponseChecksumValidation,
        retry::{ClassifyRetry, RetryAction, RetryConfig},
        timeout::TimeoutConfig,
    },
};
use thiserror::Error;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::{
    ARTIFACT_S3_MAX_ATTEMPTS, ArtifactS3Bucket, ArtifactS3Endpoint, ArtifactS3KeyPrefix,
    ArtifactS3LocatorError, ArtifactS3Namespace, ArtifactS3Region, ArtifactS3SequentialReader,
    ArtifactS3StartupError, ArtifactS3StartupGateStatus, run_startup_gate,
};
#[cfg(test)]
use super::{
    ArtifactS3FiniteWriteError, ArtifactS3ReadOpenError, ArtifactS3SequentialRead, write_finite,
};
use crate::domain::request_evidence::RequestRecordId;
#[cfg(test)]
use crate::service::artifact::ArtifactObjectKeyV1;
use crate::service::artifact::{
    ARTIFACT_ROOT_MARKER_CONTENT, ArtifactKindV4, ArtifactObjectWriteSuccess,
};

mod namespace;
mod transport;

use namespace::claim_namespace_with;
#[cfg(test)]
use namespace::{ArtifactS3ListPage, ArtifactS3NamespaceTransport};
pub(crate) use namespace::{ArtifactS3NamespaceError, ArtifactS3NamespaceStatus};
#[cfg(test)]
use transport::normalize_lifecycle_rule;

pub(crate) const ARTIFACT_S3_CONNECT_TIMEOUT_MIN_SECONDS: u64 = 1;
pub(crate) const ARTIFACT_S3_CONNECT_TIMEOUT_MAX_SECONDS: u64 = 60;
pub(crate) const ARTIFACT_S3_ATTEMPT_TIMEOUT_MIN_SECONDS: u64 = 1;
pub(crate) const ARTIFACT_S3_ATTEMPT_TIMEOUT_MAX_SECONDS: u64 = 300;
pub(crate) const ARTIFACT_S3_OPERATION_TIMEOUT_MIN_SECONDS: u64 = 1;
pub(crate) const ARTIFACT_S3_OPERATION_TIMEOUT_MAX_SECONDS: u64 = 3_600;
pub(crate) const ARTIFACT_S3_STREAM_IDLE_TIMEOUT_MIN_SECONDS: u64 = 5;
pub(crate) const ARTIFACT_S3_STREAM_IDLE_TIMEOUT_MAX_SECONDS: u64 = 300;

pub(crate) struct ArtifactS3Secret(Zeroizing<String>);

impl ArtifactS3Secret {
    pub(crate) fn new(value: impl Into<String>) -> Self {
        Self(Zeroizing::new(value.into()))
    }

    fn as_str(&self) -> &str {
        self.0.as_str()
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for ArtifactS3Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ArtifactS3Secret(<redacted>)")
    }
}

pub(crate) struct ArtifactS3ClientOptionsInput {
    pub(crate) endpoint_url: String,
    pub(crate) region: String,
    pub(crate) bucket: String,
    pub(crate) key_prefix: String,
    pub(crate) access_key_id: ArtifactS3Secret,
    pub(crate) secret_access_key: ArtifactS3Secret,
    pub(crate) connect_timeout_seconds: u64,
    pub(crate) operation_attempt_timeout_seconds: u64,
    pub(crate) operation_timeout_seconds: u64,
    pub(crate) stream_idle_timeout_seconds: u64,
    pub(crate) completion_timeout_seconds: u64,
}

pub(crate) struct ArtifactS3ClientOptions {
    endpoint: ArtifactS3Endpoint,
    region: ArtifactS3Region,
    bucket: ArtifactS3Bucket,
    namespace: ArtifactS3Namespace,
    access_key_id: ArtifactS3Secret,
    secret_access_key: ArtifactS3Secret,
    timeouts: ArtifactS3Timeouts,
}

impl ArtifactS3ClientOptions {
    pub(crate) fn try_new(
        input: ArtifactS3ClientOptionsInput,
    ) -> Result<Self, ArtifactS3ClientOptionsError> {
        if input.access_key_id.is_empty() || input.secret_access_key.is_empty() {
            return Err(ArtifactS3ClientOptionsError::CredentialsRequired);
        }
        let endpoint = ArtifactS3Endpoint::parse(input.endpoint_url)?;
        let region = ArtifactS3Region::parse(input.region)?;
        let bucket = ArtifactS3Bucket::parse(input.bucket)?;
        let namespace = ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse(input.key_prefix)?);
        validate_range(
            input.connect_timeout_seconds,
            ARTIFACT_S3_CONNECT_TIMEOUT_MIN_SECONDS,
            ARTIFACT_S3_CONNECT_TIMEOUT_MAX_SECONDS,
            ArtifactS3ClientOptionsError::ConnectTimeoutOutOfRange,
        )?;
        validate_range(
            input.operation_attempt_timeout_seconds,
            ARTIFACT_S3_ATTEMPT_TIMEOUT_MIN_SECONDS,
            ARTIFACT_S3_ATTEMPT_TIMEOUT_MAX_SECONDS,
            ArtifactS3ClientOptionsError::AttemptTimeoutOutOfRange,
        )?;
        validate_range(
            input.operation_timeout_seconds,
            ARTIFACT_S3_OPERATION_TIMEOUT_MIN_SECONDS,
            ARTIFACT_S3_OPERATION_TIMEOUT_MAX_SECONDS,
            ArtifactS3ClientOptionsError::OperationTimeoutOutOfRange,
        )?;
        validate_range(
            input.stream_idle_timeout_seconds,
            ARTIFACT_S3_STREAM_IDLE_TIMEOUT_MIN_SECONDS,
            ARTIFACT_S3_STREAM_IDLE_TIMEOUT_MAX_SECONDS,
            ArtifactS3ClientOptionsError::StreamIdleTimeoutOutOfRange,
        )?;
        if input.operation_timeout_seconds < input.operation_attempt_timeout_seconds {
            return Err(ArtifactS3ClientOptionsError::OperationShorterThanAttempt);
        }
        if input.operation_timeout_seconds > input.completion_timeout_seconds {
            return Err(ArtifactS3ClientOptionsError::OperationExceedsCompletion);
        }
        Ok(Self {
            endpoint,
            region,
            bucket,
            namespace,
            access_key_id: input.access_key_id,
            secret_access_key: input.secret_access_key,
            timeouts: ArtifactS3Timeouts {
                connect: Duration::from_secs(input.connect_timeout_seconds),
                operation_attempt: Duration::from_secs(input.operation_attempt_timeout_seconds),
                operation: Duration::from_secs(input.operation_timeout_seconds),
                stream_idle: Duration::from_secs(input.stream_idle_timeout_seconds),
            },
        })
    }
}

impl fmt::Debug for ArtifactS3ClientOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3ClientOptions")
            .field("endpoint", &"<redacted>")
            .field("region", &"<redacted>")
            .field("bucket", &"<redacted>")
            .field("key_prefix", &"<redacted>")
            .field("access_key_id", &"<redacted>")
            .field("secret_access_key", &"<redacted>")
            .field("timeouts", &self.timeouts)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactS3Timeouts {
    pub(crate) connect: Duration,
    pub(crate) operation_attempt: Duration,
    pub(crate) operation: Duration,
    pub(crate) stream_idle: Duration,
}

#[derive(Clone)]
pub(crate) struct ArtifactS3Client {
    client: Client,
    bucket: ArtifactS3Bucket,
    namespace: ArtifactS3Namespace,
    timeouts: ArtifactS3Timeouts,
}

impl ArtifactS3Client {
    pub(crate) fn new(options: ArtifactS3ClientOptions) -> Self {
        let timeouts = options.timeouts;
        let bucket = options.bucket.clone();
        let namespace = options.namespace.clone();
        let sdk_config = build_sdk_config(options);
        Self {
            client: Client::from_conf(sdk_config),
            bucket,
            namespace,
            timeouts,
        }
    }

    #[cfg(test)]
    pub(crate) fn sdk(&self) -> &Client {
        &self.client
    }

    #[cfg(test)]
    pub(crate) const fn timeouts(&self) -> ArtifactS3Timeouts {
        self.timeouts
    }

    pub(crate) async fn claim_namespace(
        &self,
    ) -> Result<ArtifactS3NamespaceStatus, ArtifactS3NamespaceError> {
        claim_namespace_with(self, &self.namespace).await
    }

    pub(crate) async fn startup_gate(
        &self,
    ) -> Result<ArtifactS3StartupGateStatus, ArtifactS3StartupError> {
        run_startup_gate(self, &self.namespace).await
    }

    #[cfg(test)]
    pub(crate) async fn write_finite(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        body: &bytes::Bytes,
    ) -> Result<ArtifactObjectWriteSuccess, ArtifactS3FiniteWriteError> {
        write_finite(self, &self.namespace, request_id, artifact_kind, body).await
    }

    pub(crate) fn start_stream_writer(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        memory_account: Arc<dyn super::ArtifactS3MemoryAccount>,
    ) -> super::ArtifactS3StreamWriter {
        super::ArtifactS3StreamWriter::new(
            &self.namespace,
            request_id,
            artifact_kind,
            memory_account,
        )
    }

    pub(crate) async fn append_stream_writer(
        &self,
        writer: &mut super::ArtifactS3StreamWriter,
        bytes: &bytes::Bytes,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<(), super::ArtifactS3StreamWriteError> {
        writer.append(self, bytes, deadline, cancellation).await
    }

    pub(crate) async fn finish_stream_writer(
        &self,
        writer: super::ArtifactS3StreamWriter,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<ArtifactObjectWriteSuccess, super::ArtifactS3StreamWriteError> {
        writer.finish(self, deadline, cancellation).await
    }

    pub(crate) async fn abort_stream_writer(
        &self,
        writer: super::ArtifactS3StreamWriter,
        deadline: Instant,
    ) -> Result<(), super::ArtifactS3StreamWriteError> {
        writer.abort(self, deadline).await
    }

    pub(crate) fn operation_deadline(&self) -> Instant {
        Instant::now() + self.timeouts.operation
    }

    pub(crate) fn sequential_reader(&self) -> ArtifactS3SequentialReader {
        ArtifactS3SequentialReader::new(self.namespace.clone(), self.timeouts.stream_idle)
    }

    pub(crate) fn namespace(&self) -> ArtifactS3Namespace {
        self.namespace.clone()
    }

    #[cfg(test)]
    pub(crate) async fn open_sequential_read(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV4,
        logical_key: &ArtifactObjectKeyV1,
        expected_stored_size: u64,
        deadline: Instant,
        cancellation: &CancellationToken,
    ) -> Result<ArtifactS3SequentialRead, ArtifactS3ReadOpenError> {
        ArtifactS3SequentialReader::new(self.namespace.clone(), self.timeouts.stream_idle)
            .open(
                self,
                request_id,
                artifact_kind,
                logical_key,
                expected_stored_size,
                deadline,
                cancellation,
            )
            .await
    }
}

impl fmt::Debug for ArtifactS3Client {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ArtifactS3Client")
            .field("timeouts", &self.timeouts)
            .finish_non_exhaustive()
    }
}

fn build_sdk_config(options: ArtifactS3ClientOptions) -> Config {
    let timeout_config = TimeoutConfig::builder()
        .connect_timeout(options.timeouts.connect)
        .operation_attempt_timeout(options.timeouts.operation_attempt)
        .operation_timeout(options.timeouts.operation)
        .build();
    let retry_config = RetryConfig::standard().with_max_attempts(ARTIFACT_S3_MAX_ATTEMPTS as u32);
    let credentials = Credentials::new(
        options.access_key_id.as_str(),
        options.secret_access_key.as_str(),
        None,
        None,
        "cyder-artifact-s3-explicit",
    );
    Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .endpoint_url(options.endpoint.as_str().to_string())
        .region(Region::new(options.region.as_str().to_string()))
        .credentials_provider(credentials)
        .force_path_style(true)
        .disable_multi_region_access_points(true)
        .disable_s3_express_session_auth(true)
        .timeout_config(timeout_config)
        .retry_config(retry_config)
        .retry_classifier(ArtifactS3ForbiddenRetryClassifier)
        .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
        .response_checksum_validation(ResponseChecksumValidation::WhenRequired)
        .build()
}

#[derive(Debug)]
struct ArtifactS3ForbiddenRetryClassifier;

impl ClassifyRetry for ArtifactS3ForbiddenRetryClassifier {
    fn classify_retry(
        &self,
        context: &aws_sdk_s3::config::interceptors::InterceptorContext,
    ) -> RetryAction {
        match context
            .response()
            .map(|response| response.status().as_u16())
        {
            Some(300..=399 | 409 | 412) => RetryAction::RetryForbidden,
            _ => RetryAction::NoActionIndicated,
        }
    }

    fn name(&self) -> &'static str {
        "ArtifactS3ForbiddenRetryClassifier"
    }
}

fn validate_range(
    value: u64,
    minimum: u64,
    maximum: u64,
    error: ArtifactS3ClientOptionsError,
) -> Result<(), ArtifactS3ClientOptionsError> {
    if (minimum..=maximum).contains(&value) {
        Ok(())
    } else {
        Err(error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum ArtifactS3ClientOptionsError {
    #[error(transparent)]
    Locator(#[from] ArtifactS3LocatorError),
    #[error("Artifact S3 credentials are required")]
    CredentialsRequired,
    #[error("Artifact S3 connect timeout is out of range")]
    ConnectTimeoutOutOfRange,
    #[error("Artifact S3 attempt timeout is out of range")]
    AttemptTimeoutOutOfRange,
    #[error("Artifact S3 operation timeout is out of range")]
    OperationTimeoutOutOfRange,
    #[error("Artifact S3 stream idle timeout is out of range")]
    StreamIdleTimeoutOutOfRange,
    #[error("Artifact S3 operation timeout is shorter than attempt timeout")]
    OperationShorterThanAttempt,
    #[error("Artifact S3 operation timeout exceeds Artifact completion timeout")]
    OperationExceedsCompletion,
}

#[cfg(test)]
mod tests;
