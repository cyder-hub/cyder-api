use std::{fmt, io, io::Write, os::fd::OwnedFd};

use bytes::Bytes;
use flate2::{Compression, GzBuilder, write::GzEncoder};
use rustix::{
    fs::{fstat, fstatvfs},
    io::{Errno, read, write},
};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    ArtifactStagingNonceV1, LocalArtifactFileError, LocalArtifactFinalization, LocalArtifactRoot,
    LocalFinalObjectKeyV1, LocalStagingKeyV1,
};
use crate::service::{artifact::ArtifactKindV3, request_evidence::RequestRecordId};

const GZIP_LEVEL: u32 = 6;
const GZIP_OS_UNKNOWN: u8 = 255;
const READ_BUFFER_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocalFilesystemCapacity {
    pub(crate) total_bytes: u64,
    pub(crate) free_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalArtifactWriteSuccess {
    pub(crate) stored_size_bytes: i64,
    pub(crate) content_sha256: String,
    pub(crate) object_sha256: String,
    pub(crate) final_key: LocalFinalObjectKeyV1,
    pub(crate) reused_existing: bool,
}

pub(crate) struct LocalArtifactStreamWriter {
    staging_key: LocalStagingKeyV1,
    final_key: LocalFinalObjectKeyV1,
    encoder: GzEncoder<HashingFdWriter>,
    content_digest: Sha256,
    original_size_bytes: u64,
}

impl fmt::Debug for LocalArtifactStreamWriter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalArtifactStreamWriter")
            .field("artifact_kind", &self.final_key.artifact_kind())
            .field("original_size_bytes", &self.original_size_bytes)
            .finish_non_exhaustive()
    }
}

impl LocalArtifactRoot {
    pub(crate) fn filesystem_capacity(
        &self,
    ) -> Result<LocalFilesystemCapacity, LocalArtifactCapacityError> {
        let stats = fstatvfs(&self.inner.root)
            .map_err(|errno| LocalArtifactCapacityError::ProbeFailed { errno })?;
        let block_size = stats.f_frsize.max(1);
        let total_bytes = stats
            .f_blocks
            .checked_mul(block_size)
            .ok_or(LocalArtifactCapacityError::CapacityOverflow)?;
        let free_bytes = stats
            .f_bavail
            .checked_mul(block_size)
            .ok_or(LocalArtifactCapacityError::CapacityOverflow)?;
        Ok(LocalFilesystemCapacity {
            total_bytes,
            free_bytes,
        })
    }

    pub(crate) fn write_artifact(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV3,
        body: &Bytes,
        nonce: ArtifactStagingNonceV1,
    ) -> Result<LocalArtifactWriteSuccess, LocalArtifactWriteError> {
        self.write_artifact_observed(request_id, artifact_kind, body, nonce, &NoopWriteObserver)
    }

    pub(crate) fn start_artifact_stream(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV3,
        nonce: ArtifactStagingNonceV1,
    ) -> Result<LocalArtifactStreamWriter, LocalArtifactWriteError> {
        let staging_key = LocalStagingKeyV1::for_request(request_id.clone(), artifact_kind, nonce);
        let final_key = LocalFinalObjectKeyV1::for_request(request_id, artifact_kind);
        let created = self
            .create_staging_new(&staging_key)
            .map_err(LocalArtifactWriteError::Create)?;
        let writer = HashingFdWriter::new(created.into_fd());
        let encoder = GzBuilder::new()
            .mtime(0)
            .operating_system(GZIP_OS_UNKNOWN)
            .write(writer, Compression::new(GZIP_LEVEL));
        Ok(LocalArtifactStreamWriter {
            staging_key,
            final_key,
            encoder,
            content_digest: Sha256::new(),
            original_size_bytes: 0,
        })
    }

