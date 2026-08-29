use std::sync::Mutex;

use crate::{
    BackendKind, HealthCheck, HealthCheckKind, HealthCheckStatus, LocalStore, LocalStoreOptions,
    NamespaceMarker, ObjectCapacity, ObjectKey, ObjectMetadata, ObjectReader, ObjectStoreError,
    ObjectStoreOperation, ObjectWriteDisposition, ObjectWriteOutcome, ObjectWriteSpec,
    ObjectWriter, ScanPage, ScanRequest, StagingObjectKey, StoreHealth, StoreHealthStatus,
};

use super::{
    root::{LocalFailure, LocalRoot},
    scan::LocalScanRegistry,
};

pub(crate) struct LocalStoreBackend {
    options: LocalStoreOptions,
    state: Mutex<Option<(LocalRoot, StoreHealth)>>,
    scans: Mutex<LocalScanRegistry>,
}

impl LocalStoreBackend {
    pub(crate) fn new(options: LocalStoreOptions) -> Self {
        Self {
            options,
            state: Mutex::new(None),
            scans: Mutex::new(LocalScanRegistry::new()),
        }
    }

    fn root(&self) -> Result<LocalRoot, LocalFailure> {
        self.state
            .lock()
            .map_err(|_| LocalFailure::Io)?
            .as_ref()
            .map(|(root, _)| root.clone())
            .ok_or(LocalFailure::UnsupportedPlatform)
    }
}

impl LocalStore {
    pub(crate) fn startup_blocking(
        &self,
        marker: &NamespaceMarker,
    ) -> Result<StoreHealth, ObjectStoreError> {
        let mut state = self
            .inner
            .state
            .lock()
            .map_err(|_| mapped(ObjectStoreOperation::Startup, LocalFailure::Io))?;
        if let Some((_, health)) = state.as_ref() {
            return Ok(health.clone());
        }
        let (root, marker_created) = LocalRoot::bootstrap(self.inner.options.root(), marker)
            .map_err(|error| mapped(ObjectStoreOperation::Startup, error))?;
        let unknown = u64::try_from(root.unknown_root_entries()).unwrap_or(u64::MAX);
        let namespace_status = if unknown == 0 {
            HealthCheckStatus::Passed
        } else {
            HealthCheckStatus::Degraded
        };
        let health = StoreHealth {
            status: if unknown == 0 {
                StoreHealthStatus::Ready
            } else {
                StoreHealthStatus::Degraded
            },
            checks: vec![
                HealthCheck {
                    kind: HealthCheckKind::Namespace,
                    status: namespace_status,
                },
                HealthCheck {
                    kind: HealthCheckKind::Connectivity,
                    status: HealthCheckStatus::NotApplicable,
                },
                HealthCheck {
                    kind: HealthCheckKind::Versioning,
                    status: HealthCheckStatus::NotApplicable,
                },
                HealthCheck {
                    kind: HealthCheckKind::ObjectLock,
                    status: HealthCheckStatus::NotApplicable,
                },
                HealthCheck {
                    kind: HealthCheckKind::Lifecycle,
                    status: HealthCheckStatus::NotApplicable,
                },
                HealthCheck {
                    kind: HealthCheckKind::OrdinaryIo,
                    status: HealthCheckStatus::Passed,
                },
                HealthCheck {
                    kind: HealthCheckKind::Multipart,
                    status: HealthCheckStatus::NotApplicable,
                },
            ],
            marker_created,
            observed_objects: unknown,
            managed_objects: 0,
            reserved_objects: 3,
            unknown_objects: unknown,
        };
        *state = Some((root, health.clone()));
        Ok(health)
    }

    pub(crate) fn capacity_blocking(&self) -> Result<Option<ObjectCapacity>, ObjectStoreError> {
        self.inner
            .root()
            .and_then(|root| root.capacity())
            .map(Some)
            .map_err(|error| mapped(ObjectStoreOperation::Capacity, error))
    }

    pub(crate) fn head_blocking(
        &self,
        key: &ObjectKey,
    ) -> Result<ObjectMetadata, ObjectStoreError> {
        self.inner
            .root()
            .and_then(|root| root.head_object(key))
            .map_err(|error| mapped(ObjectStoreOperation::Head, error))
    }

