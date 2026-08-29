use std::{fmt, io, time::Duration};

use aws_sdk_s3::{
    Client,
    config::{
        BehaviorVersion, Config, Credentials, Region, RequestChecksumCalculation,
        ResponseChecksumValidation,
        retry::{ClassifyRetry, RetryAction, RetryConfig},
        timeout::TimeoutConfig,
    },
    primitives::ByteStream,
    types::{CompletedMultipartUpload, CompletedPart as SdkCompletedPart},
};
use bytes::Bytes;
use tokio::runtime::Handle;

use super::error::{
    S3_MAX_ATTEMPTS, condition_error, protocol_error, sdk_error, timeout_error, transport_error,
};
use crate::{
    CompletedPart, EntityTag, MultipartUpload, ObjectKey, ObjectMetadata, ObjectReader,
    ObjectStoreError, ObjectStoreErrorKind, ObjectStoreOperation, ObjectWriteCondition,
    ObjectWriteDisposition, ObjectWriteOutcome, ObjectWriteSpec, ObjectWriter, S3StoreOptions,
    ScanCursor, ScanEntry, ScanEntryKind, ScanPage, ScanRequest, ScanSpace, UploadedPart,
};

const S3_KEY_MAX_BYTES: usize = 1_024;
const S3_MULTIPART_PART_MAX: u16 = 10_000;

pub(crate) struct S3StoreBackend {
    pub(super) client: Client,
    pub(super) runtime: Handle,
    pub(super) bucket: String,
    pub(super) key_prefix: String,
    pub(super) stream_idle_timeout: Duration,
}

impl S3StoreBackend {
    pub(crate) fn new(options: S3StoreOptions, runtime: Handle) -> Self {
        let client = Client::from_conf(build_sdk_config(&options));
        Self {
            client,
            runtime,
            bucket: options.bucket().to_string(),
            key_prefix: options.key_prefix().to_string(),
            stream_idle_timeout: options.timeouts().stream_idle,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn fixed_minio_client(&self) -> Client {
        self.client.clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn fixed_minio_bucket(&self) -> &str {
        &self.bucket
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn fixed_minio_physical_key(&self, logical_key: &str) -> String {
        self.physical_logical_key(logical_key, ObjectStoreOperation::FinishWrite)
            .expect("fixed MinIO fixture key must satisfy the production S3 contract")
    }

    pub(crate) async fn startup(
        &self,
        marker: &crate::NamespaceMarker,
    ) -> Result<crate::StoreHealth, ObjectStoreError> {
        super::startup::run_startup_gate(self, marker).await
    }

    pub(crate) fn head_blocking(
        &self,
        key: &ObjectKey,
    ) -> Result<ObjectMetadata, ObjectStoreError> {
        let physical_key = self.physical_key(key, ObjectStoreOperation::Head)?;
        let output = self
            .runtime
            .block_on(
                self.client
                    .head_object()
                    .bucket(&self.bucket)
                    .key(physical_key)
                    .send(),
            )
            .map_err(|error| sdk_error(ObjectStoreOperation::Head, &error))?;
        let size_bytes = output
            .content_length()
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| protocol_error(ObjectStoreOperation::Head))?;
        Ok(ObjectMetadata {
            size_bytes,
            entity_tag: output.e_tag().and_then(valid_entity_tag),
            modified_at_unix_ms: output
                .last_modified()
                .and_then(|value| value.to_millis().ok()),
        })
    }

    pub(crate) fn open_reader_blocking(
        &self,
        key: &ObjectKey,
    ) -> Result<ObjectReader, ObjectStoreError> {
        let physical_key = self.physical_key(key, ObjectStoreOperation::OpenRead)?;
        let output = self
            .runtime
            .block_on(
                self.client
                    .get_object()
                    .bucket(&self.bucket)
                    .key(physical_key)
                    .send(),
            )
            .map_err(|error| sdk_error(ObjectStoreOperation::OpenRead, &error))?;
        Ok(ObjectReader::s3(S3ObjectReader {
            runtime: self.runtime.clone(),
            body: output.body,
            buffered: Bytes::new(),
            offset: 0,
            stream_idle_timeout: self.stream_idle_timeout,
        }))
    }

    pub(crate) fn begin_write_blocking(
        &self,
        spec: ObjectWriteSpec,
    ) -> Result<ObjectWriter, ObjectStoreError> {
        if spec.staging_key().is_some() {
            return Err(crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                ObjectStoreOperation::BeginWrite,
                ObjectStoreErrorKind::InvalidInput,
            ));
        }
        self.physical_key(spec.key(), ObjectStoreOperation::BeginWrite)?;
        Ok(ObjectWriter::buffered(spec))
    }

    pub(crate) fn finish_write_blocking(
        &self,
        writer: ObjectWriter,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        let (spec, bytes) = writer.into_buffered_parts().ok_or_else(|| {
            crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                ObjectStoreOperation::FinishWrite,
                ObjectStoreErrorKind::InvalidInput,
            )
        })?;
        if spec
            .expected_size_bytes()
            .is_some_and(|expected| expected != bytes.len() as u64)
        {
            return Err(crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                ObjectStoreOperation::FinishWrite,
                ObjectStoreErrorKind::InvalidInput,
            ));
        }
        let physical_key = self.physical_key(spec.key(), ObjectStoreOperation::FinishWrite)?;
        let mut request = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(physical_key)
            .content_type("application/octet-stream")
            .body(ByteStream::from(bytes.clone()));
        request = match spec.condition() {
            ObjectWriteCondition::Unconditional => request,
            ObjectWriteCondition::IfAbsent => request.if_none_match("*"),
            ObjectWriteCondition::IfMatch(entity_tag) => request.if_match(entity_tag.as_str()),
        };
        let output = self.runtime.block_on(request.send()).map_err(|error| {
            condition_error(
                sdk_error(ObjectStoreOperation::FinishWrite, &error),
                spec.condition(),
            )
        })?;
        Ok(ObjectWriteOutcome {
            metadata: ObjectMetadata {
                size_bytes: bytes.len() as u64,
                entity_tag: output.e_tag().and_then(valid_entity_tag),
                modified_at_unix_ms: None,
            },
            disposition: if matches!(spec.condition(), ObjectWriteCondition::IfAbsent) {
                ObjectWriteDisposition::Created
            } else {
                ObjectWriteDisposition::Replaced
            },
        })
    }

