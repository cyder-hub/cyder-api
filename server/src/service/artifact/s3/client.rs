use std::{fmt, sync::Arc, time::Duration};

use async_trait::async_trait;
use aws_sdk_s3::{
    Client,
    config::{
        BehaviorVersion, Config, Credentials, Region, RequestChecksumCalculation,
        ResponseChecksumValidation,
        retry::{ClassifyRetry, RetryAction, RetryConfig},
        timeout::TimeoutConfig,
    },
};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::{
    ARTIFACT_S3_MAX_ATTEMPTS, ARTIFACT_S3_PROBE_CONTENT, ArtifactObjectOperation,
    ArtifactRuntimeErrorClass, ArtifactS3Bucket, ArtifactS3BucketVersioningState,
    ArtifactS3CompletedPart, ArtifactS3Endpoint, ArtifactS3ExistingObject, ArtifactS3FailureKind,
    ArtifactS3FailureObservation, ArtifactS3FiniteTransport, ArtifactS3FiniteWriteError,
    ArtifactS3KeyPrefix, ArtifactS3LifecycleFilter, ArtifactS3LifecycleRule,
    ArtifactS3LocatorError, ArtifactS3MultipartTransport, ArtifactS3MultipartUploadId,
    ArtifactS3Namespace, ArtifactS3ObjectKey, ArtifactS3ObjectLockState, ArtifactS3ObservedKey,
    ArtifactS3PartEtag, ArtifactS3ReadBody, ArtifactS3ReadOpenError, ArtifactS3ReadTransport,
    ArtifactS3ReconcileTransport, ArtifactS3Region, ArtifactS3RuntimeError,
    ArtifactS3SequentialRead, ArtifactS3SequentialReader, ArtifactS3ServiceCode,
    ArtifactS3StartupError, ArtifactS3StartupGateStatus, ArtifactS3StartupTransport,
    run_startup_gate, write_finite,
};
use crate::service::artifact::{
    ARTIFACT_ROOT_MARKER_CONTENT, ArtifactKindV4, ArtifactObjectKeyV1, ArtifactObjectWriteSuccess,
    lower_digest,
};
use crate::service::request_evidence::RequestRecordId;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArtifactS3NamespaceStatus {
    pub(crate) marker_created: bool,
    pub(crate) observed_objects: u64,
    pub(crate) managed_objects: u64,
    pub(crate) reserved_objects: u64,
    pub(crate) unknown_objects: u64,
}

impl ArtifactS3NamespaceStatus {
    pub(crate) const fn observation_degraded(self) -> bool {
        self.unknown_objects > 0
    }

