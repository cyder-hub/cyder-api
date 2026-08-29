use std::{fmt, io::Read};

use bytes::Bytes;
use cyder_object_store::{ObjectStoreError, ObjectWriter};
use thiserror::Error;

use crate::service::artifact::{
    ArtifactCodecError, ArtifactCodecWriter, ArtifactHashingReader, ArtifactLocalObjectStoreSpec,
    ArtifactTransportStore,
};

const READ_BUFFER_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalArtifactWriteSuccess {
    pub(crate) stored_size_bytes: i64,
    pub(crate) content_sha256: String,
    pub(crate) object_sha256: String,
    pub(crate) final_key: super::LocalFinalObjectKeyV1,
    pub(crate) reused_existing: bool,
}

pub(crate) struct LocalArtifactStreamWriter {
    spec: ArtifactLocalObjectStoreSpec,
    codec: ArtifactCodecWriter<ObjectWriter>,
}

impl fmt::Debug for LocalArtifactStreamWriter {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalArtifactStreamWriter")
            .field("artifact_kind", &self.spec.final_key().artifact_kind())
            .finish_non_exhaustive()
    }
}

pub(crate) fn write_artifact(
    store: &ArtifactTransportStore,
    spec: ArtifactLocalObjectStoreSpec,
    body: &Bytes,
) -> Result<LocalArtifactWriteSuccess, LocalArtifactWriteError> {
    let mut writer = start_artifact_stream(store, spec)?;
    for chunk in body.chunks(READ_BUFFER_BYTES) {
        writer.append(chunk)?;
    }
    writer.finalize(store).map(|(success, _)| success)
}

pub(crate) fn start_artifact_stream(
    store: &ArtifactTransportStore,
    spec: ArtifactLocalObjectStoreSpec,
) -> Result<LocalArtifactStreamWriter, LocalArtifactWriteError> {
    debug_assert_eq!(
        spec.generic().write_spec().key().as_str(),
        spec.final_key().object_key().as_str()
    );
    let writer = store
        .begin_write_blocking(spec.generic().write_spec().clone())
        .map_err(LocalArtifactWriteError::Begin)?;
    Ok(LocalArtifactStreamWriter {
        spec,
        codec: ArtifactCodecWriter::new(writer),
    })
}

impl LocalArtifactStreamWriter {
    pub(crate) fn append(&mut self, batch: &[u8]) -> Result<(), LocalArtifactWriteError> {
        self.codec
            .append(batch)
            .map_err(LocalArtifactWriteError::from)
    }

    pub(crate) fn finalize(
        self,
        store: &ArtifactTransportStore,
    ) -> Result<(LocalArtifactWriteSuccess, i64), LocalArtifactWriteError> {
        let Self { spec, codec } = self;
        let (writer, completion) = codec.finish().map_err(LocalArtifactWriteError::from)?;
        let reused_existing = match store.finish_write_blocking(writer) {
            Ok(outcome) => {
                if outcome.metadata.size_bytes
                    != u64::try_from(completion.stored_size_bytes).unwrap_or(u64::MAX)
                {
                    return Err(LocalArtifactWriteError::PublishedSizeMismatch);
                }
                false
            }
            Err(error)
                if error.kind() == cyder_object_store::ObjectStoreErrorKind::AlreadyExists =>
            {
                let existing = inspect_final_object(store, &spec)?;
                if existing.stored_size_bytes != completion.stored_size_bytes
                    || existing.object_sha256 != completion.object_sha256
                {
                    return Err(LocalArtifactWriteError::ObjectConflict);
                }
                let staging_key = spec
                    .generic()
                    .write_spec()
                    .staging_key()
                    .expect("Local Artifact write spec must contain a staging key");
                store
                    .delete_staging_blocking(staging_key)
                    .map_err(LocalArtifactWriteError::Finalize)?;
                true
            }
            Err(error) => return Err(LocalArtifactWriteError::Finalize(error)),
        };

        Ok((
            LocalArtifactWriteSuccess {
                stored_size_bytes: completion.stored_size_bytes,
                content_sha256: completion.content_sha256,
                object_sha256: completion.object_sha256,
                final_key: spec.final_key().clone(),
                reused_existing,
            },
            completion.original_size_bytes,
        ))
    }