    pub(crate) fn abort_write_blocking(
        &self,
        writer: ObjectWriter,
    ) -> Result<(), ObjectStoreError> {
        let (spec, _) = writer.into_buffered_parts().ok_or_else(|| {
            crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                ObjectStoreOperation::AbortWrite,
                ObjectStoreErrorKind::InvalidInput,
            )
        })?;
        self.physical_key(spec.key(), ObjectStoreOperation::AbortWrite)?;
        Ok(())
    }

    pub(crate) fn delete_blocking(&self, key: &ObjectKey) -> Result<(), ObjectStoreError> {
        let physical_key = self.physical_key(key, ObjectStoreOperation::Delete)?;
        match self.runtime.block_on(
            self.client
                .delete_object()
                .bucket(&self.bucket)
                .key(physical_key)
                .send(),
        ) {
            Ok(_) => Ok(()),
            Err(error) => {
                let error = sdk_error(ObjectStoreOperation::Delete, &error);
                if error.kind() == ObjectStoreErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }

    pub(crate) fn scan_blocking(&self, request: ScanRequest) -> Result<ScanPage, ObjectStoreError> {
        match request.space() {
            ScanSpace::Objects => self.scan_objects_blocking(request),
            ScanSpace::Multipart => self.scan_multipart_blocking(request),
            ScanSpace::Staging => Err(crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                ObjectStoreOperation::Scan,
                ObjectStoreErrorKind::BackendUnavailable,
            )),
        }
    }

    fn scan_objects_blocking(&self, request: ScanRequest) -> Result<ScanPage, ObjectStoreError> {
        let continuation = match request.cursor() {
            Some(cursor) => Some(
                cursor
                    .s3_object_token()
                    .ok_or_else(|| invalid(ObjectStoreOperation::Scan))?
                    .to_string(),
            ),
            None => None,
        };
        let logical_prefix = request.prefix().unwrap_or("objects/v1/");
        let physical_prefix = self.physical_scan_prefix(logical_prefix)?;
        let limit = i32::try_from(request.limit().min(1_000)).unwrap_or(1_000);
        let output = self
            .runtime
            .block_on(
                self.client
                    .list_objects_v2()
                    .bucket(&self.bucket)
                    .prefix(physical_prefix)
                    .set_continuation_token(continuation.clone())
                    .max_keys(limit)
                    .send(),
            )
            .map_err(|error| sdk_error(ObjectStoreOperation::Scan, &error))?;
        let entries: Vec<_> = output
            .contents()
            .iter()
            .map(|object| {
                let modified = object
                    .last_modified()
                    .and_then(|value| value.to_millis().ok());
                object
                    .key()
                    .and_then(|key| self.strip_namespace_prefix(key))
                    .filter(|key| key.starts_with(logical_prefix))
                    .and_then(|key| ObjectKey::parse(key).ok())
                    .map(|key| ScanEntry::object(key, modified))
                    .unwrap_or_else(|| ScanEntry::unknown(modified))
            })
            .collect();
        let next_cursor = if output.is_truncated().unwrap_or(false) {
            let next = output
                .next_continuation_token()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| protocol_error(ObjectStoreOperation::Scan))?;
            if continuation.as_deref() == Some(next) {
                return Err(protocol_error(ObjectStoreOperation::Scan));
            }
            Some(ScanCursor::s3_objects(next.to_string()))
        } else {
            None
        };
        let unknown = entries
            .iter()
            .filter(|entry| entry.kind() == ScanEntryKind::Unknown)
            .count();
        Ok(ScanPage {
            examined: entries.len(),
            entries,
            next_cursor,
            unknown,
        })
    }

    fn scan_multipart_blocking(&self, request: ScanRequest) -> Result<ScanPage, ObjectStoreError> {
        let cursor = match request.cursor() {
            Some(cursor) => Some(
                cursor
                    .s3_multipart_tokens()
                    .ok_or_else(|| invalid(ObjectStoreOperation::Scan))?,
            ),
            None => None,
        };
        let logical_prefix = request.prefix().unwrap_or("objects/v1/");
        let limit = i32::try_from(request.limit().min(1_000)).unwrap_or(1_000);
        // MinIO supports bucket-wide and exact-object multipart listing, but not
        // an arbitrary namespace prefix. Filter after listing and count every
        // out-of-namespace observation as unknown.
        let output = self
            .runtime
            .block_on(
                self.client
                    .list_multipart_uploads()
                    .bucket(&self.bucket)
                    .set_key_marker(cursor.as_ref().and_then(|(key, _)| key.as_ref()).cloned())
                    .set_upload_id_marker(
                        cursor
                            .as_ref()
                            .and_then(|(_, upload_id)| upload_id.as_ref())
                            .cloned(),
                    )
                    .max_uploads(limit)
                    .send(),
            )
            .map_err(|error| sdk_error(ObjectStoreOperation::Scan, &error))?;
        let entries: Vec<_> = output
            .uploads()
            .iter()
            .map(|upload| {
                let initiated = upload.initiated().and_then(|value| value.to_millis().ok());
                upload
                    .key()
                    .and_then(|key| self.strip_namespace_prefix(key))
                    .filter(|key| key.starts_with(logical_prefix))
                    .and_then(|key| ObjectKey::parse(key).ok())
                    .zip(
                        upload
                            .upload_id()
                            .filter(|upload_id| !upload_id.is_empty())
                            .map(str::to_string),
                    )
                    .map(|(key, upload_id)| {
                        ScanEntry::multipart(MultipartUpload::observed(key, upload_id), initiated)
                    })
                    .unwrap_or_else(|| ScanEntry::unknown(initiated))
            })
            .collect();
        let next_cursor = if output.is_truncated().unwrap_or(false) {
            let next_key = output.next_key_marker().filter(|value| !value.is_empty());
            let next_upload_id = output
                .next_upload_id_marker()
                .filter(|value| !value.is_empty());
            if next_key.is_none() && next_upload_id.is_none() {
                return Err(protocol_error(ObjectStoreOperation::Scan));
            }
            if cursor.as_ref().is_some_and(|(key, upload_id)| {
                key.as_deref() == next_key && upload_id.as_deref() == next_upload_id
            }) {
                return Err(protocol_error(ObjectStoreOperation::Scan));
            }
            Some(ScanCursor::s3_multipart(next_key, next_upload_id))
        } else {
            None
        };
        let unknown = entries
            .iter()
            .filter(|entry| entry.kind() == ScanEntryKind::Unknown)
            .count();
        Ok(ScanPage {
            examined: entries.len(),
            entries,
            next_cursor,
            unknown,
        })
    }

    pub(crate) fn create_multipart_blocking(
        &self,
        spec: ObjectWriteSpec,
    ) -> Result<MultipartUpload, ObjectStoreError> {
        if spec.staging_key().is_some() {
            return Err(crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                ObjectStoreOperation::CreateMultipart,
                ObjectStoreErrorKind::InvalidInput,
            ));
        }
        let physical_key = self.physical_key(spec.key(), ObjectStoreOperation::CreateMultipart)?;
        let output = self
            .runtime
            .block_on(
                self.client
                    .create_multipart_upload()
                    .bucket(&self.bucket)
                    .key(physical_key)
                    .content_type("application/octet-stream")
                    .send(),
            )
            .map_err(|error| sdk_error(ObjectStoreOperation::CreateMultipart, &error))?;
        let upload_id = output
            .upload_id()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| protocol_error(ObjectStoreOperation::CreateMultipart))?;
        Ok(MultipartUpload::new(spec, upload_id.to_string()))
    }

    pub(crate) fn upload_part_blocking(
        &self,
        upload: &MultipartUpload,
        part_number: u16,
        bytes: &[u8],
    ) -> Result<UploadedPart, ObjectStoreError> {
        if !(1..=S3_MULTIPART_PART_MAX).contains(&part_number) || bytes.is_empty() {
            return Err(crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                ObjectStoreOperation::UploadPart,
                ObjectStoreErrorKind::InvalidInput,
            ));
        }
        let physical_key = self.physical_key(upload.key(), ObjectStoreOperation::UploadPart)?;
        let output = self
            .runtime
            .block_on(
                self.client
                    .upload_part()
                    .bucket(&self.bucket)
                    .key(physical_key)
                    .upload_id(upload.id())
                    .part_number(i32::from(part_number))
                    .body(ByteStream::from(Bytes::copy_from_slice(bytes)))
                    .send(),
            )
            .map_err(|error| sdk_error(ObjectStoreOperation::UploadPart, &error))?;
        let entity_tag = output
            .e_tag()
            .and_then(valid_entity_tag)
            .ok_or_else(|| protocol_error(ObjectStoreOperation::UploadPart))?;
        Ok(UploadedPart {
            part_number,
            size_bytes: bytes.len() as u64,
            entity_tag,
        })
    }

    pub(crate) fn complete_multipart_blocking(
        &self,
        upload: &MultipartUpload,
        parts: Vec<CompletedPart>,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        let size_bytes = validate_completed_parts(&parts, upload.spec())?;
        let physical_key =
            self.physical_key(upload.key(), ObjectStoreOperation::CompleteMultipart)?;
        let completed_parts = parts
            .iter()
            .map(|part| {
                SdkCompletedPart::builder()
                    .part_number(i32::from(part.part_number))
                    .e_tag(part.entity_tag.as_str())
                    .build()
            })
            .collect();
        let multipart = CompletedMultipartUpload::builder()
            .set_parts(Some(completed_parts))
            .build();
        let mut request = self
            .client
            .complete_multipart_upload()
            .bucket(&self.bucket)
            .key(physical_key)
            .upload_id(upload.id())
            .multipart_upload(multipart);
        request = match upload.spec().condition() {
            ObjectWriteCondition::Unconditional => request,
            ObjectWriteCondition::IfAbsent => request.if_none_match("*"),
            ObjectWriteCondition::IfMatch(entity_tag) => request.if_match(entity_tag.as_str()),
        };
        let output = self.runtime.block_on(request.send()).map_err(|error| {
            condition_error(
                sdk_error(ObjectStoreOperation::CompleteMultipart, &error),
                upload.spec().condition(),
            )
        })?;
        Ok(ObjectWriteOutcome {
            metadata: ObjectMetadata {
                size_bytes,
                entity_tag: output.e_tag().and_then(valid_entity_tag),
                modified_at_unix_ms: None,
            },
            disposition: if matches!(upload.spec().condition(), ObjectWriteCondition::IfAbsent) {
                ObjectWriteDisposition::Created
            } else {
                ObjectWriteDisposition::Replaced
            },
        })
    }

    pub(crate) fn abort_multipart_blocking(
        &self,
        upload: MultipartUpload,
    ) -> Result<(), ObjectStoreError> {
        let physical_key = self.physical_key(upload.key(), ObjectStoreOperation::AbortMultipart)?;
        match self.runtime.block_on(
            self.client
                .abort_multipart_upload()
                .bucket(&self.bucket)
                .key(physical_key)
                .upload_id(upload.id())
                .send(),
        ) {
            Ok(_) => Ok(()),
            Err(error) => {
                let error = sdk_error(ObjectStoreOperation::AbortMultipart, &error);
                if error.kind() == ObjectStoreErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }

    pub(super) fn physical_key(
        &self,
        key: &ObjectKey,
        operation: ObjectStoreOperation,
    ) -> Result<String, ObjectStoreError> {
        let value = if self.key_prefix.is_empty() {
            key.as_str().to_string()
        } else {
            format!("{}/{}", self.key_prefix, key.as_str())
        };
        if value.len() > S3_KEY_MAX_BYTES {
            return Err(crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                operation,
                ObjectStoreErrorKind::InvalidInput,
            ));
        }
        Ok(value)
    }

    pub(super) fn physical_logical_key(
        &self,
        logical_key: &str,
        operation: ObjectStoreOperation,
    ) -> Result<String, ObjectStoreError> {
        let value = if self.key_prefix.is_empty() {
            logical_key.to_string()
        } else {
            format!("{}/{logical_key}", self.key_prefix)
        };
        if logical_key.is_empty() || value.len() > S3_KEY_MAX_BYTES {
            return Err(crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                operation,
                ObjectStoreErrorKind::InvalidInput,
            ));
        }
        Ok(value)
    }

    pub(super) fn namespace_list_prefix(&self) -> String {
        if self.key_prefix.is_empty() {
            String::new()
        } else {
            format!("{}/", self.key_prefix)
        }
    }

    fn physical_scan_prefix(&self, logical_prefix: &str) -> Result<String, ObjectStoreError> {
        if logical_prefix.is_empty() {
            Ok(self.namespace_list_prefix())
        } else {
            self.physical_logical_key(logical_prefix, ObjectStoreOperation::Scan)
        }
    }

    pub(super) fn strip_namespace_prefix<'a>(&self, physical_key: &'a str) -> Option<&'a str> {
        if self.key_prefix.is_empty() {
            Some(physical_key)
        } else {
            physical_key.strip_prefix(&self.namespace_list_prefix())
        }
    }
}