    pub(crate) const fn accepting(self) -> bool {
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ArtifactS3ListPage {
    keys: Vec<String>,
    is_truncated: bool,
    next_continuation_token: Option<String>,
}

#[async_trait]
trait ArtifactS3NamespaceTransport: Send + Sync {
    async fn list_namespace_page(
        &self,
        continuation_token: Option<String>,
    ) -> Result<ArtifactS3ListPage, ArtifactS3NamespaceError>;

    async fn get_marker(&self) -> Result<Vec<u8>, ArtifactS3NamespaceError>;

    async fn put_marker_if_absent(&self) -> Result<(), ArtifactS3NamespaceError>;
}

#[async_trait]
impl ArtifactS3NamespaceTransport for ArtifactS3Client {
    async fn list_namespace_page(
        &self,
        continuation_token: Option<String>,
    ) -> Result<ArtifactS3ListPage, ArtifactS3NamespaceError> {
        let output = self
            .client
            .list_objects_v2()
            .bucket(self.bucket.as_str())
            .prefix(self.namespace.list_prefix())
            .set_continuation_token(continuation_token)
            .send()
            .await
            .map_err(|error| namespace_sdk_error(ArtifactObjectOperation::List, &error))?;
        let mut keys = Vec::with_capacity(output.contents().len());
        for object in output.contents() {
            let Some(key) = object.key() else {
                return Err(ArtifactS3NamespaceError::ListResponseInvalid);
            };
            keys.push(key.to_string());
        }
        Ok(ArtifactS3ListPage {
            keys,
            is_truncated: output.is_truncated().unwrap_or(false),
            next_continuation_token: output.next_continuation_token().map(str::to_string),
        })
    }

    async fn get_marker(&self) -> Result<Vec<u8>, ArtifactS3NamespaceError> {
        let output = self
            .client
            .get_object()
            .bucket(self.bucket.as_str())
            .key(self.namespace.marker_key().as_str())
            .send()
            .await
            .map_err(|error| namespace_sdk_error(ArtifactObjectOperation::Get, &error))?;
        if output
            .content_length()
            .is_some_and(|length| length != ARTIFACT_ROOT_MARKER_CONTENT.len() as i64)
        {
            return Err(ArtifactS3NamespaceError::MarkerContentInvalid);
        }
        let mut body = output.body;
        let mut marker = Vec::with_capacity(ARTIFACT_ROOT_MARKER_CONTENT.len());
        while let Some(chunk) = tokio::time::timeout(self.timeouts.stream_idle, body.next())
            .await
            .map_err(|_| namespace_stream_timeout(ArtifactObjectOperation::Get))?
        {
            let chunk = chunk.map_err(|_| {
                ArtifactS3NamespaceError::Runtime(ArtifactS3RuntimeError::classify(
                    ArtifactObjectOperation::Get,
                    1,
                    ArtifactS3FailureObservation {
                        kind: ArtifactS3FailureKind::Transport,
                        http_status: None,
                        service_code: ArtifactS3ServiceCode::Unknown,
                    },
                ))
            })?;
            if marker.len().saturating_add(chunk.len()) > ARTIFACT_ROOT_MARKER_CONTENT.len() {
                return Err(ArtifactS3NamespaceError::MarkerContentInvalid);
            }
            marker.extend_from_slice(&chunk);
        }
        Ok(marker)
    }

    async fn put_marker_if_absent(&self) -> Result<(), ArtifactS3NamespaceError> {
        self.client
            .put_object()
            .bucket(self.bucket.as_str())
            .key(self.namespace.marker_key().as_str())
            .if_none_match("*")
            .content_type("application/octet-stream")
            .body(aws_sdk_s3::primitives::ByteStream::from_static(
                ARTIFACT_ROOT_MARKER_CONTENT,
            ))
            .send()
            .await
            .map(|_| ())
            .map_err(|error| namespace_sdk_error(ArtifactObjectOperation::Put, &error))
    }
}

#[async_trait]
impl ArtifactS3StartupTransport for ArtifactS3Client {
    async fn probe_head_bucket(&self) -> Result<(), ArtifactS3StartupError> {
        self.client
            .head_bucket()
            .bucket(self.bucket.as_str())
            .send()
            .await
            .map(|_| ())
            .map_err(|error| startup_sdk_error(ArtifactObjectOperation::StartupProbe, &error))
    }

    async fn probe_versioning(
        &self,
    ) -> Result<ArtifactS3BucketVersioningState, ArtifactS3StartupError> {
        let output = self
            .client
            .get_bucket_versioning()
            .bucket(self.bucket.as_str())
            .send()
            .await
            .map_err(|error| startup_sdk_error(ArtifactObjectOperation::StartupProbe, &error))?;
        Ok(match output.status() {
            None => ArtifactS3BucketVersioningState::NeverEnabled,
            Some(aws_sdk_s3::types::BucketVersioningStatus::Enabled) => {
                ArtifactS3BucketVersioningState::Enabled
            }
            Some(aws_sdk_s3::types::BucketVersioningStatus::Suspended) => {
                ArtifactS3BucketVersioningState::Suspended
            }
            Some(_) => ArtifactS3BucketVersioningState::Unknown,
        })
    }

    async fn probe_object_lock(&self) -> Result<ArtifactS3ObjectLockState, ArtifactS3StartupError> {
        let output = match self
            .client
            .get_object_lock_configuration()
            .bucket(self.bucket.as_str())
            .send()
            .await
        {
            Ok(output) => output,
            Err(error) => {
                let error = sdk_runtime_error(ArtifactObjectOperation::StartupProbe, &error);
                if error.class == ArtifactRuntimeErrorClass::NotFound {
                    return Ok(ArtifactS3ObjectLockState::Absent);
                }
                return Err(error.into());
            }
        };
        Ok(
            match output
                .object_lock_configuration()
                .and_then(|configuration| configuration.object_lock_enabled())
            {
                None => ArtifactS3ObjectLockState::Disabled,
                Some(aws_sdk_s3::types::ObjectLockEnabled::Enabled) => {
                    ArtifactS3ObjectLockState::Enabled
                }
                Some(_) => ArtifactS3ObjectLockState::Unknown,
            },
        )
    }

    async fn probe_lifecycle(
        &self,
    ) -> Result<Vec<ArtifactS3LifecycleRule>, ArtifactS3StartupError> {
        let output = match self
            .client
            .get_bucket_lifecycle_configuration()
            .bucket(self.bucket.as_str())
            .send()
            .await
        {
            Ok(output) => output,
            Err(error) => {
                let error = sdk_runtime_error(ArtifactObjectOperation::StartupProbe, &error);
                if error.class == ArtifactRuntimeErrorClass::NotFound {
                    return Ok(Vec::new());
                }
                return Err(error.into());
            }
        };
        Ok(output
            .rules()
            .iter()
            .map(normalize_lifecycle_rule)
            .collect())
    }

    async fn probe_namespace(&self) -> Result<ArtifactS3NamespaceStatus, ArtifactS3StartupError> {
        self.claim_namespace().await.map_err(Into::into)
    }

    async fn probe_put_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<(), ArtifactS3StartupError> {
        self.client
            .put_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .if_none_match("*")
            .content_type("application/octet-stream")
            .body(aws_sdk_s3::primitives::ByteStream::from_static(
                ARTIFACT_S3_PROBE_CONTENT,
            ))
            .send()
            .await
            .map(|_| ())
            .map_err(|error| startup_sdk_error(ArtifactObjectOperation::Put, &error))
    }

    async fn probe_head_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<u64, ArtifactS3StartupError> {
        let output = self
            .client
            .head_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .send()
            .await
            .map_err(|error| startup_sdk_error(ArtifactObjectOperation::Head, &error))?;
        output
            .content_length()
            .and_then(|length| u64::try_from(length).ok())
            .ok_or(ArtifactS3StartupError::ProbeContentInvalid)
    }

    async fn probe_get_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<Vec<u8>, ArtifactS3StartupError> {
        let output = self
            .client
            .get_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .send()
            .await
            .map_err(|error| startup_sdk_error(ArtifactObjectOperation::Get, &error))?;
        if output
            .content_length()
            .is_some_and(|length| length != ARTIFACT_S3_PROBE_CONTENT.len() as i64)
        {
            return Err(ArtifactS3StartupError::ProbeContentInvalid);
        }
        let mut body = output.body;
        let mut bytes = Vec::with_capacity(ARTIFACT_S3_PROBE_CONTENT.len());
        while let Some(chunk) = tokio::time::timeout(self.timeouts.stream_idle, body.next())
            .await
            .map_err(|_| startup_stream_timeout(ArtifactObjectOperation::Get))?
        {
            let chunk = chunk.map_err(|_| startup_stream_error(ArtifactObjectOperation::Get))?;
            if bytes.len().saturating_add(chunk.len()) > ARTIFACT_S3_PROBE_CONTENT.len() {
                return Err(ArtifactS3StartupError::ProbeContentInvalid);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    async fn probe_delete_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<(), ArtifactS3StartupError> {
        self.client
            .delete_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .send()
            .await
            .map(|_| ())
            .map_err(|error| startup_sdk_error(ArtifactObjectOperation::Delete, &error))
    }

    async fn probe_create_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<ArtifactS3MultipartUploadId, ArtifactS3StartupError> {
        let output = self
            .client
            .create_multipart_upload()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .content_type("application/octet-stream")
            .send()
            .await
            .map_err(|error| startup_sdk_error(ArtifactObjectOperation::CreateMultipart, &error))?;
        ArtifactS3MultipartUploadId::new(
            output
                .upload_id()
                .ok_or(ArtifactS3StartupError::MultipartProtocolInvalid)?,
        )
    }

    async fn probe_upload_part(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3StartupError> {
        let output = self
            .client
            .upload_part()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .upload_id(upload_id.as_str())
            .part_number(1)
            .body(aws_sdk_s3::primitives::ByteStream::from_static(
                ARTIFACT_S3_PROBE_CONTENT,
            ))
            .send()
            .await
            .map_err(|error| startup_sdk_error(ArtifactObjectOperation::UploadPart, &error))?;
        if output.e_tag().is_none() {
            return Err(ArtifactS3StartupError::MultipartProtocolInvalid);
        }
        Ok(())
    }

    async fn probe_list_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<bool, ArtifactS3StartupError> {
        let mut key_marker = None;
        let mut upload_id_marker = None;
        loop {
            let output = self
                .client
                .list_multipart_uploads()
                .bucket(self.bucket.as_str())
                .prefix(key.as_str())
                .set_key_marker(key_marker.clone())
                .set_upload_id_marker(upload_id_marker.clone())
                .send()
                .await
                .map_err(|error| startup_sdk_error(ArtifactObjectOperation::List, &error))?;
            if output.uploads().iter().any(|upload| {
                upload.key() == Some(key.as_str()) && upload.upload_id() == Some(upload_id.as_str())
            }) {
                return Ok(true);
            }
            if !output.is_truncated().unwrap_or(false) {
                return Ok(false);
            }
            let next_key = output
                .next_key_marker()
                .filter(|marker| !marker.is_empty())
                .ok_or(ArtifactS3StartupError::MultipartProtocolInvalid)?
                .to_string();
            let next_upload_id = output
                .next_upload_id_marker()
                .filter(|marker| !marker.is_empty())
                .ok_or(ArtifactS3StartupError::MultipartProtocolInvalid)?
                .to_string();
            if key_marker.as_deref() == Some(next_key.as_str())
                && upload_id_marker.as_deref() == Some(next_upload_id.as_str())
            {
                return Err(ArtifactS3StartupError::MultipartProtocolInvalid);
            }
            key_marker = Some(next_key);
            upload_id_marker = Some(next_upload_id);
        }
    }

    async fn probe_abort_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3StartupError> {
        self.client
            .abort_multipart_upload()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .upload_id(upload_id.as_str())
            .send()
            .await
            .map(|_| ())
            .map_err(|error| startup_sdk_error(ArtifactObjectOperation::AbortMultipart, &error))
    }
}

#[async_trait]
impl ArtifactS3FiniteTransport for ArtifactS3Client {
    async fn put_small_if_absent(
        &self,
        key: &ArtifactS3ObjectKey,
        body: bytes::Bytes,
    ) -> Result<(), ArtifactS3RuntimeError> {
        self.client
            .put_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .if_none_match("*")
            .content_type("application/octet-stream")
            .body(aws_sdk_s3::primitives::ByteStream::from(body))
            .send()
            .await
            .map(|_| ())
            .map_err(|error| sdk_runtime_error(ArtifactObjectOperation::Put, &error))
    }

    async fn get_existing_object(
        &self,
        key: &ArtifactS3ObjectKey,
        maximum_bytes: u64,
    ) -> Result<ArtifactS3ExistingObject, ArtifactS3RuntimeError> {
        let output = match self
            .client
            .get_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .send()
            .await
        {
            Ok(output) => output,
            Err(error) => {
                let error = sdk_runtime_error(ArtifactObjectOperation::Get, &error);
                if error.class == ArtifactRuntimeErrorClass::NotFound {
                    return Ok(ArtifactS3ExistingObject::Absent);
                }
                return Err(error);
            }
        };
        if let Some(content_length) = output.content_length() {
            let content_length = u64::try_from(content_length).map_err(|_| {
                finite_stream_runtime_error(
                    ArtifactObjectOperation::Get,
                    ArtifactS3FailureKind::Protocol,
                )
            })?;
            if content_length > maximum_bytes {
                return Ok(ArtifactS3ExistingObject::Present {
                    stored_size_bytes: content_length,
                    object_sha256: None,
                });
            }
        }
        let mut body = output.body;
        let mut digest = Sha256::new();
        let mut observed_size = 0_u64;
        while let Some(chunk) = tokio::time::timeout(self.timeouts.stream_idle, body.next())
            .await
            .map_err(|_| {
                finite_stream_runtime_error(
                    ArtifactObjectOperation::Get,
                    ArtifactS3FailureKind::Timeout,
                )
            })?
        {
            let chunk = chunk.map_err(|_| {
                finite_stream_runtime_error(
                    ArtifactObjectOperation::Get,
                    ArtifactS3FailureKind::Transport,
                )
            })?;
            observed_size = observed_size.saturating_add(chunk.len() as u64);
            if observed_size > maximum_bytes {
                return Ok(ArtifactS3ExistingObject::Present {
                    stored_size_bytes: observed_size,
                    object_sha256: None,
                });
            }
            digest.update(&chunk);
        }
        Ok(ArtifactS3ExistingObject::Present {
            stored_size_bytes: observed_size,
            object_sha256: Some(lower_digest(digest.finalize())),
        })
    }
}

struct ArtifactS3SdkReadBody {
    body: aws_sdk_s3::primitives::ByteStream,
}

#[async_trait]
impl ArtifactS3ReadBody for ArtifactS3SdkReadBody {
    async fn next_chunk(&mut self) -> Result<Option<bytes::Bytes>, ArtifactS3RuntimeError> {
        self.body.next().await.transpose().map_err(|_| {
            finite_stream_runtime_error(
                ArtifactObjectOperation::Get,
                ArtifactS3FailureKind::Transport,
            )
        })
    }
}

#[async_trait]
impl ArtifactS3ReadTransport for ArtifactS3Client {
    async fn get_object_for_read(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<super::ArtifactS3GetObject, ArtifactS3RuntimeError> {
        let output = self
            .client
            .get_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .send()
            .await
            .map_err(|error| sdk_runtime_error(ArtifactObjectOperation::Get, &error))?;
        Ok(super::ArtifactS3GetObject {
            content_length: output.content_length(),
            body: Box::new(ArtifactS3SdkReadBody { body: output.body }),
        })
    }
}

#[async_trait]
impl ArtifactS3ReconcileTransport for ArtifactS3Client {
    async fn list_objects(
        &self,
        prefix: &str,
        continuation: Option<&super::ArtifactS3ContinuationToken>,
        limit: usize,
    ) -> Result<super::ArtifactS3ObjectPage, ArtifactS3RuntimeError> {
        let limit = i32::try_from(limit.min(1_000)).unwrap_or(1_000);
        let output = self
            .client
            .list_objects_v2()
            .bucket(self.bucket.as_str())
            .prefix(prefix)
            .set_continuation_token(
                continuation.map(|continuation| continuation.as_str().to_string()),
            )
            .max_keys(limit)
            .send()
            .await
            .map_err(|error| sdk_runtime_error(ArtifactObjectOperation::List, &error))?;
        let objects = output
            .contents()
            .iter()
            .map(|object| super::ArtifactS3ListedObject {
                physical_key: object.key().unwrap_or_default().to_string(),
                modified_at_millis: object
                    .last_modified()
                    .and_then(|value| value.to_millis().ok()),
                size_bytes: object.size().and_then(|value| u64::try_from(value).ok()),
            })
            .collect();
        let next = output
            .next_continuation_token()
            .and_then(super::ArtifactS3ContinuationToken::new);
        if output.is_truncated().unwrap_or(false) && next.is_none() {
            return Err(finite_stream_runtime_error(
                ArtifactObjectOperation::List,
                ArtifactS3FailureKind::Protocol,
            ));
        }
        Ok(super::ArtifactS3ObjectPage { objects, next })
    }

    async fn list_multipart_uploads(
        &self,
        _prefix: &str,
        cursor: Option<&super::ArtifactS3MultipartCursorToken>,
        limit: usize,
    ) -> Result<super::ArtifactS3MultipartPage, ArtifactS3RuntimeError> {
        let limit = i32::try_from(limit.min(1_000)).unwrap_or(1_000);
        // MinIO deliberately implements only bucket-wide or exact-object multipart listings.
        // Reconciliation therefore scans the dedicated bucket and lets the canonical namespace
        // parser discard uploads outside this instance's managed final-object prefix.
        let output = self
            .client
            .list_multipart_uploads()
            .bucket(self.bucket.as_str())
            .set_key_marker(
                cursor
                    .and_then(|cursor| cursor.key_marker())
                    .map(str::to_string),
            )
            .set_upload_id_marker(
                cursor
                    .and_then(|cursor| cursor.upload_id_marker())
                    .map(str::to_string),
            )
            .max_uploads(limit)
            .send()
            .await
            .map_err(|error| sdk_runtime_error(ArtifactObjectOperation::List, &error))?;
        let uploads = output
            .uploads()
            .iter()
            .map(|upload| super::ArtifactS3ListedMultipart {
                physical_key: upload.key().unwrap_or_default().to_string(),
                upload_id: upload
                    .upload_id()
                    .and_then(|value| ArtifactS3MultipartUploadId::new(value).ok()),
                initiated_at_millis: upload.initiated().and_then(|value| value.to_millis().ok()),
            })
            .collect();
        let next = super::ArtifactS3MultipartCursorToken::new(
            output.next_key_marker().map(str::to_string),
            output.next_upload_id_marker().map(str::to_string),
        );
        if output.is_truncated().unwrap_or(false) && next.is_none() {
            return Err(finite_stream_runtime_error(
                ArtifactObjectOperation::List,
                ArtifactS3FailureKind::Protocol,
            ));
        }
        Ok(super::ArtifactS3MultipartPage { uploads, next })
    }

    async fn delete_object(&self, key: &ArtifactS3ObjectKey) -> Result<(), ArtifactS3RuntimeError> {
        match self
            .client
            .delete_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(error) => {
                let error = sdk_runtime_error(ArtifactObjectOperation::Delete, &error);
                if error.class == ArtifactRuntimeErrorClass::NotFound {
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }

    async fn abort_upload(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3RuntimeError> {
        match self
            .client
            .abort_multipart_upload()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .upload_id(upload_id.as_str())
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(error) => {
                let error = sdk_runtime_error(ArtifactObjectOperation::AbortMultipart, &error);
                if error.class == ArtifactRuntimeErrorClass::NotFound {
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }

    async fn head_object(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<super::ArtifactS3HeadStatus, ArtifactS3RuntimeError> {
        match self
            .client
            .head_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .send()
            .await
        {
            Ok(output) => output
                .content_length()
                .and_then(|value| u64::try_from(value).ok())
                .map(|stored_size_bytes| super::ArtifactS3HeadStatus::Present { stored_size_bytes })
                .ok_or_else(|| {
                    finite_stream_runtime_error(
                        ArtifactObjectOperation::Head,
                        ArtifactS3FailureKind::Protocol,
                    )
                }),
            Err(error) => {
                let error = sdk_runtime_error(ArtifactObjectOperation::Head, &error);
                if error.class == ArtifactRuntimeErrorClass::NotFound {
                    Ok(super::ArtifactS3HeadStatus::Missing)
                } else {
                    Err(error)
                }
            }
        }
    }
}

#[async_trait]
impl ArtifactS3MultipartTransport for ArtifactS3Client {
    async fn create_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
    ) -> Result<ArtifactS3MultipartUploadId, ArtifactS3RuntimeError> {
        let output = self
            .client
            .create_multipart_upload()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .content_type("application/octet-stream")
            .send()
            .await
            .map_err(|error| sdk_runtime_error(ArtifactObjectOperation::CreateMultipart, &error))?;
        ArtifactS3MultipartUploadId::new(output.upload_id().unwrap_or_default()).map_err(|_| {
            finite_stream_runtime_error(
                ArtifactObjectOperation::CreateMultipart,
                ArtifactS3FailureKind::Protocol,
            )
        })
    }

    async fn upload_part(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
        part_number: i32,
        body: bytes::Bytes,
    ) -> Result<ArtifactS3PartEtag, ArtifactS3RuntimeError> {
        let output = self
            .client
            .upload_part()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .upload_id(upload_id.as_str())
            .part_number(part_number)
            .body(aws_sdk_s3::primitives::ByteStream::from(body))
            .send()
            .await
            .map_err(|error| sdk_runtime_error(ArtifactObjectOperation::UploadPart, &error))?;
        ArtifactS3PartEtag::new(output.e_tag().unwrap_or_default())
    }

    async fn complete_multipart_if_absent(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
        parts: &[ArtifactS3CompletedPart],
    ) -> Result<(), ArtifactS3RuntimeError> {
        let completed_parts = parts
            .iter()
            .map(|part| {
                aws_sdk_s3::types::CompletedPart::builder()
                    .part_number(part.part_number())
                    .e_tag(part.etag())
                    .build()
            })
            .collect();
        let multipart = aws_sdk_s3::types::CompletedMultipartUpload::builder()
            .set_parts(Some(completed_parts))
            .build();
        self.client
            .complete_multipart_upload()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .upload_id(upload_id.as_str())
            .if_none_match("*")
            .multipart_upload(multipart)
            .send()
            .await
            .map(|_| ())
            .map_err(|error| sdk_runtime_error(ArtifactObjectOperation::CompleteMultipart, &error))
    }

    async fn abort_multipart(
        &self,
        key: &ArtifactS3ObjectKey,
        upload_id: &ArtifactS3MultipartUploadId,
    ) -> Result<(), ArtifactS3RuntimeError> {
        match self
            .client
            .abort_multipart_upload()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .upload_id(upload_id.as_str())
            .send()
            .await
        {
            Ok(_) => Ok(()),
            Err(error) => {
                let error = sdk_runtime_error(ArtifactObjectOperation::AbortMultipart, &error);
                if error.class == ArtifactRuntimeErrorClass::NotFound {
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }
}

fn normalize_lifecycle_rule(rule: &aws_sdk_s3::types::LifecycleRule) -> ArtifactS3LifecycleRule {
    let enabled = match rule.status() {
        aws_sdk_s3::types::ExpirationStatus::Enabled => true,
        aws_sdk_s3::types::ExpirationStatus::Disabled => false,
        _ => true,
    };
    #[expect(
        deprecated,
        reason = "read-only startup compatibility check must recognize legacy S3 Prefix rules"
    )]
    let legacy_prefix = rule.prefix();
    let filter = match (legacy_prefix, rule.filter()) {
        (Some(prefix), None) => ArtifactS3LifecycleFilter::PurePrefix(prefix.to_string()),
        (None, Some(filter))
            if filter.prefix().is_some()
                && filter.tag().is_none()
                && filter.object_size_greater_than().is_none()
                && filter.object_size_less_than().is_none()
                && filter.and().is_none() =>
        {
            ArtifactS3LifecycleFilter::PurePrefix(filter.prefix().unwrap().to_string())
        }
        _ => ArtifactS3LifecycleFilter::Complex,
    };
    ArtifactS3LifecycleRule { enabled, filter }
}

async fn claim_namespace_with<T: ArtifactS3NamespaceTransport>(
    transport: &T,
    namespace: &ArtifactS3Namespace,
) -> Result<ArtifactS3NamespaceStatus, ArtifactS3NamespaceError> {
    let mut continuation_token = None;
    let mut marker_exists = false;
    let mut observed_objects = 0_u64;
    let mut managed_objects = 0_u64;
    let mut reserved_objects = 0_u64;
    let mut unknown_objects = 0_u64;
    loop {
        let page = transport
            .list_namespace_page(continuation_token.clone())
            .await?;
        observed_objects = observed_objects.saturating_add(page.keys.len() as u64);
        for physical_key in page.keys {
            match namespace.classify_physical_key(&physical_key) {
                ArtifactS3ObservedKey::Marker => marker_exists = true,
                ArtifactS3ObservedKey::Managed => {
                    managed_objects = managed_objects.saturating_add(1);
                }
                ArtifactS3ObservedKey::Reserved => {
                    reserved_objects = reserved_objects.saturating_add(1);
                }
                ArtifactS3ObservedKey::Unknown => {
                    unknown_objects = unknown_objects.saturating_add(1);
                }
            }
        }
        if !page.is_truncated {
            break;
        }
        let next = page
            .next_continuation_token
            .filter(|token| !token.is_empty())
            .ok_or(ArtifactS3NamespaceError::ListResponseInvalid)?;
        if continuation_token.as_deref() == Some(next.as_str()) {
            return Err(ArtifactS3NamespaceError::ListResponseInvalid);
        }
        continuation_token = Some(next);
    }

    if observed_objects == 0 {
        match transport.put_marker_if_absent().await {
            Ok(()) => {
                return Ok(ArtifactS3NamespaceStatus {
                    marker_created: true,
                    observed_objects: 0,
                    managed_objects: 0,
                    reserved_objects: 0,
                    unknown_objects: 0,
                });
            }
            Err(ArtifactS3NamespaceError::Runtime(error))
                if error.class == ArtifactRuntimeErrorClass::Conflict =>
            {
                validate_marker(transport.get_marker().await?)?;
                return Ok(ArtifactS3NamespaceStatus {
                    marker_created: false,
                    observed_objects: 1,
                    managed_objects: 0,
                    reserved_objects: 0,
                    unknown_objects: 0,
                });
            }
            Err(error) => return Err(error),
        }
    }
    if !marker_exists {
        return Err(ArtifactS3NamespaceError::MarkerMissingForNonEmptyNamespace);
    }
    validate_marker(transport.get_marker().await?)?;
    Ok(ArtifactS3NamespaceStatus {
        marker_created: false,
        observed_objects,
        managed_objects,
        reserved_objects,
        unknown_objects,
    })
}

fn validate_marker(bytes: Vec<u8>) -> Result<(), ArtifactS3NamespaceError> {
    if bytes == ARTIFACT_ROOT_MARKER_CONTENT {
        Ok(())
    } else {
        Err(ArtifactS3NamespaceError::MarkerContentInvalid)
    }
}

fn namespace_sdk_error<E>(
    operation: ArtifactObjectOperation,
    error: &aws_sdk_s3::error::SdkError<E>,
) -> ArtifactS3NamespaceError
where
    E: aws_sdk_s3::error::ProvideErrorMetadata,
{
    ArtifactS3NamespaceError::Runtime(sdk_runtime_error(operation, error))
}

fn startup_sdk_error<E>(
    operation: ArtifactObjectOperation,
    error: &aws_sdk_s3::error::SdkError<E>,
) -> ArtifactS3StartupError
where
    E: aws_sdk_s3::error::ProvideErrorMetadata,
{
    ArtifactS3StartupError::Runtime(sdk_runtime_error(operation, error))
}

fn sdk_runtime_error<E>(
    operation: ArtifactObjectOperation,
    error: &aws_sdk_s3::error::SdkError<E>,
) -> ArtifactS3RuntimeError
where
    E: aws_sdk_s3::error::ProvideErrorMetadata,
{
    let error = ArtifactS3RuntimeError::from_sdk(operation, ARTIFACT_S3_MAX_ATTEMPTS, error);
    let attempt = if error.retryable {
        ARTIFACT_S3_MAX_ATTEMPTS
    } else {
        1
    };
    ArtifactS3RuntimeError { attempt, ..error }
}

fn startup_stream_error(operation: ArtifactObjectOperation) -> ArtifactS3StartupError {
    ArtifactS3StartupError::Runtime(ArtifactS3RuntimeError::classify(
        operation,
        1,
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Transport,
            http_status: None,
            service_code: ArtifactS3ServiceCode::Unknown,
        },
    ))
}

fn namespace_stream_timeout(operation: ArtifactObjectOperation) -> ArtifactS3NamespaceError {
    ArtifactS3NamespaceError::Runtime(ArtifactS3RuntimeError::classify(
        operation,
        1,
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Timeout,
            http_status: None,
            service_code: ArtifactS3ServiceCode::Unknown,
        },
    ))
}

fn startup_stream_timeout(operation: ArtifactObjectOperation) -> ArtifactS3StartupError {
    ArtifactS3StartupError::Runtime(ArtifactS3RuntimeError::classify(
        operation,
        1,
        ArtifactS3FailureObservation {
            kind: ArtifactS3FailureKind::Timeout,
            http_status: None,
            service_code: ArtifactS3ServiceCode::Unknown,
        },
    ))
}

fn finite_stream_runtime_error(
    operation: ArtifactObjectOperation,
    kind: ArtifactS3FailureKind,
) -> ArtifactS3RuntimeError {
    ArtifactS3RuntimeError::classify(
        operation,
        1,
        ArtifactS3FailureObservation {
            kind,
            http_status: None,
            service_code: ArtifactS3ServiceCode::Unknown,
        },
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub(crate) enum ArtifactS3NamespaceError {
    #[error("Artifact S3 namespace operation failed")]
    Runtime(#[source] ArtifactS3RuntimeError),
    #[error("non-empty Artifact S3 namespace is missing its ownership marker")]
    MarkerMissingForNonEmptyNamespace,
    #[error("Artifact S3 namespace marker content or version is invalid")]
    MarkerContentInvalid,
    #[error("Artifact S3 namespace list response is invalid")]
    ListResponseInvalid,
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
mod tests {
    use std::{
        collections::VecDeque,
        io::Read,
        sync::{Arc, Mutex},
    };

    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;
    use crate::service::artifact::{
        ArtifactObjectOperation, ArtifactRuntimeErrorClass, ArtifactS3PreparedObject,
        ArtifactS3ReadPumpOutcome, ArtifactS3RuntimeError,
    };

    const ACCESS_KEY: &str = "artifact-test-access";
    const SECRET_KEY: &str = "artifact-test-secret-never-log";
    const REGION: &str = "test-region-1";
    const BUCKET: &str = "test-bucket";

    fn options(endpoint_url: String) -> ArtifactS3ClientOptions {
        ArtifactS3ClientOptions::try_new(ArtifactS3ClientOptionsInput {
            endpoint_url,
            region: REGION.to_string(),
            bucket: BUCKET.to_string(),
            key_prefix: String::new(),
            access_key_id: ArtifactS3Secret::new(ACCESS_KEY),
            secret_access_key: ArtifactS3Secret::new(SECRET_KEY),
            connect_timeout_seconds: 5,
            operation_attempt_timeout_seconds: 1,
            operation_timeout_seconds: 3,
            stream_idle_timeout_seconds: 30,
            completion_timeout_seconds: 5,
        })
        .unwrap()
    }

    #[derive(Default)]
    struct FakeNamespaceState {
        pages: VecDeque<Result<ArtifactS3ListPage, ArtifactS3NamespaceError>>,
        marker: Option<Result<Vec<u8>, ArtifactS3NamespaceError>>,
        put: Option<Result<(), ArtifactS3NamespaceError>>,
        list_tokens: Vec<Option<String>>,
        get_calls: usize,
        put_calls: usize,
    }

    #[derive(Default)]
    struct FakeNamespaceTransport(Mutex<FakeNamespaceState>);

    impl FakeNamespaceTransport {
        fn scripted(state: FakeNamespaceState) -> Self {
            Self(Mutex::new(state))
        }
    }

    #[async_trait]
    impl ArtifactS3NamespaceTransport for FakeNamespaceTransport {
        async fn list_namespace_page(
            &self,
            continuation_token: Option<String>,
        ) -> Result<ArtifactS3ListPage, ArtifactS3NamespaceError> {
            let mut state = self.0.lock().unwrap();
            state.list_tokens.push(continuation_token);
            state.pages.pop_front().unwrap()
        }

        async fn get_marker(&self) -> Result<Vec<u8>, ArtifactS3NamespaceError> {
            let mut state = self.0.lock().unwrap();
            state.get_calls += 1;
            state.marker.take().unwrap()
        }

        async fn put_marker_if_absent(&self) -> Result<(), ArtifactS3NamespaceError> {
            let mut state = self.0.lock().unwrap();
            state.put_calls += 1;
            state.put.take().unwrap()
        }
    }

    fn namespace(prefix: &str) -> ArtifactS3Namespace {
        ArtifactS3Namespace::new(ArtifactS3KeyPrefix::parse(prefix).unwrap())
    }

    fn page(
        keys: &[&str],
        is_truncated: bool,
        next_continuation_token: Option<&str>,
    ) -> Result<ArtifactS3ListPage, ArtifactS3NamespaceError> {
        Ok(ArtifactS3ListPage {
            keys: keys.iter().map(|key| (*key).to_string()).collect(),
            is_truncated,
            next_continuation_token: next_continuation_token.map(str::to_string),
        })
    }

    fn conflict() -> ArtifactS3NamespaceError {
        ArtifactS3NamespaceError::Runtime(ArtifactS3RuntimeError::classify(
            ArtifactObjectOperation::Put,
            1,
            ArtifactS3FailureObservation {
                kind: ArtifactS3FailureKind::Service,
                http_status: Some(412),
                service_code: ArtifactS3ServiceCode::PreconditionFailed,
            },
        ))
    }

    async fn response_server(
        status: u16,
        response_headers: &'static str,
        max_requests: usize,
    ) -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&requests);
        let worker = tokio::spawn(async move {
            for _ in 0..max_requests {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut bytes = Vec::new();
                let mut buffer = [0_u8; 2048];
                loop {
                    let count = stream.read(&mut buffer).await.unwrap_or(0);
                    if count == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buffer[..count]);
                    if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                captured
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&bytes).into_owned());
                let reason = match status {
                    200 => "OK",
                    307 => "Temporary Redirect",
                    409 => "Conflict",
                    412 => "Precondition Failed",
                    503 => "Service Unavailable",
                    _ => "Test",
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n{response_headers}\r\n"
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });
        (format!("http://{address}"), requests, worker)
    }

    async fn scripted_response_server(
        responses: Vec<Vec<u8>>,
    ) -> (
        String,
        Arc<Mutex<Vec<Vec<u8>>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&requests);
        let worker = tokio::spawn(async move {
            for response in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let mut buffer = [0_u8; 2048];
                let (header_end, content_length) = loop {
                    let count = stream.read(&mut buffer).await.unwrap();
                    assert!(count > 0);
                    bytes.extend_from_slice(&buffer[..count]);
                    if let Some(header_end) = bytes
                        .windows(4)
                        .position(|window| window == b"\r\n\r\n")
                        .map(|position| position + 4)
                    {
                        let headers = String::from_utf8_lossy(&bytes[..header_end]);
                        let content_length = headers
                            .lines()
                            .find_map(|line| {
                                line.split_once(':').and_then(|(name, value)| {
                                    name.eq_ignore_ascii_case("content-length")
                                        .then(|| value.trim().parse::<usize>().unwrap())
                                })
                            })
                            .unwrap_or(0);
                        break (header_end, content_length);
                    }
                };
                while bytes.len() < header_end + content_length {
                    let count = stream.read(&mut buffer).await.unwrap();
                    assert!(count > 0);
                    bytes.extend_from_slice(&buffer[..count]);
                }
                captured.lock().unwrap().push(bytes);
                stream.write_all(&response).await.unwrap();
            }
        });
        (format!("http://{address}"), requests, worker)
    }

    #[tokio::test]
    async fn explicit_endpoint_path_style_region_credentials_and_checksums_reach_wire() {
        let (endpoint, requests, worker) = response_server(200, "", 1).await;
        let client = ArtifactS3Client::new(options(endpoint));
        client
            .sdk()
            .head_bucket()
            .bucket("test-bucket")
            .send()
            .await
            .unwrap();
        worker.await.unwrap();

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert!(request.starts_with("HEAD /test-bucket"));
        assert!(!request.to_ascii_lowercase().contains("host: test-bucket."));
        let authorization = request
            .lines()
            .find(|line| line.to_ascii_lowercase().starts_with("authorization:"))
            .unwrap();
        assert!(authorization.contains(ACCESS_KEY));
        assert!(authorization.contains(&format!("/{REGION}/s3/aws4_request")));
        assert!(!request.contains(SECRET_KEY));
        assert_eq!(client.timeouts().connect, Duration::from_secs(5));
        assert_eq!(client.timeouts().operation_attempt, Duration::from_secs(1));
        assert_eq!(client.timeouts().operation, Duration::from_secs(3));
        assert_eq!(client.timeouts().stream_idle, Duration::from_secs(30));
    }

    #[tokio::test]
    async fn sequential_reader_uses_one_plain_get_without_range_or_business_headers() {
        let body = b"artifact-s3-sequential-read-wire";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes()
        .into_iter()
        .chain(body.iter().copied())
        .collect::<Vec<_>>();
        let (endpoint, requests, worker) = scripted_response_server(vec![response]).await;
        let client = ArtifactS3Client::new(options(endpoint));
        let request_id = RequestRecordId::parse("7f1cc9e5-12f7-45eb-a020-71a0b742fef7").unwrap();
        let logical_key =
            ArtifactObjectKeyV1::for_request(&request_id, ArtifactKindV4::DownstreamResponse);
        let read = client
            .open_sequential_read(
                request_id,
                ArtifactKindV4::DownstreamResponse,
                &logical_key,
                body.len() as u64,
                Instant::now() + Duration::from_secs(3),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        let (mut bridge, completion) = read.into_parts();
        let observed = tokio::task::spawn_blocking(move || {
            let mut observed = Vec::new();
            bridge.read_to_end(&mut observed).unwrap();
            observed
        })
        .await
        .unwrap();
        assert_eq!(observed, body);
        assert_eq!(completion.wait().await, ArtifactS3ReadPumpOutcome::Complete);
        worker.await.unwrap();

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = String::from_utf8_lossy(&requests[0]);
        assert!(request.starts_with("GET /test-bucket/objects/v1/"));
        let lower = request.to_ascii_lowercase();
        for forbidden in [
            "\r\nrange:",
            "\r\nx-amz-acl:",
            "\r\nx-amz-tagging:",
            "\r\nx-amz-meta-",
            "\r\ncontent-encoding:",
            "\r\ncache-control:",
        ] {
            assert!(!lower.contains(forbidden));
        }
    }

    #[test]
    fn sdk_config_contains_the_frozen_timeout_retry_region_and_checksum_policy() {
        let config = build_sdk_config(options("https://s3.test.invalid".to_string()));
        assert_eq!(config.region().unwrap().as_ref(), REGION);
        assert_eq!(
            config.request_checksum_calculation(),
            Some(&RequestChecksumCalculation::WhenRequired)
        );
        assert_eq!(
            config.response_checksum_validation(),
            Some(&ResponseChecksumValidation::WhenRequired)
        );

        let retry = config.retry_config().unwrap();
        assert_eq!(retry.max_attempts(), ARTIFACT_S3_MAX_ATTEMPTS as u32);

        let timeout = config.timeout_config().unwrap();
        assert_eq!(timeout.connect_timeout(), Some(Duration::from_secs(5)));
        assert_eq!(
            timeout.operation_attempt_timeout(),
            Some(Duration::from_secs(1))
        );
        assert_eq!(timeout.operation_timeout(), Some(Duration::from_secs(3)));
    }

    #[test]
    fn sdk_lifecycle_models_normalize_only_disabled_or_pure_prefix_rules() {
        use aws_sdk_s3::types::{ExpirationStatus, LifecycleRule, LifecycleRuleFilter};

        let filtered = LifecycleRule::builder()
            .status(ExpirationStatus::Enabled)
            .filter(LifecycleRuleFilter::builder().prefix("other/").build())
            .build()
            .unwrap();
        assert_eq!(
            normalize_lifecycle_rule(&filtered),
            ArtifactS3LifecycleRule {
                enabled: true,
                filter: ArtifactS3LifecycleFilter::PurePrefix("other/".to_string()),
            }
        );

        let empty_filter = LifecycleRule::builder()
            .status(ExpirationStatus::Enabled)
            .filter(LifecycleRuleFilter::builder().build())
            .build()
            .unwrap();
        assert_eq!(
            normalize_lifecycle_rule(&empty_filter),
            ArtifactS3LifecycleRule {
                enabled: true,
                filter: ArtifactS3LifecycleFilter::Complex,
            }
        );

        let disabled_complex = LifecycleRule::builder()
            .status(ExpirationStatus::Disabled)
            .filter(
                LifecycleRuleFilter::builder()
                    .object_size_greater_than(1)
                    .build(),
            )
            .build()
            .unwrap();
        assert_eq!(
            normalize_lifecycle_rule(&disabled_complex),
            ArtifactS3LifecycleRule {
                enabled: false,
                filter: ArtifactS3LifecycleFilter::Complex,
            }
        );

        #[expect(
            deprecated,
            reason = "test the read-only compatibility path for legacy S3 Prefix rules"
        )]
        let legacy = LifecycleRule::builder()
            .status(ExpirationStatus::Enabled)
            .prefix("archive/")
            .build()
            .unwrap();
        assert_eq!(
            normalize_lifecycle_rule(&legacy),
            ArtifactS3LifecycleRule {
                enabled: true,
                filter: ArtifactS3LifecycleFilter::PurePrefix("archive/".to_string()),
            }
        );
    }

    #[tokio::test]
    async fn standard_retry_is_exactly_three_but_conflict_and_redirect_are_one_attempt() {
        let (endpoint, requests, worker) = response_server(503, "", 3).await;
        let client = ArtifactS3Client::new(options(endpoint));
        let error = client
            .sdk()
            .head_bucket()
            .bucket("test-bucket")
            .send()
            .await
            .unwrap_err();
        worker.await.unwrap();
        assert_eq!(requests.lock().unwrap().len(), 3);
        let classified =
            ArtifactS3RuntimeError::from_sdk(ArtifactObjectOperation::StartupProbe, 3, &error);
        assert_eq!(
            classified.class,
            ArtifactRuntimeErrorClass::ServiceUnavailable
        );
        assert!(classified.retryable);

        for (status, class) in [
            (409, ArtifactRuntimeErrorClass::Conflict),
            (412, ArtifactRuntimeErrorClass::Conflict),
            (307, ArtifactRuntimeErrorClass::RedirectRejected),
        ] {
            let headers = if status == 307 {
                "Location: http://127.0.0.1:9/must-not-follow\r\n"
            } else {
                ""
            };
            let (endpoint, requests, worker) = response_server(status, headers, 1).await;
            let client = ArtifactS3Client::new(options(endpoint));
            let error = client
                .sdk()
                .head_bucket()
                .bucket("test-bucket")
                .send()
                .await
                .unwrap_err();
            worker.await.unwrap();
            assert_eq!(requests.lock().unwrap().len(), 1);
            let classified =
                ArtifactS3RuntimeError::from_sdk(ArtifactObjectOperation::Head, 1, &error);
            assert_eq!(classified.class, class);
            assert!(!classified.retryable);
        }
    }

    #[tokio::test]
    async fn operation_timeout_is_bounded_and_classified_without_error_text() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let worker = tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let mut input = options(endpoint);
        input.timeouts.operation = Duration::from_secs(1);
        let client = ArtifactS3Client::new(input);
        let error = tokio::time::timeout(
            Duration::from_secs(3),
            client.sdk().head_bucket().bucket("test-bucket").send(),
        )
        .await
        .expect("outer test timeout must exceed the SDK operation timeout")
        .unwrap_err();
        worker.abort();
        let classified = ArtifactS3RuntimeError::from_sdk(ArtifactObjectOperation::Head, 1, &error);
        assert_eq!(classified.class, ArtifactRuntimeErrorClass::Timeout);
        assert!(classified.retryable);
        let safe = format!("{classified:?}");
        assert!(!safe.contains("127.0.0.1"));
        assert!(!safe.contains(SECRET_KEY));
    }

    #[tokio::test]
    async fn probe_body_stream_idle_timeout_is_enforced_after_response_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let worker = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut bytes = Vec::new();
            let mut buffer = [0_u8; 2048];
            while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = stream.read(&mut buffer).await.unwrap();
                assert!(count > 0);
                bytes.extend_from_slice(&buffer[..count]);
            }
            stream
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        ARTIFACT_S3_PROBE_CONTENT.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let mut options = options(endpoint);
        options.namespace = namespace("owned");
        options.timeouts.stream_idle = Duration::from_millis(50);
        let key = options.namespace.probe_key(uuid::Uuid::nil());
        let client = ArtifactS3Client::new(options);
        let error = client.probe_get_object(&key).await.unwrap_err();
        worker.abort();
        assert!(matches!(
            error,
            ArtifactS3StartupError::Runtime(error)
                if error.class == ArtifactRuntimeErrorClass::Timeout
        ));
    }

    #[tokio::test]
    async fn plaintext_on_https_is_classified_as_tls_without_exposing_connector_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("https://{}", listener.local_addr().unwrap());
        let worker = tokio::spawn(async move {
            for _ in 0..ARTIFACT_S3_MAX_ATTEMPTS {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                    .await
                    .unwrap();
            }
        });
        let client = ArtifactS3Client::new(options(endpoint));
        let error = client
            .sdk()
            .head_bucket()
            .bucket("test-bucket")
            .send()
            .await
            .unwrap_err();
        worker.abort();
        let classified = ArtifactS3RuntimeError::from_sdk(
            ArtifactObjectOperation::Head,
            ARTIFACT_S3_MAX_ATTEMPTS,
            &error,
        );
        assert_eq!(classified.class, ArtifactRuntimeErrorClass::Tls);
        assert!(!format!("{classified:?}").contains(SECRET_KEY));
    }

    #[tokio::test]
    async fn empty_namespace_is_taken_over_only_by_conditional_marker_create() {
        let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
            pages: VecDeque::from([page(&[], false, None)]),
            put: Some(Ok(())),
            ..Default::default()
        });
        let status = claim_namespace_with(&transport, &namespace("owned"))
            .await
            .unwrap();
        assert!(status.marker_created);
        assert_eq!(status.observed_objects, 0);
        assert!(status.accepting());
        assert!(!status.observation_degraded());
        let state = transport.0.lock().unwrap();
        assert_eq!(state.put_calls, 1);
        assert_eq!(state.get_calls, 0);
        assert_eq!(state.list_tokens, [None]);
    }

    #[tokio::test]
    async fn sdk_namespace_takeover_sends_exact_prefix_conditional_marker_and_body() {
        let list_body = "<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>test-bucket</Name><Prefix>owned/</Prefix><KeyCount>0</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated></ListBucketResult>";
        let responses = vec![
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list_body}",
                list_body.len()
            )
            .into_bytes(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        ];
        let (endpoint, requests, worker) = scripted_response_server(responses).await;
        let mut options = options(endpoint);
        options.namespace = namespace("owned");
        let client = ArtifactS3Client::new(options);
        let status = client.claim_namespace().await.unwrap();
        assert!(status.marker_created);
        worker.await.unwrap();

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        let list = String::from_utf8_lossy(&requests[0]);
        assert!(list.starts_with("GET /test-bucket"));
        assert!(list.contains("list-type=2"));
        assert!(list.contains("prefix=owned%2F"));

        let put = &requests[1];
        let header_end = put
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap()
            + 4;
        let headers = String::from_utf8_lossy(&put[..header_end]);
        assert!(headers.starts_with("PUT /test-bucket/owned/.cyder-request-artifact-root-v1"));
        assert!(
            headers
                .lines()
                .any(|line| line.eq_ignore_ascii_case("if-none-match: *"))
        );
        assert!(
            headers.lines().any(|line| {
                line.eq_ignore_ascii_case("content-type: application/octet-stream")
            })
        );
        assert_eq!(&put[header_end..], ARTIFACT_ROOT_MARKER_CONTENT);
    }

    #[tokio::test]
    async fn finite_put_wire_has_only_the_allowed_business_headers_and_exact_gzip_body() {
        let (endpoint, requests, worker) = scripted_response_server(vec![
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        ])
        .await;
        let mut options = options(endpoint);
        options.namespace = namespace("owned");
        let client = ArtifactS3Client::new(options);
        let body = bytes::Bytes::from_static(b"finite artifact body");
        let prepared = ArtifactS3PreparedObject::encode(&body).unwrap();
        let request_id = RequestRecordId::parse("5f1cc9e5-12f7-45eb-a020-71a0b742fef5").unwrap();
        let success = client
            .write_finite(request_id, ArtifactKindV4::DownstreamResponse, &body)
            .await
            .unwrap();
        worker.await.unwrap();
        assert_eq!(
            success.storage_backend,
            crate::service::artifact::ArtifactStorageBackendV4::S3
        );
        assert!(!success.reused_existing);

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        let header_end = request
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap()
            + 4;
        let headers = String::from_utf8_lossy(&request[..header_end]);
        assert!(headers.starts_with(
            "PUT /test-bucket/owned/objects/v1/5f/1c/5f1cc9e5-12f7-45eb-a020-71a0b742fef5/downstream-response.body.gz"
        ));
        assert!(
            headers
                .lines()
                .any(|line| line.eq_ignore_ascii_case("if-none-match: *"))
        );
        assert!(
            headers.lines().any(|line| {
                line.eq_ignore_ascii_case("content-type: application/octet-stream")
            })
        );
        let lower_headers = headers.to_ascii_lowercase();
        for forbidden in [
            "content-encoding:",
            "cache-control:",
            "x-amz-acl:",
            "x-amz-tagging:",
            "x-amz-meta-",
        ] {
            assert!(!lower_headers.contains(forbidden));
        }
        assert_eq!(&request[header_end..], prepared.bytes().as_ref());
    }

    #[tokio::test]
    async fn finite_conditional_conflict_performs_full_get_and_reuses_only_equal_bytes() {
        let body = bytes::Bytes::from_static(b"idempotent artifact body");
        let prepared = ArtifactS3PreparedObject::encode(&body).unwrap();
        let error_body = "<Error><Code>PreconditionFailed</Code></Error>";
        let put_response = format!(
                "HTTP/1.1 412 Precondition Failed\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{error_body}",
                error_body.len()
            ).into_bytes();
        let mut get_response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                prepared.bytes().len()
            ).into_bytes();
        get_response.extend_from_slice(prepared.bytes());
        let responses = vec![put_response, get_response];
        let (endpoint, requests, worker) = scripted_response_server(responses).await;
        let mut options = options(endpoint);
        options.namespace = namespace("owned");
        let client = ArtifactS3Client::new(options);
        let success = client
            .write_finite(
                RequestRecordId::parse("5f1cc9e5-12f7-45eb-a020-71a0b742fef5").unwrap(),
                ArtifactKindV4::UpstreamRequest,
                &body,
            )
            .await
            .unwrap();
        worker.await.unwrap();
        assert!(success.reused_existing);
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(String::from_utf8_lossy(&requests[0]).starts_with("PUT "));
        assert!(String::from_utf8_lossy(&requests[1]).starts_with("GET "));
    }

    #[tokio::test]
    async fn multipart_wire_is_sequential_and_complete_is_create_only() {
        let create_body = concat!(
            "<InitiateMultipartUploadResult>",
            "<Bucket>test-bucket</Bucket>",
            "<Key>owned/test.body.gz</Key>",
            "<UploadId>private-upload-id</UploadId>",
            "</InitiateMultipartUploadResult>"
        );
        let create_response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{create_body}",
            create_body.len()
        )
        .into_bytes();
        let upload_response =
            b"HTTP/1.1 200 OK\r\nETag: \"private-etag-1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec();
        let complete_body = concat!(
            "<CompleteMultipartUploadResult>",
            "<Bucket>test-bucket</Bucket>",
            "<Key>owned/test.body.gz</Key>",
            "<ETag>\"complete-etag\"</ETag>",
            "</CompleteMultipartUploadResult>"
        );
        let complete_response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{complete_body}",
            complete_body.len()
        )
        .into_bytes();
        let (endpoint, requests, worker) =
            scripted_response_server(vec![create_response, upload_response, complete_response])
                .await;
        let mut options = options(endpoint);
        options.namespace = namespace("owned");
        let client = ArtifactS3Client::new(options);
        let logical_key = crate::service::artifact::ArtifactObjectKeyV1::for_request(
            &RequestRecordId::parse("5f1cc9e5-12f7-45eb-a020-71a0b742fef5").unwrap(),
            ArtifactKindV4::UpstreamResponse,
        );
        let key = namespace("owned").final_key(&logical_key);
        let upload_id = ArtifactS3MultipartTransport::create_multipart(&client, &key)
            .await
            .unwrap();
        let body = bytes::Bytes::from_static(b"sequential-part-body");
        let etag =
            ArtifactS3MultipartTransport::upload_part(&client, &key, &upload_id, 1, body.clone())
                .await
                .unwrap();
        ArtifactS3MultipartTransport::complete_multipart_if_absent(
            &client,
            &key,
            &upload_id,
            &[ArtifactS3CompletedPart::new(1, etag)],
        )
        .await
        .unwrap();
        worker.await.unwrap();

        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        let create = String::from_utf8_lossy(&requests[0]);
        assert!(create.starts_with("POST "));
        assert!(create.contains("uploads"));
        assert!(
            create
                .to_ascii_lowercase()
                .contains("content-type: application/octet-stream")
        );

        let upload = &requests[1];
        let upload_header_end = upload
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap()
            + 4;
        let upload_headers = String::from_utf8_lossy(&upload[..upload_header_end]);
        assert!(upload_headers.starts_with("PUT "));
        assert!(upload_headers.contains("partNumber=1"));
        assert!(upload_headers.contains("uploadId=private-upload-id"));
        assert_eq!(&upload[upload_header_end..], body.as_ref());

        let complete = String::from_utf8_lossy(&requests[2]);
        assert!(complete.starts_with("POST "));
        assert!(complete.contains("uploadId=private-upload-id"));
        assert!(
            complete
                .lines()
                .any(|line| line.eq_ignore_ascii_case("if-none-match: *"))
        );
        assert!(complete.contains("<PartNumber>1</PartNumber>"));
        assert!(complete.contains("<ETag>&quot;private-etag-1&quot;</ETag>"));
        let lower = complete.to_ascii_lowercase();
        for forbidden in [
            "content-encoding:",
            "cache-control:",
            "x-amz-acl:",
            "x-amz-tagging:",
            "x-amz-meta-",
        ] {
            assert!(!lower.contains(forbidden));
        }
    }

