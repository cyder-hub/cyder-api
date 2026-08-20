use std::{ffi::OsStr, os::fd::OwnedFd};

use rustix::{
    fs::{
        AtFlags, FileType, Mode, OFlags, RenameFlags, fstat, fsync, openat, renameat_with, unlinkat,
    },
    io::Errno,
};
use thiserror::Error;

use super::{
    LocalArtifactRoot, LocalArtifactRootError, LocalFinalObjectKeyV1, LocalStagingKeyV1, RootEntry,
    open_or_create_directory, validate_directory, validate_same_filesystem,
};

const FILE_MODE: u32 = 0o600;

#[derive(Debug)]
pub(crate) struct LocalArtifactCreatedFile {
    fd: OwnedFd,
}

impl LocalArtifactCreatedFile {
    pub(crate) fn into_fd(self) -> OwnedFd {
        self.fd
    }
}

impl LocalArtifactRoot {
    pub(crate) fn create_staging_new(
        &self,
        key: &LocalStagingKeyV1,
    ) -> Result<LocalArtifactCreatedFile, LocalArtifactFileError> {
        let parent = self.staging_parent(key)?;
        let fd = openat(
            &parent,
            key.file_name(),
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::from_raw_mode(FILE_MODE),
        )
        .map_err(|errno| {
            if errno == Errno::EXIST {
                LocalArtifactFileError::StagingAlreadyExists
            } else {
                io_error(LocalFileOperation::CreateStaging, errno)
            }
        })?;
        validate_file(&fd, self.inner.filesystem_device)?;
        fsync(&parent).map_err(|errno| io_error(LocalFileOperation::SyncDirectory, errno))?;
        Ok(LocalArtifactCreatedFile { fd })
    }

    #[allow(dead_code)] // exercised by the Local adapter's filesystem contract tests
    pub(crate) fn open_staging(
        &self,
        key: &LocalStagingKeyV1,
    ) -> Result<OwnedFd, LocalArtifactFileError> {
        let parent = self.staging_parent(key)?;
        open_managed_file(&parent, key.file_name(), self.inner.filesystem_device)
    }

    pub(crate) fn open_final(
        &self,
        key: &LocalFinalObjectKeyV1,
    ) -> Result<OwnedFd, LocalArtifactFileError> {
        let parent = self.final_parent(key)?;
        open_managed_file(&parent, key.file_name(), self.inner.filesystem_device)
    }

    pub(crate) fn sync_file(fd: &OwnedFd) -> Result<(), LocalArtifactFileError> {
        fsync(fd).map_err(|errno| io_error(LocalFileOperation::SyncFile, errno))
    }

    #[allow(dead_code)] // exercised by the Local adapter's filesystem contract tests
    pub(crate) fn finalize_staging(
        &self,
        staging: &LocalStagingKeyV1,
        final_key: &LocalFinalObjectKeyV1,
    ) -> Result<LocalArtifactFinalization, LocalArtifactFileError> {
        let finalization = self.rename_staging_noreplace(staging, final_key)?;
        if finalization == LocalArtifactFinalization::Created {
            self.sync_finalization_parents(staging, final_key)?;
        }
        Ok(finalization)
    }

    pub(super) fn rename_staging_noreplace(
        &self,
        staging: &LocalStagingKeyV1,
        final_key: &LocalFinalObjectKeyV1,
    ) -> Result<LocalArtifactFinalization, LocalArtifactFileError> {
        if staging.request_id() != final_key.request_id()
            || staging.artifact_kind() != final_key.artifact_kind()
        {
            return Err(LocalArtifactFileError::KeyIdentityMismatch);
        }
        if !cfg!(target_os = "linux") {
            return Err(LocalArtifactFileError::UnsupportedPlatform);
        }
        let staging_parent = self.staging_parent(staging)?;
        let final_parent = self.final_parent(final_key)?;
        match renameat_with(
            &staging_parent,
            staging.file_name(),
            &final_parent,
            final_key.file_name(),
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => Ok(LocalArtifactFinalization::Created),
            Err(Errno::EXIST) => Ok(LocalArtifactFinalization::FinalAlreadyExists),
            Err(errno) => Err(io_error(LocalFileOperation::Finalize, errno)),
        }
    }

    pub(super) fn sync_finalization_parents(
        &self,
        staging: &LocalStagingKeyV1,
        final_key: &LocalFinalObjectKeyV1,
    ) -> Result<(), LocalArtifactFileError> {
        if staging.request_id() != final_key.request_id()
            || staging.artifact_kind() != final_key.artifact_kind()
        {
            return Err(LocalArtifactFileError::KeyIdentityMismatch);
        }
        let staging_parent = self.staging_parent(staging)?;
        let final_parent = self.final_parent(final_key)?;
        fsync(&final_parent).map_err(|errno| io_error(LocalFileOperation::SyncDirectory, errno))?;
        fsync(&staging_parent).map_err(|errno| io_error(LocalFileOperation::SyncDirectory, errno))
    }