    fn write_artifact_observed<O: LocalArtifactWriteObserver>(
        &self,
        request_id: RequestRecordId,
        artifact_kind: ArtifactKindV3,
        body: &Bytes,
        nonce: ArtifactStagingNonceV1,
        observer: &O,
    ) -> Result<LocalArtifactWriteSuccess, LocalArtifactWriteError> {
        let staging_key = LocalStagingKeyV1::for_request(request_id.clone(), artifact_kind, nonce);
        let final_key = LocalFinalObjectKeyV1::for_request(request_id, artifact_kind);

        observer.check(LocalArtifactWriteStage::Create)?;
        let created = self
            .create_staging_new(&staging_key)
            .map_err(LocalArtifactWriteError::Create)?;

        observer.check(LocalArtifactWriteStage::Write)?;
        let writer = HashingFdWriter::new(created.into_fd());
        let mut encoder = GzBuilder::new()
            .mtime(0)
            .operating_system(GZIP_OS_UNKNOWN)
            .write(writer, Compression::new(GZIP_LEVEL));
        let mut content_digest = Sha256::new();
        for chunk in body.chunks(READ_BUFFER_BYTES) {
            content_digest.update(chunk);
            encoder
                .write_all(chunk)
                .map_err(|_| LocalArtifactWriteError::Write)?;
        }
        let content_sha256 = lower_digest(content_digest.finalize());
        observer.check(LocalArtifactWriteStage::Flush)?;
        let writer = encoder
            .finish()
            .map_err(|_| LocalArtifactWriteError::Compression)?;
        let (fd, stored_size_bytes, object_sha256) = writer.finish()?;

        observer.check(LocalArtifactWriteStage::SyncFile)?;
        Self::sync_file(&fd).map_err(LocalArtifactWriteError::SyncFile)?;
        drop(fd);

        observer.check(LocalArtifactWriteStage::Rename)?;
        match self
            .rename_staging_noreplace(&staging_key, &final_key)
            .map_err(LocalArtifactWriteError::Finalize)?
        {
            LocalArtifactFinalization::Created => {
                observer.check(LocalArtifactWriteStage::SyncParent)?;
                self.sync_finalization_parents(&staging_key, &final_key)
                    .map_err(LocalArtifactWriteError::Finalize)?;
                Ok(LocalArtifactWriteSuccess {
                    stored_size_bytes,
                    content_sha256,
                    object_sha256,
                    final_key,
                    reused_existing: false,
                })
            }
            LocalArtifactFinalization::FinalAlreadyExists => {
                let existing = self.inspect_final_object(&final_key)?;
                if existing.stored_size_bytes != stored_size_bytes
                    || existing.object_sha256 != object_sha256
                {
                    return Err(LocalArtifactWriteError::ObjectConflict);
                }
                self.remove_staging(&staging_key)
                    .map_err(LocalArtifactWriteError::Finalize)?;
                Ok(LocalArtifactWriteSuccess {
                    stored_size_bytes,
                    content_sha256,
                    object_sha256,
                    final_key,
                    reused_existing: true,
                })
            }
        }
    }

    fn inspect_final_object(
        &self,
        key: &LocalFinalObjectKeyV1,
    ) -> Result<InspectedObject, LocalArtifactWriteError> {
        let fd = self
            .open_final(key)
            .map_err(LocalArtifactWriteError::InspectExisting)?;
        let stat =
            fstat(&fd).map_err(|errno| LocalArtifactWriteError::InspectExistingIo { errno })?;
        let stored_size_bytes =
            i64::try_from(stat.st_size).map_err(|_| LocalArtifactWriteError::SizeOverflow)?;
        let mut digest = Sha256::new();
        let mut observed_size = 0_i64;
        let mut buffer = [0_u8; READ_BUFFER_BYTES];
        loop {
            let count = read(&fd, &mut buffer)
                .map_err(|errno| LocalArtifactWriteError::InspectExistingIo { errno })?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
            observed_size = observed_size
                .checked_add(
                    i64::try_from(count).map_err(|_| LocalArtifactWriteError::SizeOverflow)?,
                )
                .ok_or(LocalArtifactWriteError::SizeOverflow)?;
        }
        if observed_size != stored_size_bytes {
            return Err(LocalArtifactWriteError::InspectExistingChanged);
        }
        Ok(InspectedObject {
            stored_size_bytes,
            object_sha256: lower_digest(digest.finalize()),
        })
    }
}