    #[tokio::test]
    async fn paginated_valid_marker_preserves_unknown_objects_as_observation_degradation() {
        let prefix = "owned";
        let namespace = namespace(prefix);
        let request_id = crate::service::request_evidence::RequestRecordId::parse(
            "5f1cc9e5-12f7-45eb-a020-71a0b742fef5",
        )
        .unwrap();
        let final_key =
            namespace.final_key(&crate::service::artifact::ArtifactObjectKeyV1::for_request(
                &request_id,
                crate::service::artifact::ArtifactKindV4::DownstreamRequest,
            ));
        let marker_key = namespace.marker_key();
        let probe_key = namespace.probe_key(uuid::Uuid::nil());
        let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
            pages: VecDeque::from([
                page(
                    &[marker_key.as_str(), final_key.as_str()],
                    true,
                    Some("page-2"),
                ),
                page(&[probe_key.as_str(), "owned/operator-note"], false, None),
            ]),
            marker: Some(Ok(ARTIFACT_ROOT_MARKER_CONTENT.to_vec())),
            ..Default::default()
        });
        let status = claim_namespace_with(&transport, &namespace).await.unwrap();
        assert!(!status.marker_created);
        assert_eq!(status.observed_objects, 4);
        assert_eq!(status.managed_objects, 1);
        assert_eq!(status.reserved_objects, 1);
        assert_eq!(status.unknown_objects, 1);
        assert!(status.observation_degraded());
        assert!(status.accepting());
        let state = transport.0.lock().unwrap();
        assert_eq!(state.list_tokens, [None, Some("page-2".to_string())]);
        assert_eq!(state.get_calls, 1);
        assert_eq!(state.put_calls, 0);
    }

    #[tokio::test]
    async fn nonempty_namespace_without_marker_and_wrong_marker_are_rejected() {
        let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
            pages: VecDeque::from([page(&["owned/operator-note"], false, None)]),
            ..Default::default()
        });
        assert_eq!(
            claim_namespace_with(&transport, &namespace("owned"))
                .await
                .unwrap_err(),
            ArtifactS3NamespaceError::MarkerMissingForNonEmptyNamespace
        );

        let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
            pages: VecDeque::from([page(
                &["owned/.cyder-request-artifact-root-v1"],
                false,
                None,
            )]),
            marker: Some(Ok(b"wrong-marker\n".to_vec())),
            ..Default::default()
        });
        assert_eq!(
            claim_namespace_with(&transport, &namespace("owned"))
                .await
                .unwrap_err(),
            ArtifactS3NamespaceError::MarkerContentInvalid
        );
    }

    #[tokio::test]
    async fn marker_create_race_converges_only_after_full_exact_get() {
        let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
            pages: VecDeque::from([page(&[], false, None)]),
            marker: Some(Ok(ARTIFACT_ROOT_MARKER_CONTENT.to_vec())),
            put: Some(Err(conflict())),
            ..Default::default()
        });
        let status = claim_namespace_with(&transport, &namespace(""))
            .await
            .unwrap();
        assert!(!status.marker_created);
        assert_eq!(status.observed_objects, 1);
        let state = transport.0.lock().unwrap();
        assert_eq!(state.put_calls, 1);
        assert_eq!(state.get_calls, 1);
    }

    #[tokio::test]
    async fn truncated_list_requires_a_fresh_nonempty_continuation_token() {
        for token in [None, Some(""), Some("same-token")] {
            let initial_token = token.filter(|value| !value.is_empty()).map(str::to_string);
            let pages = if token == Some("same-token") {
                VecDeque::from([
                    page(&[], true, Some("same-token")),
                    page(&[], true, Some("same-token")),
                ])
            } else {
                VecDeque::from([page(&[], true, token)])
            };
            let transport = FakeNamespaceTransport::scripted(FakeNamespaceState {
                pages,
                ..Default::default()
            });
            let error = claim_namespace_with(&transport, &namespace("owned"))
                .await
                .unwrap_err();
            assert_eq!(error, ArtifactS3NamespaceError::ListResponseInvalid);
            if initial_token.is_some() {
                assert_eq!(transport.0.lock().unwrap().list_tokens.len(), 2);
            }
        }
    }

    #[test]
    fn options_enforce_frozen_timeout_bounds_and_redact_all_locator_and_credentials() {
        let endpoint = "https://s3.secret.internal";
        let mut options = options(endpoint.to_string());
        options.namespace = namespace("secret/prefix");
        let debug = format!("{options:?}");
        for forbidden in [
            endpoint,
            REGION,
            BUCKET,
            "secret/prefix",
            ACCESS_KEY,
            SECRET_KEY,
        ] {
            assert!(!debug.contains(forbidden));
        }
        assert!(debug.contains("<redacted>"));

        let invalid = ArtifactS3ClientOptions::try_new(ArtifactS3ClientOptionsInput {
            endpoint_url: endpoint.to_string(),
            region: REGION.to_string(),
            bucket: BUCKET.to_string(),
            key_prefix: "secret/prefix".to_string(),
            access_key_id: ArtifactS3Secret::new(ACCESS_KEY),
            secret_access_key: ArtifactS3Secret::new(SECRET_KEY),
            connect_timeout_seconds: 0,
            operation_attempt_timeout_seconds: 30,
            operation_timeout_seconds: 20,
            stream_idle_timeout_seconds: 4,
            completion_timeout_seconds: 10,
        });
        assert_eq!(
            invalid.unwrap_err(),
            ArtifactS3ClientOptionsError::ConnectTimeoutOutOfRange
        );
        for error in [
            ArtifactS3ClientOptionsError::Locator(ArtifactS3LocatorError::EndpointInvalid),
            ArtifactS3ClientOptionsError::Locator(ArtifactS3LocatorError::RegionInvalid),
            ArtifactS3ClientOptionsError::Locator(ArtifactS3LocatorError::BucketInvalid),
            ArtifactS3ClientOptionsError::Locator(ArtifactS3LocatorError::KeyPrefixInvalid),
            ArtifactS3ClientOptionsError::CredentialsRequired,
            ArtifactS3ClientOptionsError::ConnectTimeoutOutOfRange,
            ArtifactS3ClientOptionsError::AttemptTimeoutOutOfRange,
            ArtifactS3ClientOptionsError::OperationTimeoutOutOfRange,
            ArtifactS3ClientOptionsError::StreamIdleTimeoutOutOfRange,
            ArtifactS3ClientOptionsError::OperationShorterThanAttempt,
            ArtifactS3ClientOptionsError::OperationExceedsCompletion,
        ] {
            let text = error.to_string();
            assert!(!text.contains(endpoint));
            assert!(!text.contains(ACCESS_KEY));
            assert!(!text.contains(SECRET_KEY));
        }
    }
}