impl fmt::Debug for S3StoreBackend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("S3StoreBackend")
            .field("stream_idle_timeout", &self.stream_idle_timeout)
            .finish_non_exhaustive()
    }
}

pub(crate) struct S3ObjectReader {
    runtime: Handle,
    body: ByteStream,
    buffered: Bytes,
    offset: usize,
    stream_idle_timeout: Duration,
}

impl S3ObjectReader {
    pub(crate) fn read_blocking(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        loop {
            if self.offset < self.buffered.len() {
                let remaining = &self.buffered[self.offset..];
                let count = remaining.len().min(output.len());
                output[..count].copy_from_slice(&remaining[..count]);
                self.offset += count;
                if self.offset == self.buffered.len() {
                    self.buffered = Bytes::new();
                    self.offset = 0;
                }
                return Ok(count);
            }
            let runtime = self.runtime.clone();
            let stream_idle_timeout = self.stream_idle_timeout;
            let next = runtime
                .block_on(async {
                    tokio::time::timeout(stream_idle_timeout, self.body.next()).await
                })
                .map_err(|_| object_reader_io(timeout_error(ObjectStoreOperation::OpenRead)))?;
            let Some(bytes) = next else {
                return Ok(0);
            };
            let bytes = bytes
                .map_err(|_| object_reader_io(transport_error(ObjectStoreOperation::OpenRead)))?;
            if !bytes.is_empty() {
                self.buffered = bytes;
            }
        }
    }
}