    pub(crate) fn abort(
        self,
        store: &ArtifactTransportStore,
    ) -> Result<(), LocalArtifactWriteError> {
        let staging_key = self
            .spec
            .generic()
            .write_spec()
            .staging_key()
            .expect("Local Artifact write spec must contain a staging key")
            .clone();
        drop(self);
        store
            .delete_staging_blocking(&staging_key)
            .map_err(LocalArtifactWriteError::Abort)
    }
}

fn inspect_final_object(
    store: &ArtifactTransportStore,
    spec: &ArtifactLocalObjectStoreSpec,
) -> Result<InspectedObject, LocalArtifactWriteError> {
    let metadata = store
        .head_blocking(spec.generic().object_key())
        .map_err(LocalArtifactWriteError::InspectExisting)?;
    let stored_size_bytes =
        i64::try_from(metadata.size_bytes).map_err(|_| LocalArtifactWriteError::SizeOverflow)?;
    let reader = store
        .open_reader_blocking(spec.generic().object_key())
        .map_err(LocalArtifactWriteError::InspectExisting)?;
    let mut reader = ArtifactHashingReader::new(reader);
    let mut buffer = [0_u8; READ_BUFFER_BYTES];
    loop {
        let count = reader
            .read(&mut buffer)
            .map_err(LocalArtifactWriteError::InspectExistingRead)?;
        if count == 0 {
            break;
        }
    }
    let (observed_size, object_sha256) = reader.finish();
    if observed_size != metadata.size_bytes {
        return Err(LocalArtifactWriteError::InspectExistingChanged);
    }
    Ok(InspectedObject {
        stored_size_bytes,
        object_sha256,
    })
}

struct InspectedObject {
    stored_size_bytes: i64,
    object_sha256: String,
}

