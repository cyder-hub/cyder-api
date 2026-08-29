mod stream;

#[cfg(test)]
mod tests;

pub(crate) use stream::{
    ArtifactS3MemoryAccount, ArtifactS3StreamWriteError, ArtifactS3StreamWriter,
};

pub(crate) const ARTIFACT_S3_MULTIPART_THRESHOLD_BYTES: usize = 8 * 1024 * 1024;
pub(super) const ARTIFACT_S3_CODEC_INPUT_SLICE_BYTES: usize = 64 * 1024;