impl fmt::Debug for S3ObjectReader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("S3ObjectReader(<opaque>)")
    }
}

fn build_sdk_config(options: &S3StoreOptions) -> Config {
    let timeouts = options.timeouts();
    let timeout_config = TimeoutConfig::builder()
        .connect_timeout(timeouts.connect)
        .operation_attempt_timeout(timeouts.operation_attempt)
        .operation_timeout(timeouts.operation)
        .build();
    let retry_config = RetryConfig::standard().with_max_attempts(u32::from(S3_MAX_ATTEMPTS));
    let credentials = Credentials::new(
        options.access_key_id().expose(),
        options.secret_access_key().expose(),
        None,
        None,
        "cyder-object-store-s3-explicit",
    );
    Config::builder()
        .behavior_version(BehaviorVersion::latest())
        .endpoint_url(options.endpoint_url().to_string())
        .region(Region::new(options.region().to_string()))
        .credentials_provider(credentials)
        .force_path_style(true)
        .disable_multi_region_access_points(true)
        .disable_s3_express_session_auth(true)
        .timeout_config(timeout_config)
        .retry_config(retry_config)
        .retry_classifier(S3ForbiddenRetryClassifier)
        .request_checksum_calculation(RequestChecksumCalculation::WhenRequired)
        .response_checksum_validation(ResponseChecksumValidation::WhenRequired)
        .build()
}

