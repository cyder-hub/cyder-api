use std::os::fd::OwnedFd;

use rustix::fs::fstat;
use thiserror::Error;

use super::{LocalArtifactFileError, LocalArtifactRoot, LocalFinalObjectKeyV1};

pub(crate) struct LocalArtifactOpenedObject {
    fd: OwnedFd,
    stored_size_bytes: u64,
}

impl LocalArtifactOpenedObject {
    pub(crate) fn into_parts(self) -> (OwnedFd, u64) {
        (self.fd, self.stored_size_bytes)
    }
}

impl LocalArtifactRoot {
    pub(crate) fn open_object_for_read(
        &self,
        key: &LocalFinalObjectKeyV1,
        expected_stored_size_bytes: u64,
    ) -> Result<LocalArtifactOpenedObject, LocalArtifactReadOpenError> {
        let fd = self.open_final(key).map_err(|error| match error {
            LocalArtifactFileError::NotFound => LocalArtifactReadOpenError::NotFound,
            other => LocalArtifactReadOpenError::Storage(other),
        })?;
        let stat = fstat(&fd).map_err(|_| LocalArtifactReadOpenError::InspectFailed)?;
        let stored_size_bytes =
            u64::try_from(stat.st_size).map_err(|_| LocalArtifactReadOpenError::SizeInvalid)?;
        if stored_size_bytes != expected_stored_size_bytes {
            return Err(LocalArtifactReadOpenError::SizeMismatch);
        }
        Ok(LocalArtifactOpenedObject {
            fd,
            stored_size_bytes,
        })
    }
}

#[derive(Debug, Error)]
pub(crate) enum LocalArtifactReadOpenError {
    #[error("Local Artifact object was not found")]
    NotFound,
    #[error("Local Artifact object size differs from metadata")]
    SizeMismatch,
    #[error("Local Artifact object size is invalid")]
    SizeInvalid,
    #[error("Local Artifact object inspection failed")]
    InspectFailed,
    #[error("Local Artifact object open failed")]
    Storage(#[source] LocalArtifactFileError),
}
