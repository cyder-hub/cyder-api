use async_trait::async_trait;
use sha2::{Digest, Sha256};

use super::super::*;
use super::*;
use crate::service::artifact::lower_digest;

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
    ) -> Result<ArtifactS3GetObject, ArtifactS3RuntimeError> {
        let output = self
            .client
            .get_object()
            .bucket(self.bucket.as_str())
            .key(key.as_str())
            .send()
            .await
            .map_err(|error| sdk_runtime_error(ArtifactObjectOperation::Get, &error))?;
        Ok(ArtifactS3GetObject {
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
        continuation: Option<&ArtifactS3ContinuationToken>,
        limit: usize,
    ) -> Result<ArtifactS3ObjectPage, ArtifactS3RuntimeError> {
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
            .map(|object| ArtifactS3ListedObject {
                physical_key: object.key().unwrap_or_default().to_string(),
                modified_at_millis: object
                    .last_modified()
                    .and_then(|value| value.to_millis().ok()),
                size_bytes: object.size().and_then(|value| u64::try_from(value).ok()),
            })
            .collect();
        let next = output
            .next_continuation_token()
            .and_then(ArtifactS3ContinuationToken::new);
        if output.is_truncated().unwrap_or(false) && next.is_none() {
            return Err(finite_stream_runtime_error(
                ArtifactObjectOperation::List,
                ArtifactS3FailureKind::Protocol,
            ));
        }
        Ok(ArtifactS3ObjectPage { objects, next })
    }

    async fn list_multipart_uploads(
        &self,
        _prefix: &str,
        cursor: Option<&ArtifactS3MultipartCursorToken>,
        limit: usize,
    ) -> Result<ArtifactS3MultipartPage, ArtifactS3RuntimeError> {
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
            .map(|upload| ArtifactS3ListedMultipart {
                physical_key: upload.key().unwrap_or_default().to_string(),
                upload_id: upload
                    .upload_id()
                    .and_then(|value| ArtifactS3MultipartUploadId::new(value).ok()),
                initiated_at_millis: upload.initiated().and_then(|value| value.to_millis().ok()),
            })
            .collect();
        let next = ArtifactS3MultipartCursorToken::new(
            output.next_key_marker().map(str::to_string),
            output.next_upload_id_marker().map(str::to_string),
        );
        if output.is_truncated().unwrap_or(false) && next.is_none() {
            return Err(finite_stream_runtime_error(
                ArtifactObjectOperation::List,
                ArtifactS3FailureKind::Protocol,
            ));
        }
        Ok(ArtifactS3MultipartPage { uploads, next })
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
    ) -> Result<ArtifactS3HeadStatus, ArtifactS3RuntimeError> {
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
                .map(|stored_size_bytes| ArtifactS3HeadStatus::Present { stored_size_bytes })
                .ok_or_else(|| {
                    finite_stream_runtime_error(
                        ArtifactObjectOperation::Head,
                        ArtifactS3FailureKind::Protocol,
                    )
                }),
            Err(error) => {
                let error = sdk_runtime_error(ArtifactObjectOperation::Head, &error);
                if error.class == ArtifactRuntimeErrorClass::NotFound {
                    Ok(ArtifactS3HeadStatus::Missing)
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

pub(super) fn normalize_lifecycle_rule(
    rule: &aws_sdk_s3::types::LifecycleRule,
) -> ArtifactS3LifecycleRule {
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

fn startup_sdk_error<E>(
    operation: ArtifactObjectOperation,
    error: &aws_sdk_s3::error::SdkError<E>,
) -> ArtifactS3StartupError
where
    E: aws_sdk_s3::error::ProvideErrorMetadata,
{
    ArtifactS3StartupError::Runtime(sdk_runtime_error(operation, error))
}

pub(super) fn sdk_runtime_error<E>(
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