#[derive(Debug)]
struct S3ForbiddenRetryClassifier;

impl ClassifyRetry for S3ForbiddenRetryClassifier {
    fn name(&self) -> &'static str {
        "CyderS3ForbiddenRetryClassifier"
    }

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
}

fn valid_entity_tag(value: &str) -> Option<EntityTag> {
    EntityTag::try_new(value.to_string()).ok()
}

fn invalid(operation: ObjectStoreOperation) -> ObjectStoreError {
    crate::ObjectStoreError::new(
        crate::BackendKind::S3,
        operation,
        ObjectStoreErrorKind::InvalidInput,
    )
}

fn validate_completed_parts(
    parts: &[CompletedPart],
    spec: &ObjectWriteSpec,
) -> Result<u64, ObjectStoreError> {
    if parts.is_empty() || parts.len() > usize::from(S3_MULTIPART_PART_MAX) {
        return Err(crate::ObjectStoreError::new(
            crate::BackendKind::S3,
            ObjectStoreOperation::CompleteMultipart,
            ObjectStoreErrorKind::InvalidInput,
        ));
    }
    let mut previous = 0;
    let mut size_bytes = 0_u64;
    for part in parts {
        if part.part_number <= previous
            || part.part_number > S3_MULTIPART_PART_MAX
            || part.size_bytes == 0
        {
            return Err(crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                ObjectStoreOperation::CompleteMultipart,
                ObjectStoreErrorKind::InvalidInput,
            ));
        }
        previous = part.part_number;
        size_bytes = size_bytes.checked_add(part.size_bytes).ok_or_else(|| {
            crate::ObjectStoreError::new(
                crate::BackendKind::S3,
                ObjectStoreOperation::CompleteMultipart,
                ObjectStoreErrorKind::InvalidInput,
            )
        })?;
    }
    if spec
        .expected_size_bytes()
        .is_some_and(|expected| expected != size_bytes)
    {
        return Err(crate::ObjectStoreError::new(
            crate::BackendKind::S3,
            ObjectStoreOperation::CompleteMultipart,
            ObjectStoreErrorKind::InvalidInput,
        ));
    }
    Ok(size_bytes)
}

