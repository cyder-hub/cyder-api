//! Deterministic in-memory transport for tests.
//!
//! This module is absent from normal production builds. Enable the non-default
//! `test-support` feature only from test/dev dependency edges.

mod fixed_minio;

pub use fixed_minio::FixedMinioFixture;

use std::{
    collections::{BTreeMap, VecDeque},
    io::Write,
    sync::{Arc, Mutex, MutexGuard},
};

use bytes::Bytes;

use crate::{
    BackendKind, CompletedPart, EntityTag, HealthCheck, HealthCheckKind, HealthCheckStatus,
    MultipartUpload, NamespaceMarker, ObjectCapacity, ObjectKey, ObjectMetadata, ObjectReader,
    ObjectStoreError, ObjectStoreErrorKind, ObjectStoreOperation, ObjectWriteCondition,
    ObjectWriteDisposition, ObjectWriteOutcome, ObjectWriteSpec, ObjectWriter, ScanCursor,
    ScanEntry, ScanPage, ScanRequest, ScanSpace, StagingObjectKey, StoreHealth, StoreHealthStatus,
    UploadedPart,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptedFault {
    pub operation: ObjectStoreOperation,
    pub kind: ObjectStoreErrorKind,
    pub repeat: usize,
}

#[derive(Clone, Default)]
pub struct FaultScript {
    steps: Arc<Mutex<VecDeque<ScriptedFault>>>,
}

impl FaultScript {
    pub fn new(steps: impl IntoIterator<Item = ScriptedFault>) -> Self {
        Self {
            steps: Arc::new(Mutex::new(steps.into_iter().collect())),
        }
    }

    pub fn push(&self, step: ScriptedFault) {
        self.steps.lock().unwrap().push_back(step);
    }

    pub fn remaining(&self) -> usize {
        self.steps
            .lock()
            .unwrap()
            .iter()
            .map(|step| step.repeat)
            .sum()
    }

    fn maybe_fail(&self, operation: ObjectStoreOperation) -> Result<(), ObjectStoreError> {
        let mut steps = self.steps.lock().unwrap();
        let Some(step) = steps.front_mut() else {
            return Ok(());
        };
        if step.operation != operation {
            return Ok(());
        }
        let kind = step.kind;
        if step.repeat <= 1 {
            steps.pop_front();
        } else {
            step.repeat -= 1;
        }
        Err(ObjectStoreError::new(BackendKind::S3, operation, kind))
    }
}

impl std::fmt::Debug for FaultScript {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FaultScript")
            .field("remaining", &self.remaining())
            .finish()
    }
}

#[derive(Clone)]
pub struct InMemoryObjectStore {
    state: Arc<Mutex<State>>,
    faults: FaultScript,
    capacity: Option<ObjectCapacity>,
}

#[derive(Default)]
struct State {
    objects: BTreeMap<ObjectKey, StoredObject>,
    staging: BTreeMap<StagingObjectKey, StoredObject>,
    unknown: Vec<Option<i64>>,
    uploads: BTreeMap<String, PendingUpload>,
    sequence: u64,
}

#[derive(Clone)]
struct StoredObject {
    bytes: Bytes,
    metadata: ObjectMetadata,
}

struct PendingUpload {
    spec: ObjectWriteSpec,
    parts: BTreeMap<u16, StoredPart>,
    initiated_at_unix_ms: i64,
}

struct StoredPart {
    bytes: Bytes,
    entity_tag: EntityTag,
}

impl Default for InMemoryObjectStore {
    fn default() -> Self {
        Self::new(FaultScript::default())
    }
}