    pub(crate) fn open_reader_blocking(
        &self,
        key: &ObjectKey,
    ) -> Result<ObjectReader, ObjectStoreError> {
        self.inner
            .root()
            .and_then(|root| root.open_object(key))
            .map(ObjectReader::local)
            .map_err(|error| mapped(ObjectStoreOperation::OpenRead, error))
    }

    pub(crate) fn begin_write_blocking(
        &self,
        spec: ObjectWriteSpec,
    ) -> Result<ObjectWriter, ObjectStoreError> {
        self.inner
            .root()
            .and_then(|root| root.create_staging(&spec))
            .map(|fd| ObjectWriter::local(spec, fd))
            .map_err(|error| mapped(ObjectStoreOperation::BeginWrite, error))
    }

    pub(crate) fn finish_write_blocking(
        &self,
        writer: ObjectWriter,
    ) -> Result<ObjectWriteOutcome, ObjectStoreError> {
        let (spec, fd) = writer.into_local_parts().ok_or_else(|| {
            mapped(
                ObjectStoreOperation::FinishWrite,
                LocalFailure::InvalidInput,
            )
        })?;
        self.inner
            .root()
            .and_then(|root| root.finish_write(&spec, fd))
            .map(|metadata| ObjectWriteOutcome {
                metadata,
                disposition: ObjectWriteDisposition::Created,
            })
            .map_err(|error| mapped(ObjectStoreOperation::FinishWrite, error))
    }

    pub(crate) fn abort_write_blocking(
        &self,
        writer: ObjectWriter,
    ) -> Result<(), ObjectStoreError> {
        let (spec, fd) = writer
            .into_local_parts()
            .ok_or_else(|| mapped(ObjectStoreOperation::AbortWrite, LocalFailure::InvalidInput))?;
        drop(fd);
        let staging_key = spec
            .staging_key()
            .ok_or_else(|| mapped(ObjectStoreOperation::AbortWrite, LocalFailure::InvalidInput))?;
        self.inner
            .root()
            .and_then(|root| root.remove_staging(staging_key))
            .map_err(|error| mapped(ObjectStoreOperation::AbortWrite, error))
    }

    pub(crate) fn delete_blocking(&self, key: &ObjectKey) -> Result<(), ObjectStoreError> {
        self.inner
            .root()
            .and_then(|root| root.remove_object(key))
            .map_err(|error| mapped(ObjectStoreOperation::Delete, error))
    }

    pub(crate) fn delete_staging_blocking(
        &self,
        key: &StagingObjectKey,
    ) -> Result<(), ObjectStoreError> {
        self.inner
            .root()
            .and_then(|root| root.remove_staging(key))
            .map_err(|error| mapped(ObjectStoreOperation::Delete, error))
    }

    pub(crate) fn scan_blocking(&self, request: ScanRequest) -> Result<ScanPage, ObjectStoreError> {
        if request.space() == crate::ScanSpace::Multipart {
            return Err(mapped(
                ObjectStoreOperation::Scan,
                LocalFailure::UnsupportedPlatform,
            ));
        }
        let root = self
            .inner
            .root()
            .map_err(|error| mapped(ObjectStoreOperation::Scan, error))?;
        self.inner
            .scans
            .lock()
            .map_err(|_| mapped(ObjectStoreOperation::Scan, LocalFailure::Io))?
            .scan(&root, request)
            .map_err(|error| mapped(ObjectStoreOperation::Scan, error))
    }
}

