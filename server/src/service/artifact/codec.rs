//! Backend-independent Artifact encoding and integrity primitives.

use std::io::{self, Read, Write};

use flate2::{Compression, GzBuilder, write::GzEncoder};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    ArtifactCaptureRequestPartsV4, ArtifactContentEncodingV4, ArtifactContentTypeV4,
    ArtifactFailureCodeV4, ArtifactInitialManifestV4, ArtifactKindV4, ArtifactObjectWriteSuccess,
    ArtifactPartialReasonV4, ArtifactStreamCaptureRequestPartsV4, CompleteArtifactManifestInputV4,
    FailedArtifactManifestInputV4, PartialArtifactManifestInputV4,
};
use crate::service::request_evidence::RequestRecordId;

pub(crate) const ARTIFACT_GZIP_LEVEL: u32 = 6;
pub(crate) const ARTIFACT_GZIP_OS_UNKNOWN: u8 = 255;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArtifactCodecCompletion {
    pub(crate) original_size_bytes: i64,
    pub(crate) stored_size_bytes: i64,
    pub(crate) content_sha256: String,
    pub(crate) object_sha256: String,
}

/// Capture metadata plus backend-independent manifest completion.
#[derive(Clone)]
pub(crate) struct ArtifactManifestMetadata {
    pub(crate) request_id: RequestRecordId,
    pub(crate) artifact_kind: ArtifactKindV4,
    content_type: ArtifactContentTypeV4,
    content_encoding: ArtifactContentEncodingV4,
    original_size_bytes: i64,
    captured_at: i64,
}

impl ArtifactManifestMetadata {
    pub(crate) fn from_parts(parts: &ArtifactCaptureRequestPartsV4) -> Self {
        Self {
            request_id: parts.request_id.clone(),
            artifact_kind: parts.artifact_kind,
            content_type: parts.content_type,
            content_encoding: parts.content_encoding,
            original_size_bytes: parts.original_size_bytes,
            captured_at: parts.captured_at,
        }
    }

    pub(crate) fn from_stream_parts(parts: &ArtifactStreamCaptureRequestPartsV4) -> Self {
        Self {
            request_id: parts.request_id.clone(),
            artifact_kind: parts.artifact_kind,
            content_type: parts.content_type,
            content_encoding: parts.content_encoding,
            original_size_bytes: 0,
            captured_at: parts.captured_at,
        }
    }

    pub(crate) fn failed_manifest(
        &self,
        failure_code: ArtifactFailureCodeV4,
    ) -> ArtifactInitialManifestV4 {
        self.failed_stream_manifest(failure_code, self.original_size_bytes)
    }

    pub(crate) fn failed_stream_manifest(
        &self,
        failure_code: ArtifactFailureCodeV4,
        original_size_bytes: i64,
    ) -> ArtifactInitialManifestV4 {
        self.failed_manifest_with_original_size(failure_code, Some(original_size_bytes))
    }

    pub(crate) fn failed_manifest_with_original_size(
        &self,
        failure_code: ArtifactFailureCodeV4,
        original_size_bytes: Option<i64>,
    ) -> ArtifactInitialManifestV4 {
        ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: self.request_id.clone(),
            artifact_kind: self.artifact_kind,
            failure_code,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            original_size_bytes,
            captured_at: self.captured_at,
        })
        .expect("validated capture metadata must create a failed Artifact manifest")
    }

    pub(crate) fn complete_manifest(
        &self,
        success: ArtifactObjectWriteSuccess,
    ) -> ArtifactInitialManifestV4 {
        self.complete_stream_manifest(success, self.original_size_bytes)
    }

    pub(crate) fn complete_stream_manifest(
        &self,
        success: ArtifactObjectWriteSuccess,
        original_size_bytes: i64,
    ) -> ArtifactInitialManifestV4 {
        ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
            request_id: self.request_id.clone(),
            artifact_kind: self.artifact_kind,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            original_size_bytes,
            stored_size_bytes: success.stored_size_bytes,
            content_sha256: success.content_sha256,
            object_sha256: success.object_sha256,
            storage_backend: success.storage_backend,
            object_key: success.object_key,
            captured_at: self.captured_at,
        })
        .expect("validated backend write result must create a complete Artifact manifest")
    }

    pub(crate) fn partial_stream_manifest(
        &self,
        success: ArtifactObjectWriteSuccess,
        original_size_bytes: i64,
        partial_reason: ArtifactPartialReasonV4,
    ) -> ArtifactInitialManifestV4 {
        ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
            request_id: self.request_id.clone(),
            artifact_kind: self.artifact_kind,
            partial_reason,
            content_type: self.content_type,
            content_encoding: self.content_encoding,
            original_size_bytes,
            stored_size_bytes: success.stored_size_bytes,
            content_sha256: success.content_sha256,
            object_sha256: success.object_sha256,
            storage_backend: success.storage_backend,
            object_key: success.object_key,
            captured_at: self.captured_at,
        })
        .expect("validated backend stream result must create a partial Artifact manifest")
    }
}