fn object_reader_io(error: ObjectStoreError) -> io::Error {
    io::Error::other(error)
}

#[cfg(test)]
mod tests {
    use std::{io::Read, time::Duration};

    use crate::{ObjectWriteCondition, RedactedSecret, S3StoreOptionsInput, S3Timeouts};

    use super::*;

    fn options(prefix: &str) -> S3StoreOptions {
        S3StoreOptions::try_new(S3StoreOptionsInput {
            endpoint_url: "http://127.0.0.1:9000".to_string(),
            region: "test-1".to_string(),
            bucket: "private-bucket".to_string(),
            key_prefix: prefix.to_string(),
            access_key_id: RedactedSecret::new("private-access"),
            secret_access_key: RedactedSecret::new("private-secret"),
            timeouts: S3Timeouts {
                connect: Duration::from_secs(1),
                operation_attempt: Duration::from_secs(2),
                operation: Duration::from_secs(3),
                stream_idle: Duration::from_secs(5),
            },
        })
        .unwrap()
    }

    #[test]
    fn client_construction_and_prefix_mapping_are_redacted_and_exact() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let store = S3StoreBackend::new(options("managed/prefix"), runtime.handle().clone());
        let key = ObjectKey::parse("objects/v1/exact.bin").unwrap();
        assert_eq!(
            store
                .physical_key(&key, ObjectStoreOperation::FinishWrite)
                .unwrap(),
            "managed/prefix/objects/v1/exact.bin"
        );
        let output = format!("{store:?}");
        for forbidden in [
            "127.0.0.1",
            "private-bucket",
            "managed/prefix",
            "private-access",
            "private-secret",
        ] {
            assert!(!output.contains(forbidden));
        }
    }

    #[test]
    fn multipart_completion_requires_strict_order_sizes_and_expected_total() {
        let spec = ObjectWriteSpec::new(
            ObjectKey::parse("objects/v1/multipart.bin").unwrap(),
            ObjectWriteCondition::IfAbsent,
        )
        .with_expected_size(9);
        let parts = vec![
            CompletedPart {
                part_number: 1,
                size_bytes: 4,
                entity_tag: EntityTag::try_new("etag-1").unwrap(),
            },
            CompletedPart {
                part_number: 2,
                size_bytes: 5,
                entity_tag: EntityTag::try_new("etag-2").unwrap(),
            },
        ];
        assert_eq!(validate_completed_parts(&parts, &spec).unwrap(), 9);

        let mut unordered = parts.clone();
        unordered.swap(0, 1);
        assert_eq!(
            validate_completed_parts(&unordered, &spec)
                .unwrap_err()
                .kind(),
            ObjectStoreErrorKind::InvalidInput
        );
        let wrong_total = ObjectWriteSpec::new(
            ObjectKey::parse("objects/v1/multipart.bin").unwrap(),
            ObjectWriteCondition::IfAbsent,
        )
        .with_expected_size(10);
        assert_eq!(
            validate_completed_parts(&parts, &wrong_total)
                .unwrap_err()
                .kind(),
            ObjectStoreErrorKind::InvalidInput
        );
    }

    #[test]
    fn object_reader_enters_the_injected_runtime_before_constructing_idle_timeout() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let reader = ObjectReader::s3(S3ObjectReader {
            runtime: runtime.handle().clone(),
            body: ByteStream::from_static(b"plain Artifact worker bytes"),
            buffered: Bytes::new(),
            offset: 0,
            stream_idle_timeout: Duration::from_secs(1),
        });
        let bytes = std::thread::spawn(move || {
            let mut reader = reader;
            let mut bytes = Vec::new();
            reader.read_to_end(&mut bytes).unwrap();
            bytes
        })
        .join()
        .expect("plain blocking reader thread must not require an entered Tokio context");
        assert_eq!(bytes, b"plain Artifact worker bytes");
    }

    #[test]
    fn production_s3_core_has_no_runtime_creation_background_task_or_business_owner() {
        for production in [include_str!("store.rs"), include_str!("startup.rs")]
            .map(|source| source.split("#[cfg(test)]").next().unwrap())
        {
            for forbidden in [
                "Runtime::new",
                "Builder::new_multi_thread",
                "spawn_blocking",
                "tokio::spawn",
                "Box<dyn",
                "cyder_domain",
                "Artifact",
                "RequestRecord",
                "manifest",
                "gzip",
                "sha256",
                "cyder_tools",
                "tracing::",
            ] {
                assert!(!production.contains(forbidden), "found {forbidden}");
            }
        }
    }
}
