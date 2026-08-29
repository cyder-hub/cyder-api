use std::{
    fmt,
    io::{self, Read, Write},
    os::fd::OwnedFd,
};

#[cfg(any(test, feature = "test-support"))]
use std::io::Cursor;

use bytes::Bytes;
use thiserror::Error;
use zeroize::Zeroizing;

use crate::{ObjectKey, StagingObjectKey};

const MARKER_NAME_MAX_BYTES: usize = 255;
const MARKER_CONTENT_MAX_BYTES: usize = 4_096;
const SCAN_LIMIT_MAX: usize = 4_096;

#[derive(Clone, PartialEq, Eq)]
pub struct NamespaceMarker {
    name: String,
    content: Bytes,
}

impl NamespaceMarker {
    pub fn try_new(name: impl Into<String>, content: Bytes) -> Result<Self, ContractError> {
        let name = name.into();
        if name.is_empty()
            || name.len() > MARKER_NAME_MAX_BYTES
            || !name.is_ascii()
            || matches!(name.as_str(), "." | "..")
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Err(ContractError::MarkerNameInvalid);
        }
        if content.is_empty() || content.len() > MARKER_CONTENT_MAX_BYTES {
            return Err(ContractError::MarkerContentInvalid);
        }
        Ok(Self { name, content })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn content(&self) -> &Bytes {
        &self.content
    }
}