pub(crate) struct ArtifactCodecWriter<W: Write> {
    encoder: GzEncoder<HashingWriter<W>>,
    content_digest: Sha256,
    original_size_bytes: u64,
}

impl<W: Write> ArtifactCodecWriter<W> {
    pub(crate) fn new(writer: W) -> Self {
        Self {
            encoder: GzBuilder::new()
                .mtime(0)
                .operating_system(ARTIFACT_GZIP_OS_UNKNOWN)
                .write(
                    HashingWriter::new(writer),
                    Compression::new(ARTIFACT_GZIP_LEVEL),
                ),
            content_digest: Sha256::new(),
            original_size_bytes: 0,
        }
    }

    pub(crate) fn append(&mut self, bytes: &[u8]) -> Result<(), ArtifactCodecError> {
        let batch_size =
            u64::try_from(bytes.len()).map_err(|_| ArtifactCodecError::SizeOverflow)?;
        let original_size_bytes = self
            .original_size_bytes
            .checked_add(batch_size)
            .ok_or(ArtifactCodecError::SizeOverflow)?;
        self.encoder
            .write_all(bytes)
            .map_err(|_| ArtifactCodecError::Write)?;
        self.content_digest.update(bytes);
        self.original_size_bytes = original_size_bytes;
        Ok(())
    }

    /// Exposes the backend-owned output sink without bypassing the shared
    /// gzip/hash accounting. Streaming backends use this only to drain bytes
    /// that the encoder has already committed.
    pub(crate) fn output_mut(&mut self) -> &mut W {
        &mut self.encoder.get_mut().writer
    }

    pub(crate) fn original_size_bytes(&self) -> i64 {
        i64::try_from(self.original_size_bytes).unwrap_or(i64::MAX)
    }

    pub(crate) fn finish(self) -> Result<(W, ArtifactCodecCompletion), ArtifactCodecError> {
        let writer = self
            .encoder
            .finish()
            .map_err(|_| ArtifactCodecError::Compression)?;
        let (writer, stored_size_bytes, object_sha256) = writer.finish()?;
        let original_size_bytes = i64::try_from(self.original_size_bytes)
            .map_err(|_| ArtifactCodecError::SizeOverflow)?;
        Ok((
            writer,
            ArtifactCodecCompletion {
                original_size_bytes,
                stored_size_bytes,
                content_sha256: lower_digest(self.content_digest.finalize()),
                object_sha256,
            },
        ))
    }
}

struct HashingWriter<W> {
    writer: W,
    digest: Sha256,
    stored_size_bytes: u64,
}

impl<W> HashingWriter<W> {
    fn new(writer: W) -> Self {
        Self {
            writer,
            digest: Sha256::new(),
            stored_size_bytes: 0,
        }
    }

    fn finish(self) -> Result<(W, i64, String), ArtifactCodecError> {
        let stored_size_bytes =
            i64::try_from(self.stored_size_bytes).map_err(|_| ArtifactCodecError::SizeOverflow)?;
        Ok((
            self.writer,
            stored_size_bytes,
            lower_digest(self.digest.finalize()),
        ))
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.writer.write(bytes)?;
        self.digest.update(&bytes[..written]);
        self.stored_size_bytes = self
            .stored_size_bytes
            .checked_add(written as u64)
            .ok_or_else(|| io::Error::other("Artifact stored size overflow"))?;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

pub(crate) struct ArtifactHashingReader<R: Read> {
    reader: R,
    digest: Sha256,
    observed_size_bytes: u64,
}

impl<R: Read> ArtifactHashingReader<R> {
    pub(crate) fn new(reader: R) -> Self {
        Self {
            reader,
            digest: Sha256::new(),
            observed_size_bytes: 0,
        }
    }

    pub(crate) fn finish(self) -> (u64, String) {
        (
            self.observed_size_bytes,
            lower_digest(self.digest.finalize()),
        )
    }
}

impl<R: Read> Read for ArtifactHashingReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.reader.read(buffer)?;
        self.digest.update(&buffer[..count]);
        self.observed_size_bytes = self
            .observed_size_bytes
            .checked_add(count as u64)
            .ok_or_else(|| io::Error::other("Artifact read size overflow"))?;
        Ok(count)
    }
}

pub(crate) fn lower_digest(digest: impl AsRef<[u8]>) -> String {
    const LOWER_HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = digest.as_ref();
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        encoded.push(char::from(LOWER_HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(LOWER_HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum ArtifactCodecError {
    #[error("Artifact object write failed")]
    Write,
    #[error("Artifact compression finalization failed")]
    Compression,
    #[error("Artifact size cannot be represented")]
    SizeOverflow,
}
