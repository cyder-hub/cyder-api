mod finite;
mod stream;

#[cfg(test)]
use finite::object_conflict_error;
#[cfg(test)]
pub(crate) use finite::write_finite;
pub(crate) use finite::{ArtifactS3ExistingObject, ArtifactS3FiniteTransport};
#[cfg(test)]
pub(crate) use finite::{ArtifactS3FiniteWriteError, ArtifactS3PreparedObject};
#[cfg(test)]
use stream::ArtifactS3PartBuffer;
pub(crate) use stream::{
    ArtifactS3CompletedPart, ArtifactS3MemoryAccount, ArtifactS3MultipartTransport,
    ArtifactS3PartEtag, ArtifactS3StreamWriteError, ArtifactS3StreamWriter,
};

pub(crate) const ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES: usize = 8 * 1024 * 1024;
pub(super) const ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES: usize = 64 * 1024;

#[cfg(test)]
mod tests;