impl LocalArtifactStreamWriter {
    pub(crate) fn append(&mut self, batch: &Bytes) -> Result<(), LocalArtifactWriteError> {
        let batch_size =
            u64::try_from(batch.len()).map_err(|_| LocalArtifactWriteError::SizeOverflow)?;
        let original_size_bytes = self
            .original_size_bytes
            .checked_add(batch_size)
            .ok_or(LocalArtifactWriteError::SizeOverflow)?;
        self.encoder
            .write_all(batch)
            .map_err(|_| LocalArtifactWriteError::Write)?;
        self.content_digest.update(batch);
        self.original_size_bytes = original_size_bytes;
        Ok(())
    }

    pub(crate) fn finalize(
        self,
        root: &LocalArtifactRoot,
    ) -> Result<(LocalArtifactWriteSuccess, i64), LocalArtifactWriteError> {
        let Self {
            staging_key,
            final_key,
            encoder,
            content_digest,
            original_size_bytes,
        } = self;
        let writer = encoder
            .finish()
            .map_err(|_| LocalArtifactWriteError::Compression)?;
        let (fd, stored_size_bytes, object_sha256) = writer.finish()?;
        LocalArtifactRoot::sync_file(&fd).map_err(LocalArtifactWriteError::SyncFile)?;
        drop(fd);
        let content_sha256 = lower_digest(content_digest.finalize());
        let original_size_bytes = i64::try_from(original_size_bytes)
            .map_err(|_| LocalArtifactWriteError::SizeOverflow)?;

        let reused_existing = match root
            .rename_staging_noreplace(&staging_key, &final_key)
            .map_err(LocalArtifactWriteError::Finalize)?
        {
            LocalArtifactFinalization::Created => {
                root.sync_finalization_parents(&staging_key, &final_key)
                    .map_err(LocalArtifactWriteError::Finalize)?;
                false
            }
            LocalArtifactFinalization::FinalAlreadyExists => {
                let existing = root.inspect_final_object(&final_key)?;
                if existing.stored_size_bytes != stored_size_bytes
                    || existing.object_sha256 != object_sha256
                {
                    return Err(LocalArtifactWriteError::ObjectConflict);
                }
                root.remove_staging(&staging_key)
                    .map_err(LocalArtifactWriteError::Finalize)?;
                true
            }
        };

        Ok((
            LocalArtifactWriteSuccess {
                stored_size_bytes,
                content_sha256,
                object_sha256,
                final_key,
                reused_existing,
            },
            original_size_bytes,
        ))
    }

    pub(crate) fn abort(self, root: &LocalArtifactRoot) -> Result<(), LocalArtifactWriteError> {
        let staging_key = self.staging_key.clone();
        drop(self);
        root.remove_staging(&staging_key)
            .map_err(LocalArtifactWriteError::Finalize)
    }
}

struct InspectedObject {
    stored_size_bytes: i64,
    object_sha256: String,
}

struct HashingFdWriter {
    fd: OwnedFd,
    digest: Sha256,
    stored_size_bytes: u64,
}

impl HashingFdWriter {
    fn new(fd: OwnedFd) -> Self {
        Self {
            fd,
            digest: Sha256::new(),
            stored_size_bytes: 0,
        }
    }

    fn finish(self) -> Result<(OwnedFd, i64, String), LocalArtifactWriteError> {
        let stored_size_bytes = i64::try_from(self.stored_size_bytes)
            .map_err(|_| LocalArtifactWriteError::SizeOverflow)?;
        Ok((
            self.fd,
            stored_size_bytes,
            lower_digest(self.digest.finalize()),
        ))
    }
}

impl Write for HashingFdWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = write(&self.fd, bytes).map_err(errno_to_io)?;
        self.digest.update(&bytes[..written]);
        self.stored_size_bytes = self
            .stored_size_bytes
            .checked_add(written as u64)
            .ok_or_else(|| io::Error::other("Local Artifact stored size overflow"))?;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn errno_to_io(errno: Errno) -> io::Error {
    io::Error::from_raw_os_error(errno.raw_os_error())
}

#[cfg(test)]
fn lower_sha256(bytes: &[u8]) -> String {
    lower_digest(Sha256::digest(bytes))
}