fn mapped(operation: ObjectStoreOperation, error: LocalFailure) -> ObjectStoreError {
    ObjectStoreError::new(BackendKind::Local, operation, error.object_store_kind())
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        future::Future,
        io::{Read, Write},
        os::unix::fs::{PermissionsExt, symlink},
        path::{Path, PathBuf},
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Waker},
    };

    use bytes::Bytes;

    use crate::{
        LocalStoreOptionsInput, ObjectStore, ObjectStoreErrorKind, ObjectWriteCondition, ScanEntry,
        ScanEntryKind, ScanRequest, ScanSpace,
    };

    use super::*;

    const MARKER_NAME: &str = ".generic-object-namespace-v1";
    const MARKER_CONTENT: &[u8] = b"generic-object-namespace:v1\n";

    struct Fixture {
        _temp: tempfile::TempDir,
        root: PathBuf,
        store: ObjectStore,
        health: StoreHealth,
    }

    fn marker() -> NamespaceMarker {
        NamespaceMarker::try_new(MARKER_NAME, Bytes::from_static(MARKER_CONTENT)).unwrap()
    }

    fn local_store(root: PathBuf, protected_roots: Vec<PathBuf>) -> LocalStore {
        let options = LocalStoreOptions::try_new(LocalStoreOptionsInput {
            root,
            protected_roots,
        })
        .unwrap();
        LocalStore {
            inner: Arc::new(LocalStoreBackend::new(options)),
        }
    }

    fn fixture() -> Fixture {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("object-root");
        let options = LocalStoreOptions::try_new(LocalStoreOptionsInput {
            root: root.clone(),
            protected_roots: vec![temp.path().join("protected")],
        })
        .unwrap();
        let store = ready(ObjectStore::construct_local(options)).unwrap();
        let health = ready(store.startup(&marker())).unwrap();
        Fixture {
            _temp: temp,
            root,
            store,
            health,
        }
    }

    fn ready<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("local startup unexpectedly yielded"),
        }
    }

    fn object_key(value: &str) -> ObjectKey {
        ObjectKey::parse(value).unwrap()
    }

    fn staging_key(value: &str) -> StagingObjectKey {
        StagingObjectKey::parse(value).unwrap()
    }

    fn write_spec(final_value: &str, staging_value: &str) -> ObjectWriteSpec {
        ObjectWriteSpec::new(object_key(final_value), ObjectWriteCondition::IfAbsent)
            .with_staging_key(staging_key(staging_value))
    }

    fn write_bytes(
        store: &ObjectStore,
        final_value: &str,
        staging_value: &str,
        batches: &[&[u8]],
    ) -> crate::ObjectWriteOutcome {
        let mut writer = store
            .begin_write_blocking(write_spec(final_value, staging_value))
            .unwrap();
        for batch in batches {
            writer.write_all(batch).unwrap();
        }
        store.finish_write_blocking(writer).unwrap()
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn startup_creates_exact_marker_layout_modes_and_capacity() {
        let fixture = fixture();
        assert_eq!(fixture.health.status, StoreHealthStatus::Ready);
        assert!(fixture.health.marker_created);
        assert_eq!(fixture.health.unknown_objects, 0);
        assert_eq!(
            fs::read(fixture.root.join(MARKER_NAME)).unwrap(),
            MARKER_CONTENT
        );
        for directory in [
            fixture.root.clone(),
            fixture.root.join("objects"),
            fixture.root.join("objects/v1"),
            fixture.root.join("staging"),
            fixture.root.join("staging/v1"),
        ] {
            assert_eq!(
                fs::symlink_metadata(directory)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
        assert_eq!(
            fs::symlink_metadata(fixture.root.join(MARKER_NAME))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let capacity = fixture.store.capacity_blocking().unwrap().unwrap();
        assert!(capacity.total_bytes > 0);
        assert!(capacity.available_bytes <= capacity.total_bytes);
    }

    #[test]
    fn finite_and_streamed_bytes_round_trip_through_the_facade() {
        let fixture = fixture();
        let final_value = "objects/v1/aa/bb/value.body.bin";
        let outcome = write_bytes(
            &fixture.store,
            final_value,
            "staging/v1/run/value.01.tmp",
            &[b"first", b"", b"-second"],
        );
        assert_eq!(outcome.disposition, ObjectWriteDisposition::Created);
        assert_eq!(outcome.metadata.size_bytes, 12);
        assert_eq!(
            fixture
                .store
                .head_blocking(&object_key(final_value))
                .unwrap()
                .size_bytes,
            12
        );
        let mut reader = fixture
            .store
            .open_reader_blocking(&object_key(final_value))
            .unwrap();
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"first-second");
        assert!(!fixture.root.join("staging/v1/run/value.01.tmp").exists());
    }

    #[test]
    fn conditional_collision_never_overwrites_and_preserves_staging_for_verification() {
        let fixture = fixture();
        let final_value = "objects/v1/aa/bb/collision.bin";
        write_bytes(
            &fixture.store,
            final_value,
            "staging/v1/run/collision.01.tmp",
            &[b"original"],
        );
        let second_staging = "staging/v1/run/collision.02.tmp";
        let mut writer = fixture
            .store
            .begin_write_blocking(write_spec(final_value, second_staging))
            .unwrap();
        writer.write_all(b"replacement").unwrap();
        let error = fixture.store.finish_write_blocking(writer).unwrap_err();
        assert_eq!(error.kind(), ObjectStoreErrorKind::AlreadyExists);
        assert_eq!(
            fs::read(fixture.root.join(final_value)).unwrap(),
            b"original"
        );
        assert_eq!(
            fs::read(fixture.root.join(second_staging)).unwrap(),
            b"replacement"
        );
        fixture
            .store
            .delete_staging_blocking(&staging_key(second_staging))
            .unwrap();
        assert!(!fixture.root.join(second_staging).exists());
    }

    #[test]
    fn abort_and_precommit_failure_leave_no_published_object() {
        let fixture = fixture();
        let aborted_final = "objects/v1/aa/bb/aborted.bin";
        let aborted_staging = "staging/v1/run/aborted.tmp";
        let mut writer = fixture
            .store
            .begin_write_blocking(write_spec(aborted_final, aborted_staging))
            .unwrap();
        writer.write_all(b"partial").unwrap();
        fixture.store.abort_write_blocking(writer).unwrap();
        assert!(!fixture.root.join(aborted_final).exists());
        assert!(!fixture.root.join(aborted_staging).exists());

        let failed_final = "objects/v1/aa/bb/size-mismatch.bin";
        let failed_staging = "staging/v1/run/size-mismatch.tmp";
        let spec = write_spec(failed_final, failed_staging).with_expected_size(99);
        let mut writer = fixture.store.begin_write_blocking(spec).unwrap();
        writer.write_all(b"short").unwrap();
        let error = fixture.store.finish_write_blocking(writer).unwrap_err();
        assert_eq!(error.kind(), ObjectStoreErrorKind::InvalidInput);
        assert!(!fixture.root.join(failed_final).exists());
        assert_eq!(
            fs::read(fixture.root.join(failed_staging)).unwrap(),
            b"short"
        );
        fixture
            .store
            .delete_staging_blocking(&staging_key(failed_staging))
            .unwrap();
    }

    #[test]
    fn generic_namespace_and_write_condition_are_enforced_without_business_parsing() {
        let fixture = fixture();
        for spec in [
            ObjectWriteSpec::new(
                object_key("other/v1/arbitrary.bin"),
                ObjectWriteCondition::IfAbsent,
            )
            .with_staging_key(staging_key("staging/v1/arbitrary.tmp")),
            ObjectWriteSpec::new(
                object_key("objects/v1/arbitrary.bin"),
                ObjectWriteCondition::Unconditional,
            )
            .with_staging_key(staging_key("staging/v1/arbitrary.tmp")),
            ObjectWriteSpec::new(
                object_key("objects/v1/arbitrary.bin"),
                ObjectWriteCondition::IfAbsent,
            )
            .with_staging_key(staging_key("other/v1/arbitrary.tmp")),
        ] {
            let error = fixture.store.begin_write_blocking(spec).unwrap_err();
            assert_eq!(error.kind(), ObjectStoreErrorKind::InvalidInput);
        }
        write_bytes(
            &fixture.store,
            "objects/v1/tenant-free/name.bin",
            "staging/v1/random/opaque.tmp",
            &[b"generic"],
        );
    }

    #[test]
    fn scan_paginates_valid_objects_and_reports_unknown_entries() {
        let fixture = fixture();
        for index in 0..3 {
            write_bytes(
                &fixture.store,
                &format!("objects/v1/aa/value-{index}.bin"),
                &format!("staging/v1/run/value-{index}.tmp"),
                &[format!("value-{index}").as_bytes()],
            );
        }
        let unknown_path = fixture.root.join("objects/v1/bad name");
        fs::write(&unknown_path, b"unknown").unwrap();
        set_mode(&unknown_path, 0o600);

        let mut cursor = None;
        let mut kinds = Vec::new();
        loop {
            let page = fixture
                .store
                .scan_blocking(ScanRequest::try_new(ScanSpace::Objects, None, cursor, 2).unwrap())
                .unwrap();
            assert!(page.examined <= 2);
            kinds.extend(page.entries.iter().map(ScanEntry::kind));
            let Some(next) = page.next_cursor else {
                break;
            };
            cursor = Some(next);
        }
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == ScanEntryKind::Object)
                .count(),
            3
        );
        assert_eq!(
            kinds
                .iter()
                .filter(|kind| **kind == ScanEntryKind::Unknown)
                .count(),
            1
        );

        let prefixed = fixture
            .store
            .scan_blocking(
                ScanRequest::try_new(
                    ScanSpace::Objects,
                    Some("objects/v1/aa/value-1".to_string()),
                    None,
                    10,
                )
                .unwrap(),
            )
            .unwrap();
        assert_eq!(prefixed.entries.len(), 1);
        assert_eq!(prefixed.entries[0].kind(), ScanEntryKind::Object);

        let staging_value = "staging/v1/run/unpublished.tmp";
        let mut unpublished = fixture
            .store
            .begin_write_blocking(write_spec("objects/v1/aa/unpublished.bin", staging_value))
            .unwrap();
        unpublished.write_all(b"unpublished").unwrap();
        let staging_page = fixture
            .store
            .scan_blocking(ScanRequest::try_new(ScanSpace::Staging, None, None, 10).unwrap())
            .unwrap();
        assert!(staging_page.entries.iter().any(|entry| {
            entry.kind() == ScanEntryKind::Staging
                && entry
                    .staging_key()
                    .is_some_and(|key| key.as_str() == staging_value)
        }));
        fixture.store.abort_write_blocking(unpublished).unwrap();
    }

    #[test]
    fn scan_limit_bounds_unknown_heavy_directories_and_cursor_namespace() {
        let fixture = fixture();
        let staging_root = fixture.root.join("staging/v1");
        for index in 0..200 {
            let path = staging_root.join(format!("unknown {index:03}"));
            fs::write(&path, b"unknown").unwrap();
            set_mode(&path, 0o600);
        }
        let first = fixture
            .store
            .scan_blocking(ScanRequest::try_new(ScanSpace::Staging, None, None, 128).unwrap())
            .unwrap();
        assert_eq!(first.examined, 128);
        assert_eq!(first.entries.len(), 128);
        assert_eq!(first.unknown, 128);
        let cursor = first.next_cursor.unwrap();

        let wrong_space = fixture
            .store
            .scan_blocking(
                ScanRequest::try_new(ScanSpace::Objects, None, Some(cursor), 128).unwrap(),
            )
            .unwrap_err();
        assert_eq!(wrong_space.kind(), ObjectStoreErrorKind::InvalidInput);

        let fresh = fixture
            .store
            .scan_blocking(ScanRequest::try_new(ScanSpace::Staging, None, None, 128).unwrap())
            .unwrap();
        let second = fixture
            .store
            .scan_blocking(
                ScanRequest::try_new(ScanSpace::Staging, None, fresh.next_cursor, 128).unwrap(),
            )
            .unwrap();
        assert_eq!(second.examined, 72);
        assert_eq!(second.entries.len(), 72);
        assert_eq!(second.unknown, 72);
        assert!(second.next_cursor.is_none());
    }

    #[test]
    fn owned_unknown_root_is_degraded_and_unowned_or_wrong_marker_fails_closed() {
        let temp = tempfile::tempdir().unwrap();
        let owned = temp.path().join("owned");
        let first = local_store(owned.clone(), Vec::new());
        first.startup_blocking(&marker()).unwrap();
        fs::write(owned.join("preserve.me"), b"preserve").unwrap();
        let second = local_store(owned.clone(), Vec::new());
        let health = second.startup_blocking(&marker()).unwrap();
        assert_eq!(health.status, StoreHealthStatus::Degraded);
        assert_eq!(health.unknown_objects, 1);
        assert_eq!(fs::read(owned.join("preserve.me")).unwrap(), b"preserve");

        let unowned = temp.path().join("unowned");
        fs::create_dir(&unowned).unwrap();
        set_mode(&unowned, 0o700);
        fs::write(unowned.join("keep.me"), b"keep").unwrap();
        let error = local_store(unowned.clone(), Vec::new())
            .startup_blocking(&marker())
            .unwrap_err();
        assert_eq!(error.kind(), ObjectStoreErrorKind::Corrupt);
        assert_eq!(fs::read(unowned.join("keep.me")).unwrap(), b"keep");

        let wrong = temp.path().join("wrong-marker");
        fs::create_dir(&wrong).unwrap();
        set_mode(&wrong, 0o700);
        fs::write(wrong.join(MARKER_NAME), b"wrong-version\n").unwrap();
        set_mode(&wrong.join(MARKER_NAME), 0o600);
        let error = local_store(wrong, Vec::new())
            .startup_blocking(&marker())
            .unwrap_err();
        assert_eq!(error.kind(), ObjectStoreErrorKind::Corrupt);
    }

    #[test]
    fn symlink_wrong_type_and_permission_substitution_fail_closed() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("target");
        fs::create_dir(&target).unwrap();
        set_mode(&target, 0o700);
        let root_link = temp.path().join("root-link");
        symlink(&target, &root_link).unwrap();
        let error = local_store(root_link, Vec::new())
            .startup_blocking(&marker())
            .unwrap_err();
        assert_eq!(error.kind(), ObjectStoreErrorKind::Corrupt);

        let wrong_mode = temp.path().join("wrong-mode");
        fs::create_dir(&wrong_mode).unwrap();
        set_mode(&wrong_mode, 0o755);
        let error = local_store(wrong_mode, Vec::new())
            .startup_blocking(&marker())
            .unwrap_err();
        assert_eq!(error.kind(), ObjectStoreErrorKind::Corrupt);

        let marker_mode = temp.path().join("marker-mode");
        let first = local_store(marker_mode.clone(), Vec::new());
        first.startup_blocking(&marker()).unwrap();
        set_mode(&marker_mode.join(MARKER_NAME), 0o644);
        let error = local_store(marker_mode, Vec::new())
            .startup_blocking(&marker())
            .unwrap_err();
        assert_eq!(error.kind(), ObjectStoreErrorKind::Corrupt);

        let managed_fixture = fixture();
        fs::remove_dir_all(managed_fixture.root.join("objects")).unwrap();
        symlink(&target, managed_fixture.root.join("objects")).unwrap();
        let reloaded = local_store(managed_fixture.root.clone(), Vec::new());
        let error = reloaded.startup_blocking(&marker()).unwrap_err();
        assert_eq!(error.kind(), ObjectStoreErrorKind::Corrupt);

        let file_fixture = fixture();
        let final_path = file_fixture.root.join("objects/v1/symlink.bin");
        fs::write(temp.path().join("outside"), b"outside").unwrap();
        symlink(temp.path().join("outside"), &final_path).unwrap();
        let error = file_fixture
            .store
            .open_reader_blocking(&object_key("objects/v1/symlink.bin"))
            .unwrap_err();
        assert_eq!(error.kind(), ObjectStoreErrorKind::Corrupt);
    }

    #[test]
    fn production_local_backend_uses_only_nofollow_dirfd_primitives() {
        let production = format!("{}\n{}", include_str!("root.rs"), include_str!("scan.rs"));
        assert!(production.contains("rustix"));
        assert!(production.contains("OFlags::NOFOLLOW"));
        assert!(production.contains("RenameFlags::NOREPLACE"));
        assert!(production.contains("fsync"));
        assert!(!production.contains("canonicalize"));
        assert!(!production.contains("std::fs"));
        assert!(!production.contains("unsafe"));
        assert!(include_str!("../../Cargo.toml").contains("rustix ="));
    }
}