    pub(crate) fn remove_staging(
        &self,
        key: &LocalStagingKeyV1,
    ) -> Result<(), LocalArtifactFileError> {
        let parent = self.staging_parent(key)?;
        unlinkat(&parent, key.file_name(), AtFlags::empty())
            .map_err(|errno| io_error(LocalFileOperation::RemoveStaging, errno))?;
        fsync(&parent).map_err(|errno| io_error(LocalFileOperation::SyncDirectory, errno))
    }

    pub(crate) fn remove_final(
        &self,
        key: &LocalFinalObjectKeyV1,
    ) -> Result<(), LocalArtifactFileError> {
        let parent = self.final_parent(key)?;
        unlinkat(&parent, key.file_name(), AtFlags::empty())
            .map_err(|errno| io_error(LocalFileOperation::RemoveFinal, errno))?;
        fsync(&parent).map_err(|errno| io_error(LocalFileOperation::SyncDirectory, errno))
    }

    fn staging_parent(&self, key: &LocalStagingKeyV1) -> Result<OwnedFd, LocalArtifactFileError> {
        self.managed_directory(&self.inner.staging_v1, key.request_id_component())
    }

    fn final_parent(&self, key: &LocalFinalObjectKeyV1) -> Result<OwnedFd, LocalArtifactFileError> {
        let first = self.managed_directory(&self.inner.objects_v1, key.first_shard())?;
        let second = self.managed_directory(&first, key.second_shard())?;
        self.managed_directory(&second, key.request_id_component())
    }

    fn managed_directory(
        &self,
        parent: &OwnedFd,
        component: &str,
    ) -> Result<OwnedFd, LocalArtifactFileError> {
        let directory =
            open_or_create_directory(parent, OsStr::new(component), RootEntry::ArtifactDirectory)?;
        let stat = validate_directory(&directory, RootEntry::ArtifactDirectory)?;
        validate_same_filesystem(self.inner.filesystem_device, stat.st_dev)?;
        Ok(directory)
    }
}

fn open_managed_file(
    parent: &OwnedFd,
    file_name: &str,
    filesystem_device: u64,
) -> Result<OwnedFd, LocalArtifactFileError> {
    let fd = openat(
        parent,
        file_name,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|errno| {
        if errno == Errno::LOOP {
            LocalArtifactFileError::ManagedFileTypeInvalid
        } else if errno == Errno::NOENT {
            LocalArtifactFileError::NotFound
        } else {
            io_error(LocalFileOperation::Open, errno)
        }
    })?;
    validate_file(&fd, filesystem_device)?;
    Ok(fd)
}

fn validate_file(fd: &OwnedFd, filesystem_device: u64) -> Result<(), LocalArtifactFileError> {
    let stat = fstat(fd).map_err(|errno| io_error(LocalFileOperation::Inspect, errno))?;
    if !FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err(LocalArtifactFileError::ManagedFileTypeInvalid);
    }
    if stat.st_mode & 0o777 != FILE_MODE {
        return Err(LocalArtifactFileError::ManagedFilePermissionInvalid);
    }
    validate_same_filesystem(filesystem_device, stat.st_dev)?;
    Ok(())
}