fn lower_digest(digest: impl AsRef<[u8]>) -> String {
    const LOWER_HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = digest.as_ref();
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        encoded.push(char::from(LOWER_HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(LOWER_HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

trait LocalArtifactWriteObserver {
    fn check(&self, stage: LocalArtifactWriteStage) -> Result<(), LocalArtifactWriteError>;
}

struct NoopWriteObserver;

impl LocalArtifactWriteObserver for NoopWriteObserver {
    fn check(&self, _stage: LocalArtifactWriteStage) -> Result<(), LocalArtifactWriteError> {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalArtifactWriteStage {
    Create,
    Write,
    Flush,
    SyncFile,
    Rename,
    SyncParent,
}

#[derive(Debug, Error)]
pub(crate) enum LocalArtifactCapacityError {
    #[error("Local Artifact filesystem capacity probe failed")]
    ProbeFailed { errno: Errno },
    #[error("Local Artifact filesystem capacity cannot be represented")]
    CapacityOverflow,
}

#[derive(Debug, Error)]
pub(crate) enum LocalArtifactWriteError {
    #[error("Local Artifact staging create failed")]
    Create(#[source] LocalArtifactFileError),
    #[error("Local Artifact object write failed")]
    Write,
    #[error("Local Artifact compression finalization failed")]
    Compression,
    #[error("Local Artifact file synchronization failed")]
    SyncFile(#[source] LocalArtifactFileError),
    #[error("Local Artifact object finalization failed")]
    Finalize(#[source] LocalArtifactFileError),
    #[error("Local Artifact existing object inspection failed")]
    InspectExisting(#[source] LocalArtifactFileError),
    #[error("Local Artifact existing object inspection failed")]
    InspectExistingIo { errno: Errno },
    #[error("Local Artifact existing object changed while inspected")]
    InspectExistingChanged,
    #[error("Local Artifact object conflicts with an existing final object")]
    ObjectConflict,
    #[error("Local Artifact stored size cannot be represented")]
    SizeOverflow,
    #[cfg(test)]
    #[error("Local Artifact injected write stage failed")]
    Injected { stage: &'static str },
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{Cursor, Read},
        sync::atomic::{AtomicBool, Ordering},
    };

    use flate2::{GzHeader, read::GzDecoder};

    use super::*;
    use crate::service::artifact::local::LocalArtifactRootPolicy;

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    fn root_fixture() -> (tempfile::TempDir, LocalArtifactRoot, std::path::PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let root_path = temp.path().join("artifacts");
        let root = LocalArtifactRoot::bootstrap(&LocalArtifactRootPolicy::new(
            root_path.clone(),
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("db"),
            temp.path().join("repo"),
            None,
        ))
        .unwrap();
        (temp, root, root_path)
    }

    fn request_id() -> RequestRecordId {
        request_id_at(0)
    }

    fn request_id_at(index: usize) -> RequestRecordId {
        RequestRecordId::parse(
            [
                REQUEST_ID,
                "6f1cc9e5-12f7-45eb-a020-71a0b742fef5",
                "7f1cc9e5-12f7-45eb-a020-71a0b742fef5",
            ][index],
        )
        .unwrap()
    }

    fn nonce(value: u8) -> ArtifactStagingNonceV1 {
        ArtifactStagingNonceV1::from_bytes([value; 16])
    }

    #[test]
    fn gzip_is_single_member_deterministic_and_hashes_empty_large_and_incompressible_bodies() {
        let (_temp, root, root_path) = root_fixture();
        let bodies = [
            Bytes::new(),
            Bytes::from(vec![b'a'; 2 * 1024 * 1024]),
            Bytes::from(
                (0_u32..350_000)
                    .flat_map(u32::to_le_bytes)
                    .collect::<Vec<_>>(),
            ),
        ];

        for (index, body) in bodies.into_iter().enumerate() {
            let kind = if index == 1 {
                ArtifactKindV3::UpstreamRequest
            } else {
                ArtifactKindV3::DownstreamRequest
            };
            let result = root
                .write_artifact(request_id_at(index), kind, &body, nonce(index as u8 + 1))
                .unwrap();
            assert_eq!(result.content_sha256, lower_sha256(&body));
            let stored = fs::read(root_path.join(result.final_key.object_key().as_str())).unwrap();
            assert_eq!(result.stored_size_bytes, stored.len() as i64);
            assert_eq!(result.object_sha256, lower_sha256(&stored));
            assert_eq!(
                &stored[..10],
                &[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]
            );

            if index == 0 {
                assert_eq!(
                    stored,
                    [
                        0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff, 0x03, 0, 0, 0, 0, 0, 0, 0,
                        0, 0
                    ],
                    "empty gzip bytes are a deterministic golden"
                );
            }
            let mut decoder = GzDecoder::new(Cursor::new(stored.as_slice()));
            let header: &GzHeader = decoder.header().unwrap();
            assert_eq!(header.mtime(), 0);
            assert_eq!(header.operating_system(), GZIP_OS_UNKNOWN);
            assert_eq!(header.filename(), None);
            assert_eq!(header.comment(), None);
            let mut decoded = Vec::new();
            decoder.read_to_end(&mut decoded).unwrap();
            assert_eq!(decoded.as_slice(), body.as_ref());
            assert_eq!(decoder.get_ref().position(), stored.len() as u64);
        }
    }

    #[test]
    fn incremental_stream_is_byte_identical_to_one_shot_single_member_gzip() {
        let (_temp, root, root_path) = root_fixture();
        let batches = [
            Bytes::from_static(b"data: first\r\n\r\n"),
            Bytes::new(),
            Bytes::from_static(b":comment\nid: 7\ndata: second\n\n"),
        ];
        let mut complete_body = Vec::new();
        for batch in &batches {
            complete_body.extend_from_slice(batch);
        }
        let one_shot = root
            .write_artifact(
                request_id_at(0),
                ArtifactKindV3::UpstreamResponse,
                &Bytes::from(complete_body.clone()),
                nonce(0x31),
            )
            .unwrap();
        let mut stream = root
            .start_artifact_stream(
                request_id_at(1),
                ArtifactKindV3::UpstreamResponse,
                nonce(0x32),
            )
            .unwrap();
        for batch in &batches {
            stream.append(batch).unwrap();
        }
        let (incremental, original_size_bytes) = stream.finalize(&root).unwrap();

        let one_shot_bytes =
            fs::read(root_path.join(one_shot.final_key.object_key().as_str())).unwrap();
        let incremental_bytes =
            fs::read(root_path.join(incremental.final_key.object_key().as_str())).unwrap();
        assert_eq!(incremental_bytes, one_shot_bytes);
        assert_eq!(original_size_bytes, complete_body.len() as i64);
        assert_eq!(incremental.content_sha256, one_shot.content_sha256);
        assert_eq!(incremental.object_sha256, one_shot.object_sha256);
        assert_eq!(incremental.stored_size_bytes, one_shot.stored_size_bytes);

        let mut decoder = GzDecoder::new(Cursor::new(incremental_bytes.as_slice()));
        let mut decoded = Vec::new();
        decoder.read_to_end(&mut decoded).unwrap();
        assert_eq!(decoded, complete_body);
        assert_eq!(decoder.get_ref().position(), incremental_bytes.len() as u64);
    }

    #[test]
    fn incremental_stream_abort_removes_unpublished_staging() {
        let (_temp, root, root_path) = root_fixture();
        let request_id = request_id_at(2);
        let staging_key = LocalStagingKeyV1::for_request(
            request_id.clone(),
            ArtifactKindV3::DownstreamResponse,
            nonce(0x41),
        );
        let mut stream = root
            .start_artifact_stream(request_id, ArtifactKindV3::DownstreamResponse, nonce(0x41))
            .unwrap();
        stream
            .append(&Bytes::from_static(b"data: prefix\n\n"))
            .unwrap();
        assert!(root_path.join(staging_key.relative_key()).is_file());
        stream.abort(&root).unwrap();
        assert!(!root_path.join(staging_key.relative_key()).exists());
    }

    #[test]
    fn all_four_kinds_write_distinct_safe_v1_objects() {
        let (_temp, root, root_path) = root_fixture();
        let request_id = request_id();
        let mut object_keys = std::collections::HashSet::new();

        for (index, kind) in ArtifactKindV3::ALL.into_iter().enumerate() {
            let body = Bytes::from(format!("stage-{index}"));
            let result = root
                .write_artifact(request_id.clone(), kind, &body, nonce(index as u8 + 10))
                .expect("each schema v2 kind should use the shared Local writer");
            assert!(object_keys.insert(result.final_key.object_key().as_str().to_string()));
            assert!(
                result
                    .final_key
                    .object_key()
                    .as_str()
                    .ends_with(&format!("{}.body.gz", kind.file_token()))
            );
            assert!(
                root_path
                    .join(result.final_key.object_key().as_str())
                    .is_file()
            );
        }
        assert_eq!(object_keys.len(), 4);
    }

    #[test]
    fn identical_final_is_reused_and_conflicting_final_preserves_both_objects() {
        let (_temp, root, root_path) = root_fixture();
        let body = Bytes::from_static(b"same body");
        let first = root
            .write_artifact(
                request_id(),
                ArtifactKindV3::DownstreamRequest,
                &body,
                nonce(1),
            )
            .unwrap();
        let reused = root
            .write_artifact(
                request_id(),
                ArtifactKindV3::DownstreamRequest,
                &body,
                nonce(2),
            )
            .unwrap();
        assert!(reused.reused_existing);
        assert_eq!(reused.object_sha256, first.object_sha256);

        let conflict = root.write_artifact(
            request_id(),
            ArtifactKindV3::DownstreamRequest,
            &Bytes::from_static(b"different body"),
            nonce(3),
        );
        assert!(matches!(
            conflict,
            Err(LocalArtifactWriteError::ObjectConflict)
        ));
        assert!(
            root_path
                .join(first.final_key.object_key().as_str())
                .is_file()
        );
        assert!(
            root_path
                .join(format!(
                    "staging/v1/{REQUEST_ID}/downstream-request.{}{}",
                    "03".repeat(16),
                    ".tmp"
                ))
                .is_file()
        );
    }

    struct FailAt {
        stage: LocalArtifactWriteStage,
        observed: AtomicBool,
    }

    impl LocalArtifactWriteObserver for FailAt {
        fn check(&self, stage: LocalArtifactWriteStage) -> Result<(), LocalArtifactWriteError> {
            if stage == self.stage {
                self.observed.store(true, Ordering::SeqCst);
                return Err(LocalArtifactWriteError::Injected {
                    stage: match stage {
                        LocalArtifactWriteStage::Create => "create",
                        LocalArtifactWriteStage::Write => "write",
                        LocalArtifactWriteStage::Flush => "flush",
                        LocalArtifactWriteStage::SyncFile => "fsync",
                        LocalArtifactWriteStage::Rename => "rename",
                        LocalArtifactWriteStage::SyncParent => "parent-fsync",
                    },
                });
            }
            Ok(())
        }
    }

    #[test]
    fn every_write_stage_fault_is_typed_and_never_overwrites_a_final_object() {
        for (index, stage) in [
            LocalArtifactWriteStage::Create,
            LocalArtifactWriteStage::Write,
            LocalArtifactWriteStage::Flush,
            LocalArtifactWriteStage::SyncFile,
            LocalArtifactWriteStage::Rename,
            LocalArtifactWriteStage::SyncParent,
        ]
        .into_iter()
        .enumerate()
        {
            let (_temp, root, root_path) = root_fixture();
            let observer = FailAt {
                stage,
                observed: AtomicBool::new(false),
            };
            let result = root.write_artifact_observed(
                request_id(),
                ArtifactKindV3::DownstreamRequest,
                &Bytes::from_static(b"body"),
                nonce(index as u8),
                &observer,
            );
            assert!(matches!(
                result,
                Err(LocalArtifactWriteError::Injected { .. })
            ));
            assert!(observer.observed.load(Ordering::SeqCst));
            let final_path = root_path.join(
                LocalFinalObjectKeyV1::for_request(request_id(), ArtifactKindV3::DownstreamRequest)
                    .object_key()
                    .as_str(),
            );
            if stage == LocalArtifactWriteStage::SyncParent {
                assert!(
                    final_path.is_file(),
                    "rename already committed before parent fsync"
                );
            } else {
                assert!(!final_path.exists());
            }
        }
    }

    #[test]
    fn filesystem_capacity_is_checked_and_nonzero() {
        let (_temp, root, _root_path) = root_fixture();
        let capacity = root.filesystem_capacity().unwrap();
        assert!(capacity.total_bytes > 0);
        assert!(capacity.free_bytes <= capacity.total_bytes);
    }
}