impl InMemoryObjectStore {
    pub fn new(faults: FaultScript) -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            faults,
            capacity: None,
        }
    }

    pub fn with_capacity(mut self, capacity: ObjectCapacity) -> Self {
        self.capacity = Some(capacity);
        self
    }

    pub async fn startup(
        &self,
        _marker: &NamespaceMarker,
    ) -> Result<StoreHealth, ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::Startup)?;
        let state = self.state();
        let observed_objects = state.objects.len().saturating_add(state.unknown.len()) as u64;
        Ok(StoreHealth {
            status: if state.unknown.is_empty() {
                StoreHealthStatus::Ready
            } else {
                StoreHealthStatus::Degraded
            },
            checks: vec![
                HealthCheck {
                    kind: HealthCheckKind::Namespace,
                    status: HealthCheckStatus::Passed,
                },
                HealthCheck {
                    kind: HealthCheckKind::OrdinaryIo,
                    status: HealthCheckStatus::Passed,
                },
                HealthCheck {
                    kind: HealthCheckKind::Multipart,
                    status: HealthCheckStatus::Passed,
                },
            ],
            marker_created: state.sequence == 0,
            observed_objects,
            managed_objects: state.objects.len() as u64,
            reserved_objects: state.staging.len() as u64 + state.uploads.len() as u64,
            unknown_objects: state.unknown.len() as u64,
        })
    }

    pub fn capacity_blocking(&self) -> Result<Option<ObjectCapacity>, ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::Capacity)?;
        Ok(self.capacity)
    }

    pub fn head_blocking(&self, key: &ObjectKey) -> Result<ObjectMetadata, ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::Head)?;
        self.state()
            .objects
            .get(key)
            .map(|stored| stored.metadata.clone())
            .ok_or_else(|| not_found(ObjectStoreOperation::Head))
    }

    pub fn open_reader_blocking(&self, key: &ObjectKey) -> Result<ObjectReader, ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::OpenRead)?;
        self.state()
            .objects
            .get(key)
            .map(|stored| ObjectReader::from_bytes(stored.bytes.clone()))
            .ok_or_else(|| not_found(ObjectStoreOperation::OpenRead))
    }

    pub fn begin_write_blocking(
        &self,
        spec: ObjectWriteSpec,
    ) -> Result<ObjectWriter, ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::BeginWrite)?;
        if let Some(staging_key) = spec.staging_key() {
            let mut state = self.state();
            if state.staging.contains_key(staging_key) {
                return Err(ObjectStoreError::new(
                    BackendKind::S3,
                    ObjectStoreOperation::BeginWrite,
                    ObjectStoreErrorKind::AlreadyExists,
                ));
            }
            state.sequence = state.sequence.saturating_add(1);
            let sequence = state.sequence;
            state.staging.insert(
                staging_key.clone(),
                StoredObject {
                    bytes: Bytes::new(),
                    metadata: metadata(sequence, 0),
                },
            );
        }
        Ok(ObjectWriter::buffered(spec))
    }

    pub fn append_write_blocking(
        &self,
        writer: &mut ObjectWriter,
        bytes: &[u8],
    ) -> Result<(), ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::AppendWrite)?;
        writer.write_all(bytes).map_err(|_| {
            ObjectStoreError::new(
                BackendKind::S3,
                ObjectStoreOperation::AppendWrite,
                ObjectStoreErrorKind::Transport,
            )
        })
    }

    pub fn finish_write_blocking(
        &self,
        writer: ObjectWriter,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::FinishWrite)?;
        let (spec, bytes) = writer
            .into_buffered_parts()
            .ok_or_else(|| invalid(ObjectStoreOperation::FinishWrite))?;
        self.commit(spec, bytes, ObjectStoreOperation::FinishWrite)
    }

    pub fn abort_write_blocking(&self, writer: ObjectWriter) -> Result<(), ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::AbortWrite)?;
        let (spec, _) = writer
            .into_buffered_parts()
            .ok_or_else(|| invalid(ObjectStoreOperation::AbortWrite))?;
        if let Some(staging_key) = spec.staging_key() {
            self.state().staging.remove(staging_key);
        }
        Ok(())
    }

    pub fn delete_blocking(&self, key: &ObjectKey) -> Result<(), ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::Delete)?;
        self.state()
            .objects
            .remove(key)
            .map(|_| ())
            .ok_or_else(|| not_found(ObjectStoreOperation::Delete))
    }

    pub fn delete_staging_blocking(&self, key: &StagingObjectKey) -> Result<(), ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::Delete)?;
        self.state()
            .staging
            .remove(key)
            .map(|_| ())
            .ok_or_else(|| not_found(ObjectStoreOperation::Delete))
    }

    pub fn scan_blocking(&self, request: ScanRequest) -> Result<ScanPage, ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::Scan)?;
        let state = self.state();
        let mut entries: Vec<ScanEntry> = match request.space() {
            ScanSpace::Objects => state
                .objects
                .iter()
                .filter(|(key, _)| matches_prefix(key.as_str(), request.prefix()))
                .map(|(key, stored)| {
                    ScanEntry::object(key.clone(), stored.metadata.modified_at_unix_ms)
                })
                .collect(),
            ScanSpace::Staging => state
                .staging
                .iter()
                .filter(|(key, _)| matches_prefix(key.as_str(), request.prefix()))
                .map(|(key, stored)| {
                    ScanEntry::staging(key.clone(), stored.metadata.modified_at_unix_ms)
                })
                .collect(),
            ScanSpace::Multipart => state
                .uploads
                .iter()
                .filter(|(_, pending)| {
                    matches_prefix(pending.spec.key().as_str(), request.prefix())
                })
                .map(|(upload_id, pending)| {
                    ScanEntry::multipart(
                        MultipartUpload::observed(pending.spec.key().clone(), upload_id.clone()),
                        Some(pending.initiated_at_unix_ms),
                    )
                })
                .collect(),
        };
        if request.space() == ScanSpace::Objects && request.prefix().is_none() {
            entries.extend(state.unknown.iter().copied().map(ScanEntry::unknown));
        }
        let start = request
            .cursor()
            .map(|cursor| cursor.as_str().parse::<usize>())
            .transpose()
            .map_err(|_| invalid(ObjectStoreOperation::Scan))?
            .unwrap_or(0);
        if start > entries.len() {
            return Err(invalid(ObjectStoreOperation::Scan));
        }
        let end = start.saturating_add(request.limit()).min(entries.len());
        let page_entries = entries[start..end].to_vec();
        let unknown = page_entries
            .iter()
            .filter(|entry| entry.kind() == crate::ScanEntryKind::Unknown)
            .count();
        Ok(ScanPage {
            entries: page_entries,
            next_cursor: (end < entries.len()).then(|| ScanCursor::new(end.to_string())),
            examined: end.saturating_sub(start),
            unknown,
        })
    }

    pub fn create_multipart_blocking(
        &self,
        spec: ObjectWriteSpec,
    ) -> Result<MultipartUpload, ObjectStoreError> {
        self.faults
            .maybe_fail(ObjectStoreOperation::CreateMultipart)?;
        let mut state = self.state();
        state.sequence = state.sequence.saturating_add(1);
        let id = format!("test-upload-{:016x}", state.sequence);
        let initiated_at_unix_ms = i64::try_from(state.sequence).unwrap_or(i64::MAX);
        state.uploads.insert(
            id.clone(),
            PendingUpload {
                spec: spec.clone(),
                parts: BTreeMap::new(),
                initiated_at_unix_ms,
            },
        );
        Ok(MultipartUpload::new(spec, id))
    }

    pub fn upload_part_blocking(
        &self,
        upload: &MultipartUpload,
        part_number: u16,
        bytes: Bytes,
    ) -> Result<UploadedPart, ObjectStoreError> {
        self.faults.maybe_fail(ObjectStoreOperation::UploadPart)?;
        if !(1..=10_000).contains(&part_number) {
            return Err(invalid(ObjectStoreOperation::UploadPart));
        }
        let mut state = self.state();
        state.sequence = state.sequence.saturating_add(1);
        let entity_tag = test_entity_tag(state.sequence);
        let pending = state
            .uploads
            .get_mut(upload.id())
            .filter(|pending| pending.spec.key() == upload.key())
            .ok_or_else(|| not_found(ObjectStoreOperation::UploadPart))?;
        pending.parts.insert(
            part_number,
            StoredPart {
                bytes: bytes.clone(),
                entity_tag: entity_tag.clone(),
            },
        );
        Ok(UploadedPart {
            part_number,
            size_bytes: bytes.len() as u64,
            entity_tag,
        })
    }

    pub fn complete_multipart_blocking(
        &self,
        upload: &MultipartUpload,
        parts: Vec<CompletedPart>,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        self.faults
            .maybe_fail(ObjectStoreOperation::CompleteMultipart)?;
        let (spec, bytes) = {
            let state = self.state();
            let pending = state
                .uploads
                .get(upload.id())
                .ok_or_else(|| not_found(ObjectStoreOperation::CompleteMultipart))?;
            if parts.is_empty() || parts.len() != pending.parts.len() {
                return Err(invalid(ObjectStoreOperation::CompleteMultipart));
            }
            let mut bytes = Vec::new();
            let mut previous = 0;
            for completed in parts {
                if completed.part_number <= previous {
                    return Err(invalid(ObjectStoreOperation::CompleteMultipart));
                }
                previous = completed.part_number;
                let part = pending
                    .parts
                    .get(&completed.part_number)
                    .filter(|part| {
                        part.entity_tag == completed.entity_tag
                            && part.bytes.len() as u64 == completed.size_bytes
                    })
                    .ok_or_else(|| invalid(ObjectStoreOperation::CompleteMultipart))?;
                bytes.extend_from_slice(&part.bytes);
            }
            (pending.spec.clone(), Bytes::from(bytes))
        };
        let outcome = self.commit(spec, bytes, ObjectStoreOperation::CompleteMultipart)?;
        self.state().uploads.remove(upload.id());
        Ok(outcome)
    }

    pub fn abort_multipart_blocking(
        &self,
        upload: MultipartUpload,
    ) -> Result<(), ObjectStoreError> {
        self.faults
            .maybe_fail(ObjectStoreOperation::AbortMultipart)?;
        self.state()
            .uploads
            .remove(upload.id())
            .map(|_| ())
            .ok_or_else(|| not_found(ObjectStoreOperation::AbortMultipart))
    }

    pub fn seed_staging(&self, key: StagingObjectKey, bytes: Bytes) {
        let mut state = self.state();
        state.sequence = state.sequence.saturating_add(1);
        let sequence = state.sequence;
        state.staging.insert(
            key,
            StoredObject {
                metadata: metadata(sequence, bytes.len()),
                bytes,
            },
        );
    }

    pub fn seed_unknown(&self, modified_at_unix_ms: Option<i64>) {
        self.state().unknown.push(modified_at_unix_ms);
    }

    fn commit(
        &self,
        spec: ObjectWriteSpec,
        bytes: Bytes,
        operation: ObjectStoreOperation,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        if spec
            .expected_size_bytes()
            .is_some_and(|expected| expected != bytes.len() as u64)
        {
            return Err(invalid(operation));
        }
        let mut state = self.state();
        let existing = state.objects.get(spec.key());
        match spec.condition() {
            ObjectWriteCondition::Unconditional => {}
            ObjectWriteCondition::IfAbsent if existing.is_some() => {
                return Err(ObjectStoreError::new(
                    BackendKind::S3,
                    operation,
                    ObjectStoreErrorKind::AlreadyExists,
                ));
            }
            ObjectWriteCondition::IfMatch(expected)
                if existing.and_then(|stored| stored.metadata.entity_tag.as_ref())
                    != Some(expected) =>
            {
                return Err(ObjectStoreError::new(
                    BackendKind::S3,
                    operation,
                    ObjectStoreErrorKind::PreconditionFailed,
                ));
            }
            ObjectWriteCondition::IfAbsent | ObjectWriteCondition::IfMatch(_) => {}
        }
        let disposition = if existing.is_some() {
            ObjectWriteDisposition::Replaced
        } else {
            ObjectWriteDisposition::Created
        };
        state.sequence = state.sequence.saturating_add(1);
        let metadata = metadata(state.sequence, bytes.len());
        state.objects.insert(
            spec.key().clone(),
            StoredObject {
                bytes,
                metadata: metadata.clone(),
            },
        );
        if let Some(staging_key) = spec.staging_key() {
            state.staging.remove(staging_key);
        }
        Ok(ObjectWriteOutcome {
            metadata,
            disposition,
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

impl std::fmt::Debug for InMemoryObjectStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("InMemoryObjectStore")
    }
}

fn metadata(sequence: u64, size: usize) -> ObjectMetadata {
    ObjectMetadata {
        size_bytes: size as u64,
        entity_tag: Some(test_entity_tag(sequence)),
        modified_at_unix_ms: Some(i64::try_from(sequence).unwrap_or(i64::MAX)),
    }
}

fn test_entity_tag(sequence: u64) -> EntityTag {
    EntityTag::try_new(format!("test-etag-{sequence:016x}")).unwrap()
}

fn matches_prefix(value: &str, prefix: Option<&str>) -> bool {
    prefix.is_none_or(|prefix| value.starts_with(prefix))
}

fn invalid(operation: ObjectStoreOperation) -> ObjectStoreError {
    ObjectStoreError::new(
        BackendKind::S3,
        operation,
        ObjectStoreErrorKind::InvalidInput,
    )
}

fn not_found(operation: ObjectStoreOperation) -> ObjectStoreError {
    ObjectStoreError::new(BackendKind::S3, operation, ObjectStoreErrorKind::NotFound)
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn key(value: &str) -> ObjectKey {
        ObjectKey::parse(value).unwrap()
    }

    #[test]
    fn finite_bytes_and_conditional_writes_are_deterministic() {
        let store = InMemoryObjectStore::default();
        let spec = ObjectWriteSpec::new(key("objects/a"), ObjectWriteCondition::IfAbsent)
            .with_expected_size(6);
        let mut writer = store.begin_write_blocking(spec.clone()).unwrap();
        store.append_write_blocking(&mut writer, b"abc").unwrap();
        store.append_write_blocking(&mut writer, b"def").unwrap();
        let outcome = store.finish_write_blocking(writer).unwrap();
        assert_eq!(outcome.disposition, ObjectWriteDisposition::Created);
        assert_eq!(outcome.metadata.size_bytes, 6);

        let mut reader = store.open_reader_blocking(spec.key()).unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"abcdef");

        let writer = store.begin_write_blocking(spec).unwrap();
        let mut writer = writer;
        store.append_write_blocking(&mut writer, b"abcdef").unwrap();
        assert_eq!(
            store.finish_write_blocking(writer).unwrap_err().kind(),
            ObjectStoreErrorKind::AlreadyExists
        );
    }

    #[test]
    fn multipart_orders_parts_and_validates_completion_tags() {
        let store = InMemoryObjectStore::default();
        let spec = ObjectWriteSpec::new(key("objects/multipart"), ObjectWriteCondition::IfAbsent);
        let upload = store.create_multipart_blocking(spec).unwrap();
        let first = store
            .upload_part_blocking(&upload, 1, Bytes::from_static(b"first"))
            .unwrap();
        let second = store
            .upload_part_blocking(&upload, 2, Bytes::from_static(b"second"))
            .unwrap();
        store
            .complete_multipart_blocking(
                &upload,
                vec![
                    CompletedPart {
                        part_number: first.part_number,
                        size_bytes: first.size_bytes,
                        entity_tag: first.entity_tag,
                    },
                    CompletedPart {
                        part_number: second.part_number,
                        size_bytes: second.size_bytes,
                        entity_tag: second.entity_tag,
                    },
                ],
            )
            .unwrap();

        let mut reader = store
            .open_reader_blocking(&key("objects/multipart"))
            .unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"firstsecond");
    }

    #[test]
    fn multipart_timeout_can_be_aborted_without_publishing_bytes() {
        let faults = FaultScript::new([ScriptedFault {
            operation: ObjectStoreOperation::UploadPart,
            kind: ObjectStoreErrorKind::Timeout,
            repeat: 1,
        }]);
        let store = InMemoryObjectStore::new(faults.clone());
        let key = key("objects/aborted-multipart");
        let upload = store
            .create_multipart_blocking(ObjectWriteSpec::new(
                key.clone(),
                ObjectWriteCondition::IfAbsent,
            ))
            .unwrap();
        assert_eq!(
            store
                .upload_part_blocking(&upload, 1, Bytes::from_static(b"never-published"))
                .unwrap_err()
                .kind(),
            ObjectStoreErrorKind::Timeout
        );
        store.abort_multipart_blocking(upload).unwrap();
        assert_eq!(
            store.head_blocking(&key).unwrap_err().kind(),
            ObjectStoreErrorKind::NotFound
        );
        assert_eq!(faults.remaining(), 0);
    }

    #[test]
    fn multipart_scan_returns_an_opaque_upload_handle_not_a_staging_key() {
        let store = InMemoryObjectStore::default();
        let upload = store
            .create_multipart_blocking(ObjectWriteSpec::new(
                key("objects/v1/pending.bin"),
                ObjectWriteCondition::IfAbsent,
            ))
            .unwrap();
        let page = store
            .scan_blocking(
                ScanRequest::try_new(
                    ScanSpace::Multipart,
                    Some("objects/v1/".to_string()),
                    None,
                    10,
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(page.examined, 1);
        assert_eq!(page.unknown, 0);
        assert_eq!(page.entries[0].kind(), crate::ScanEntryKind::Multipart);
        assert!(page.entries[0].staging_key().is_none());
        let observed = page.entries[0].multipart_upload().unwrap().clone();
        assert_eq!(observed.key(), upload.key());
        store.abort_multipart_blocking(observed).unwrap();
        assert_eq!(
            store.abort_multipart_blocking(upload).unwrap_err().kind(),
            ObjectStoreErrorKind::NotFound
        );
    }

    #[test]
    fn scans_are_sorted_paginated_and_distinguish_spaces_and_unknown_entries() {
        let store = InMemoryObjectStore::default();
        for name in ["objects/c", "objects/a", "objects/b"] {
            let mut writer = store
                .begin_write_blocking(ObjectWriteSpec::new(
                    key(name),
                    ObjectWriteCondition::Unconditional,
                ))
                .unwrap();
            store
                .append_write_blocking(&mut writer, name.as_bytes())
                .unwrap();
            store.finish_write_blocking(writer).unwrap();
        }
        store.seed_unknown(Some(100));
        store.seed_staging(
            StagingObjectKey::parse("staging/a").unwrap(),
            Bytes::from_static(b"pending"),
        );

        let first = store
            .scan_blocking(ScanRequest::try_new(ScanSpace::Objects, None, None, 2).unwrap())
            .unwrap();
        assert_eq!(first.entries.len(), 2);
        assert!(first.next_cursor.is_some());
        let second = store
            .scan_blocking(
                ScanRequest::try_new(ScanSpace::Objects, None, first.next_cursor, 2).unwrap(),
            )
            .unwrap();
        assert_eq!(second.entries.len(), 2);
        assert_eq!(second.unknown, 1);

        let staging = store
            .scan_blocking(ScanRequest::try_new(ScanSpace::Staging, None, None, 10).unwrap())
            .unwrap();
        assert_eq!(staging.entries.len(), 1);
        assert_eq!(staging.entries[0].kind(), crate::ScanEntryKind::Staging);
    }

    #[test]
    fn scripted_faults_are_consumed_in_order_and_repeat_exactly() {
        let faults = FaultScript::new([ScriptedFault {
            operation: ObjectStoreOperation::Head,
            kind: ObjectStoreErrorKind::Timeout,
            repeat: 2,
        }]);
        let store = InMemoryObjectStore::new(faults.clone());
        for _ in 0..2 {
            assert_eq!(
                store
                    .head_blocking(&key("objects/missing"))
                    .unwrap_err()
                    .kind(),
                ObjectStoreErrorKind::Timeout
            );
        }
        assert_eq!(faults.remaining(), 0);
        assert_eq!(
            store
                .head_blocking(&key("objects/missing"))
                .unwrap_err()
                .kind(),
            ObjectStoreErrorKind::NotFound
        );
    }
}