fn io_error(operation: LocalFileOperation, errno: Errno) -> LocalArtifactFileError {
    LocalArtifactFileError::Io { operation, errno }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalArtifactFinalization {
    Created,
    FinalAlreadyExists,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalFileOperation {
    CreateStaging,
    Open,
    Inspect,
    SyncFile,
    SyncDirectory,
    Finalize,
    RemoveStaging,
    RemoveFinal,
}

#[derive(Debug, Error)]
pub(crate) enum LocalArtifactFileError {
    #[error("Local Artifact storage is unsupported on this platform")]
    UnsupportedPlatform,
    #[error("Local Artifact staging file already exists")]
    StagingAlreadyExists,
    #[error("Local Artifact file was not found")]
    NotFound,
    #[error("Local Artifact managed file type is invalid")]
    ManagedFileTypeInvalid,
    #[error("Local Artifact managed file permissions are invalid")]
    ManagedFilePermissionInvalid,
    #[error("Local Artifact staging and final key identities differ")]
    KeyIdentityMismatch,
    #[error("Local Artifact Root layout is invalid")]
    Root(#[from] LocalArtifactRootError),
    #[error("Local Artifact file operation failed")]
    Io {
        operation: LocalFileOperation,
        errno: Errno,
    },
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::Read,
        os::fd::OwnedFd,
        os::unix::fs::{PermissionsExt, symlink},
    };

    use crate::service::{artifact::ArtifactKindV2, request_evidence::RequestRecordId};

    use super::*;
    use crate::service::artifact::local::{ArtifactStagingNonceV1, LocalArtifactRootPolicy};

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

    fn keys(nonce: u8) -> (LocalStagingKeyV1, LocalFinalObjectKeyV1) {
        let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
        (
            LocalStagingKeyV1::for_request(
                request_id.clone(),
                ArtifactKindV2::DownstreamRequest,
                ArtifactStagingNonceV1::from_bytes([nonce; 16]),
            ),
            LocalFinalObjectKeyV1::for_request(request_id, ArtifactKindV2::DownstreamRequest),
        )
    }

    fn write_fd(fd: OwnedFd, bytes: &[u8]) {
        let mut remaining = bytes;
        while !remaining.is_empty() {
            let written = rustix::io::write(&fd, remaining).unwrap();
            assert!(written > 0);
            remaining = &remaining[written..];
        }
        LocalArtifactRoot::sync_file(&fd).unwrap();
    }

    #[test]
    fn create_open_finalize_and_remove_are_typed_dirfd_relative_and_exact_mode() {
        let (_temp, root, root_path) = root_fixture();
        let (staging, final_key) = keys(0x11);
        let created = root.create_staging_new(&staging).unwrap().into_fd();
        write_fd(created, b"object");
        assert_eq!(
            fs::symlink_metadata(root_path.join(staging.relative_key()))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            root.finalize_staging(&staging, &final_key).unwrap(),
            LocalArtifactFinalization::Created
        );
        let mut final_file = fs::File::from(root.open_final(&final_key).unwrap());
        let mut bytes = Vec::new();
        final_file.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"object");
        assert!(!root_path.join(staging.relative_key()).exists());

        let (removable, _) = keys(0x22);
        write_fd(
            root.create_staging_new(&removable).unwrap().into_fd(),
            b"temp",
        );
        root.remove_staging(&removable).unwrap();
        assert!(!root_path.join(removable.relative_key()).exists());
    }

    #[test]
    fn no_replace_finalize_preserves_existing_final_and_new_staging() {
        let (_temp, root, root_path) = root_fixture();
        let (first_staging, final_key) = keys(0x33);
        write_fd(
            root.create_staging_new(&first_staging).unwrap().into_fd(),
            b"first",
        );
        root.finalize_staging(&first_staging, &final_key).unwrap();

        let (second_staging, _) = keys(0x44);
        write_fd(
            root.create_staging_new(&second_staging).unwrap().into_fd(),
            b"second",
        );
        assert_eq!(
            root.finalize_staging(&second_staging, &final_key).unwrap(),
            LocalArtifactFinalization::FinalAlreadyExists
        );
        assert!(root_path.join(second_staging.relative_key()).exists());
        let mut bytes = Vec::new();
        fs::File::from(root.open_final(&final_key).unwrap())
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, b"first");
    }

    #[test]
    fn symlink_and_permission_substitution_fail_closed() {
        let (_temp, root, root_path) = root_fixture();
        let (staging, _) = keys(0x55);
        let request_dir = root_path.join("staging/v1").join(REQUEST_ID);
        fs::create_dir(&request_dir).unwrap();
        fs::set_permissions(&request_dir, fs::Permissions::from_mode(0o700)).unwrap();
        symlink(
            root_path.join("objects"),
            request_dir.join(staging.file_name()),
        )
        .unwrap();
        assert!(matches!(
            root.open_staging(&staging),
            Err(LocalArtifactFileError::ManagedFileTypeInvalid)
        ));
        fs::remove_file(request_dir.join(staging.file_name())).unwrap();
        fs::write(request_dir.join(staging.file_name()), b"unsafe-mode").unwrap();
        fs::set_permissions(
            request_dir.join(staging.file_name()),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert!(matches!(
            root.open_staging(&staging),
            Err(LocalArtifactFileError::ManagedFilePermissionInvalid)
        ));
        fs::set_permissions(&request_dir, fs::Permissions::from_mode(0o755)).unwrap();
        let (other_staging, _) = keys(0x56);
        assert!(matches!(
            root.create_staging_new(&other_staging),
            Err(LocalArtifactFileError::Root(
                LocalArtifactRootError::DirectoryPermissionInvalid { .. }
            ))
        ));
    }

    #[test]
    fn mismatched_typed_keys_cannot_be_finalized() {
        let (_temp, root, _root_path) = root_fixture();
        let (staging, _) = keys(0x66);
        let other = LocalFinalObjectKeyV1::for_request(
            staging.request_id().clone(),
            ArtifactKindV2::UpstreamRequest,
        );
        assert!(matches!(
            root.finalize_staging(&staging, &other),
            Err(LocalArtifactFileError::KeyIdentityMismatch)
        ));
    }
}