#[derive(Debug, Error)]
pub(crate) enum LocalArtifactWriteError {
    #[error("Local Artifact staging create failed")]
    Begin(#[source] ObjectStoreError),
    #[error("Local Artifact object write failed")]
    Write,
    #[error("Local Artifact compression finalization failed")]
    Compression,
    #[error("Local Artifact object finalization failed")]
    Finalize(#[source] ObjectStoreError),
    #[error("Local Artifact existing object inspection failed")]
    InspectExisting(#[source] ObjectStoreError),
    #[error("Local Artifact existing object read failed")]
    InspectExistingRead(#[source] std::io::Error),
    #[error("Local Artifact existing object changed while inspected")]
    InspectExistingChanged,
    #[error("Local Artifact object conflicts with an existing final object")]
    ObjectConflict,
    #[error("Local Artifact published object size differs from codec output")]
    PublishedSizeMismatch,
    #[error("Local Artifact stored size cannot be represented")]
    SizeOverflow,
    #[error("Local Artifact staging cleanup failed")]
    Abort(#[source] ObjectStoreError),
}

impl From<ArtifactCodecError> for LocalArtifactWriteError {
    fn from(error: ArtifactCodecError) -> Self {
        match error {
            ArtifactCodecError::Write => Self::Write,
            ArtifactCodecError::Compression => Self::Compression,
            ArtifactCodecError::SizeOverflow => Self::SizeOverflow,
        }
    }
}

impl LocalArtifactWriteError {
    pub(crate) fn object_store_error(&self) -> Option<ObjectStoreError> {
        match self {
            Self::Begin(error)
            | Self::Finalize(error)
            | Self::InspectExisting(error)
            | Self::Abort(error) => Some(*error),
            Self::InspectExistingRead(error) => error
                .get_ref()
                .and_then(|source| source.downcast_ref::<ObjectStoreError>())
                .copied(),
            Self::Write
            | Self::Compression
            | Self::InspectExistingChanged
            | Self::ObjectConflict
            | Self::PublishedSizeMismatch
            | Self::SizeOverflow => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        future::Future,
        io::{Cursor, Read},
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Waker},
    };

    use cyder_domain::request_evidence::{ArtifactKindV4, RequestRecordId};
    use cyder_object_store::{
        LocalStoreOptions, LocalStoreOptionsInput, NamespaceMarker, ObjectStore,
    };
    use flate2::read::GzDecoder;

    use super::*;
    use crate::service::artifact::{
        ARTIFACT_ROOT_MARKER_CONTENT, ARTIFACT_ROOT_MARKER_NAME, ArtifactStagingNonceV1,
    };

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    fn ready<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("Local object-store startup unexpectedly yielded"),
        }
    }

    fn fixture() -> (
        tempfile::TempDir,
        ArtifactTransportStore,
        std::path::PathBuf,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("artifacts");
        let options = LocalStoreOptions::try_new(LocalStoreOptionsInput {
            root: root.clone(),
            protected_roots: vec![temp.path().join("protected")],
        })
        .unwrap();
        let store = Arc::new(ready(ObjectStore::construct_local(options)).unwrap());
        let marker = NamespaceMarker::try_new(
            ARTIFACT_ROOT_MARKER_NAME,
            Bytes::from_static(ARTIFACT_ROOT_MARKER_CONTENT),
        )
        .unwrap();
        ready(store.startup(&marker)).unwrap();
        (temp, ArtifactTransportStore::production(store), root)
    }

    fn spec(nonce: u8) -> ArtifactLocalObjectStoreSpec {
        ArtifactLocalObjectStoreSpec::try_for_request(
            RequestRecordId::parse(REQUEST_ID).unwrap(),
            ArtifactKindV4::DownstreamRequest,
            ArtifactStagingNonceV1::from_bytes([nonce; 16]),
        )
        .unwrap()
    }

    #[test]
    fn finite_and_incremental_codec_bytes_remain_identical() {
        let (_temp, store, root) = fixture();
        let body = Bytes::from_static(b"data: first\n\ndata: second\n\n");
        let finite = write_artifact(&store, spec(1), &body).unwrap();
        let mut stream = start_artifact_stream(&store, spec(2)).unwrap();
        stream.append(&body.slice(..7)).unwrap();
        stream.append(&body.slice(7..)).unwrap();
        let (incremental, original_size) = stream.finalize(&store).unwrap();
        assert_eq!(original_size, body.len() as i64);
        assert!(incremental.reused_existing);
        assert_eq!(incremental.object_sha256, finite.object_sha256);
        assert_eq!(incremental.content_sha256, finite.content_sha256);
        let stored = std::fs::read(root.join(finite.final_key.object_key().as_str())).unwrap();
        let mut decoder = GzDecoder::new(Cursor::new(stored));
        let mut decoded = Vec::new();
        decoder.read_to_end(&mut decoded).unwrap();
        assert_eq!(decoded, body);
    }

    #[test]
    fn identical_final_is_reused_and_conflict_preserves_staging() {
        let (_temp, store, root) = fixture();
        let first = write_artifact(&store, spec(3), &Bytes::from_static(b"same")).unwrap();
        let reused = write_artifact(&store, spec(4), &Bytes::from_static(b"same")).unwrap();
        assert!(reused.reused_existing);
        assert_eq!(reused.object_sha256, first.object_sha256);
        let conflict = write_artifact(&store, spec(5), &Bytes::from_static(b"different"));
        assert!(matches!(
            conflict,
            Err(LocalArtifactWriteError::ObjectConflict)
        ));
        assert_eq!(
            std::fs::read(root.join(first.final_key.object_key().as_str())).unwrap(),
            std::fs::read(root.join(reused.final_key.object_key().as_str())).unwrap()
        );
        assert!(
            root.join(spec(5).staging_key().relative_key_value())
                .is_file()
        );
    }

    #[test]
    fn abort_removes_unpublished_staging() {
        let (_temp, store, root) = fixture();
        let spec = spec(6);
        let staging = spec.staging_key().relative_key_value();
        let mut stream = start_artifact_stream(&store, spec).unwrap();
        stream.append(&Bytes::from_static(b"partial")).unwrap();
        assert!(root.join(&staging).is_file());
        stream.abort(&store).unwrap();
        assert!(!root.join(staging).exists());
    }
}