impl fmt::Debug for NamespaceMarker {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("NamespaceMarker")
            .field("name", &"<redacted>")
            .field("content", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityTag(String);

impl EntityTag {
    pub fn try_new(value: impl Into<String>) -> Result<Self, ContractError> {
        let value = value.into();
        if value.is_empty()
            || value.len() > 256
            || !value.is_ascii()
            || value.bytes().any(|byte| byte.is_ascii_control())
        {
            return Err(ContractError::EntityTagInvalid);
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for EntityTag {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("EntityTag(<opaque>)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectWriteCondition {
    Unconditional,
    IfAbsent,
    IfMatch(EntityTag),
}

#[derive(Clone, PartialEq, Eq)]
pub struct ObjectWriteSpec {
    key: ObjectKey,
    staging_key: Option<StagingObjectKey>,
    condition: ObjectWriteCondition,
    expected_size_bytes: Option<u64>,
}

impl ObjectWriteSpec {
    pub fn new(key: ObjectKey, condition: ObjectWriteCondition) -> Self {
        Self {
            key,
            staging_key: None,
            condition,
            expected_size_bytes: None,
        }
    }

    pub fn with_staging_key(mut self, staging_key: StagingObjectKey) -> Self {
        self.staging_key = Some(staging_key);
        self
    }

    pub fn with_expected_size(mut self, expected_size_bytes: u64) -> Self {
        self.expected_size_bytes = Some(expected_size_bytes);
        self
    }

    pub fn key(&self) -> &ObjectKey {
        &self.key
    }

    pub fn staging_key(&self) -> Option<&StagingObjectKey> {
        self.staging_key.as_ref()
    }

    pub fn condition(&self) -> &ObjectWriteCondition {
        &self.condition
    }

    pub const fn expected_size_bytes(&self) -> Option<u64> {
        self.expected_size_bytes
    }
}

impl fmt::Debug for ObjectWriteSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ObjectWriteSpec")
            .field("key", &self.key)
            .field("staging_key", &self.staging_key)
            .field("condition", &self.condition)
            .field("expected_size_bytes", &self.expected_size_bytes)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectMetadata {
    pub size_bytes: u64,
    pub entity_tag: Option<EntityTag>,
    pub modified_at_unix_ms: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectWriteDisposition {
    Created,
    Replaced,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectWriteOutcome {
    pub metadata: ObjectMetadata,
    pub disposition: ObjectWriteDisposition,
}

enum ObjectReaderInner {
    Local(OwnedFd),
    #[cfg(any(test, feature = "test-support"))]
    Buffered(Cursor<Bytes>),
    S3(crate::s3::S3ObjectReader),
}

pub struct ObjectReader {
    inner: ObjectReaderInner,
}

impl ObjectReader {
    pub(crate) fn local(fd: OwnedFd) -> Self {
        Self {
            inner: ObjectReaderInner::Local(fd),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn from_bytes(bytes: Bytes) -> Self {
        Self {
            inner: ObjectReaderInner::Buffered(Cursor::new(bytes)),
        }
    }

    pub(crate) fn s3(reader: crate::s3::S3ObjectReader) -> Self {
        Self {
            inner: ObjectReaderInner::S3(reader),
        }
    }
}

impl Read for ObjectReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match &mut self.inner {
            ObjectReaderInner::Local(fd) => rustix::io::read(fd, buffer).map_err(errno_to_io_error),
            #[cfg(any(test, feature = "test-support"))]
            ObjectReaderInner::Buffered(reader) => reader.read(buffer),
            ObjectReaderInner::S3(reader) => reader.read_blocking(buffer),
        }
    }
}

impl fmt::Debug for ObjectReader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ObjectReader(<opaque>)")
    }
}

enum ObjectWriterInner {
    Local {
        spec: ObjectWriteSpec,
        fd: OwnedFd,
    },
    Buffered {
        spec: ObjectWriteSpec,
        bytes: Vec<u8>,
    },
}

pub struct ObjectWriter {
    inner: ObjectWriterInner,
}

impl ObjectWriter {
    pub(crate) fn local(spec: ObjectWriteSpec, fd: OwnedFd) -> Self {
        Self {
            inner: ObjectWriterInner::Local { spec, fd },
        }
    }

    pub(crate) fn into_local_parts(self) -> Option<(ObjectWriteSpec, OwnedFd)> {
        match self.inner {
            ObjectWriterInner::Local { spec, fd } => Some((spec, fd)),
            ObjectWriterInner::Buffered { .. } => None,
        }
    }

    pub(crate) fn buffered(spec: ObjectWriteSpec) -> Self {
        Self {
            inner: ObjectWriterInner::Buffered {
                spec,
                bytes: Vec::new(),
            },
        }
    }

    pub(crate) fn into_buffered_parts(self) -> Option<(ObjectWriteSpec, Bytes)> {
        match self.inner {
            ObjectWriterInner::Buffered { spec, bytes } => Some((spec, Bytes::from(bytes))),
            ObjectWriterInner::Local { .. } => None,
        }
    }
}

impl Write for ObjectWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match &mut self.inner {
            ObjectWriterInner::Local { fd, .. } => {
                rustix::io::write(fd, buffer).map_err(errno_to_io_error)
            }
            ObjectWriterInner::Buffered { bytes, .. } => {
                bytes.extend_from_slice(buffer);
                Ok(buffer.len())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl fmt::Debug for ObjectWriter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ObjectWriter(<opaque>)")
    }
}

fn errno_to_io_error(errno: rustix::io::Errno) -> io::Error {
    io::Error::from_raw_os_error(errno.raw_os_error())
}

#[derive(Clone, PartialEq, Eq)]
struct MultipartUploadId(Zeroizing<String>);

impl fmt::Debug for MultipartUploadId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("MultipartUploadId(<redacted>)")
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct MultipartUpload {
    spec: ObjectWriteSpec,
    id: MultipartUploadId,
}

impl MultipartUpload {
    pub(crate) fn new(spec: ObjectWriteSpec, id: String) -> Self {
        Self {
            spec,
            id: MultipartUploadId(Zeroizing::new(id)),
        }
    }

    pub(crate) fn observed(key: ObjectKey, id: String) -> Self {
        Self::new(
            ObjectWriteSpec::new(key, ObjectWriteCondition::Unconditional),
            id,
        )
    }

    pub fn key(&self) -> &ObjectKey {
        self.spec.key()
    }

    pub(crate) fn id(&self) -> &str {
        self.id.0.as_str()
    }

    pub(crate) fn spec(&self) -> &ObjectWriteSpec {
        &self.spec
    }
}

impl fmt::Debug for MultipartUpload {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MultipartUpload")
            .field("key", &self.key())
            .field("id", &self.id)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedPart {
    pub part_number: u16,
    pub size_bytes: u64,
    pub entity_tag: EntityTag,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedPart {
    pub part_number: u16,
    pub size_bytes: u64,
    pub entity_tag: EntityTag,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ScanCursor(Zeroizing<String>);

impl ScanCursor {
    pub(crate) fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    pub(crate) fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub(crate) fn s3_objects(value: String) -> Self {
        Self(Zeroizing::new(format!("s3-objects:{value}")))
    }

    pub(crate) fn s3_object_token(&self) -> Option<&str> {
        self.0
            .as_str()
            .strip_prefix("s3-objects:")
            .filter(|value| !value.is_empty())
    }

    pub(crate) fn s3_multipart(key_marker: Option<&str>, upload_id_marker: Option<&str>) -> Self {
        let key_marker = key_marker.unwrap_or_default();
        let upload_id_marker = upload_id_marker.unwrap_or_default();
        Self(Zeroizing::new(format!(
            "s3-multipart:{}:{key_marker}{upload_id_marker}",
            key_marker.len()
        )))
    }

    pub(crate) fn s3_multipart_tokens(&self) -> Option<(Option<String>, Option<String>)> {
        let encoded = self.0.as_str().strip_prefix("s3-multipart:")?;
        let (length, values) = encoded.split_once(':')?;
        let key_length = length.parse::<usize>().ok()?;
        if key_length > values.len() || !values.is_char_boundary(key_length) {
            return None;
        }
        let (key_marker, upload_id_marker) = values.split_at(key_length);
        if key_marker.is_empty() && upload_id_marker.is_empty() {
            return None;
        }
        Some((
            (!key_marker.is_empty()).then(|| key_marker.to_string()),
            (!upload_id_marker.is_empty()).then(|| upload_id_marker.to_string()),
        ))
    }
}

impl fmt::Debug for ScanCursor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ScanCursor(<opaque>)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanSpace {
    Objects,
    Staging,
    Multipart,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ScanRequest {
    space: ScanSpace,
    prefix: Option<String>,
    cursor: Option<ScanCursor>,
    limit: usize,
}

impl ScanRequest {
    pub fn try_new(
        space: ScanSpace,
        prefix: Option<String>,
        cursor: Option<ScanCursor>,
        limit: usize,
    ) -> Result<Self, ContractError> {
        if limit == 0 || limit > SCAN_LIMIT_MAX {
            return Err(ContractError::ScanLimitInvalid);
        }
        if prefix.as_ref().is_some_and(|value| {
            value.len() > 1_024
                || !value.is_ascii()
                || value.starts_with('/')
                || value.contains("//")
                || value
                    .split('/')
                    .any(|segment| matches!(segment, "." | ".."))
        }) {
            return Err(ContractError::ScanPrefixInvalid);
        }
        Ok(Self {
            space,
            prefix,
            cursor,
            limit,
        })
    }

    pub const fn space(&self) -> ScanSpace {
        self.space
    }

    pub fn prefix(&self) -> Option<&str> {
        self.prefix.as_deref()
    }

    pub fn cursor(&self) -> Option<&ScanCursor> {
        self.cursor.as_ref()
    }

    pub const fn limit(&self) -> usize {
        self.limit
    }
}

impl fmt::Debug for ScanRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ScanRequest")
            .field("space", &self.space)
            .field("prefix", &self.prefix.as_ref().map(|_| "<redacted>"))
            .field("cursor", &self.cursor)
            .field("limit", &self.limit)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanEntryKind {
    Object,
    Staging,
    Multipart,
    Unknown,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ScanEntry {
    kind: ScanEntryKind,
    object_key: Option<ObjectKey>,
    staging_key: Option<StagingObjectKey>,
    multipart_upload: Option<MultipartUpload>,
    modified_at_unix_ms: Option<i64>,
}

impl ScanEntry {
    pub(crate) fn object(key: ObjectKey, modified_at_unix_ms: Option<i64>) -> Self {
        Self {
            kind: ScanEntryKind::Object,
            object_key: Some(key),
            staging_key: None,
            multipart_upload: None,
            modified_at_unix_ms,
        }
    }

    pub(crate) fn staging(key: StagingObjectKey, modified_at_unix_ms: Option<i64>) -> Self {
        Self {
            kind: ScanEntryKind::Staging,
            object_key: None,
            staging_key: Some(key),
            multipart_upload: None,
            modified_at_unix_ms,
        }
    }

    pub(crate) fn multipart(upload: MultipartUpload, initiated_at_unix_ms: Option<i64>) -> Self {
        Self {
            kind: ScanEntryKind::Multipart,
            object_key: None,
            staging_key: None,
            multipart_upload: Some(upload),
            modified_at_unix_ms: initiated_at_unix_ms,
        }
    }

    pub(crate) const fn unknown(modified_at_unix_ms: Option<i64>) -> Self {
        Self {
            kind: ScanEntryKind::Unknown,
            object_key: None,
            staging_key: None,
            multipart_upload: None,
            modified_at_unix_ms,
        }
    }

    pub const fn kind(&self) -> ScanEntryKind {
        self.kind
    }

    pub fn object_key(&self) -> Option<&ObjectKey> {
        self.object_key.as_ref()
    }

    pub fn staging_key(&self) -> Option<&StagingObjectKey> {
        self.staging_key.as_ref()
    }

    /// Returns the opaque upload handle for a multipart scan entry.
    ///
    /// The handle is intentionally distinct from a local staging key and can
    /// only be consumed by [`crate::ObjectStore::abort_multipart_blocking`].
    pub fn multipart_upload(&self) -> Option<&MultipartUpload> {
        self.multipart_upload.as_ref()
    }

    pub const fn modified_at_unix_ms(&self) -> Option<i64> {
        self.modified_at_unix_ms
    }
}

impl fmt::Debug for ScanEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ScanEntry")
            .field("kind", &self.kind)
            .field("object_key", &self.object_key)
            .field("staging_key", &self.staging_key)
            .field("multipart_upload", &self.multipart_upload)
            .field("modified_at_unix_ms", &self.modified_at_unix_ms)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanPage {
    pub entries: Vec<ScanEntry>,
    pub next_cursor: Option<ScanCursor>,
    pub examined: usize,
    pub unknown: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectCapacity {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreHealthStatus {
    Ready,
    Degraded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthCheckKind {
    Namespace,
    Connectivity,
    Versioning,
    ObjectLock,
    Lifecycle,
    OrdinaryIo,
    Multipart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthCheckStatus {
    Passed,
    Degraded,
    NotApplicable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealthCheck {
    pub kind: HealthCheckKind,
    pub status: HealthCheckStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreHealth {
    pub status: StoreHealthStatus,
    pub checks: Vec<HealthCheck>,
    pub marker_created: bool,
    pub observed_objects: u64,
    pub managed_objects: u64,
    pub reserved_objects: u64,
    pub unknown_objects: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ContractError {
    #[error("namespace marker name is invalid")]
    MarkerNameInvalid,
    #[error("namespace marker content is invalid")]
    MarkerContentInvalid,
    #[error("entity tag is invalid")]
    EntityTagInvalid,
    #[error("scan prefix is invalid")]
    ScanPrefixInvalid,
    #[error("scan limit is invalid")]
    ScanLimitInvalid,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_and_scan_debug_are_redacted() {
        let marker =
            NamespaceMarker::try_new("private-marker", Bytes::from_static(b"private-bytes"))
                .unwrap();
        let request = ScanRequest::try_new(
            ScanSpace::Objects,
            Some("private/prefix".to_string()),
            Some(ScanCursor::new("private-cursor".to_string())),
            10,
        )
        .unwrap();
        let output = format!("{marker:?} {request:?}");
        for forbidden in [
            "private-marker",
            "private-bytes",
            "private/prefix",
            "private-cursor",
        ] {
            assert!(!output.contains(forbidden));
        }
    }

    #[test]
    fn multipart_cursor_and_entry_keep_upload_identity_separate_from_staging() {
        let cursor = ScanCursor::s3_multipart(Some("private-key-marker"), Some("private-upload"));
        assert_eq!(
            cursor.s3_multipart_tokens(),
            Some((
                Some("private-key-marker".to_string()),
                Some("private-upload".to_string())
            ))
        );
        assert_eq!(format!("{cursor:?}"), "ScanCursor(<opaque>)");

        let upload = MultipartUpload::observed(
            ObjectKey::parse("objects/v1/value.bin").unwrap(),
            "private-upload".to_string(),
        );
        let entry = ScanEntry::multipart(upload, Some(42));
        assert_eq!(entry.kind(), ScanEntryKind::Multipart);
        assert!(entry.object_key().is_none());
        assert!(entry.staging_key().is_none());
        assert_eq!(
            entry.multipart_upload().unwrap().key().as_str(),
            "objects/v1/value.bin"
        );
        assert!(!format!("{entry:?}").contains("private-upload"));
    }
}
