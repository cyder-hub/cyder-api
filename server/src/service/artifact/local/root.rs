use std::{
    ffi::{OsStr, OsString},
    fmt,
    os::fd::OwnedFd,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use rustix::{
    fs::{Dir, FileType, Mode, OFlags, fstat, fsync, mkdirat, open, openat},
    io::Errno,
};
use thiserror::Error;

pub(crate) const LOCAL_ARTIFACT_ROOT_MARKER_NAME: &str = ".cyder-request-artifact-root-v1";
pub(crate) const LOCAL_ARTIFACT_ROOT_MARKER_CONTENT: &[u8] = b"cyder-request-artifact-root:v1\n";

const DIRECTORY_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;

#[derive(Clone)]
pub(crate) struct LocalArtifactRoot {
    pub(super) inner: Arc<LocalArtifactRootInner>,
}

pub(super) struct LocalArtifactRootInner {
    pub(super) root: OwnedFd,
    pub(super) objects_v1: OwnedFd,
    pub(super) staging_v1: OwnedFd,
    pub(super) filesystem_device: u64,
    unknown_root_entries: usize,
}

impl LocalArtifactRoot {
    pub(crate) fn bootstrap(
        policy: &LocalArtifactRootPolicy,
    ) -> Result<Self, LocalArtifactRootError> {
        if !cfg!(target_os = "linux") {
            return Err(LocalArtifactRootError::UnsupportedPlatform);
        }
        validate_root_path(policy)?;
        let (parent, root_name) = open_absolute_parent(&policy.root)?;
        let root = open_or_create_directory(&parent, &root_name, RootEntry::Root)?;
        let root_stat = validate_directory(&root, RootEntry::Root)?;
        let filesystem_device = root_stat.st_dev;

        let root_entries = directory_entry_names(&root)?;
        let root_is_empty = root_entries.is_empty();
        let marker_exists = root_entries
            .iter()
            .any(|name| name == OsStr::new(LOCAL_ARTIFACT_ROOT_MARKER_NAME));
        if !root_is_empty && !marker_exists {
            return Err(LocalArtifactRootError::MarkerMissingForNonEmptyRoot);
        }
        if marker_exists {
            validate_marker(&root, filesystem_device)?;
        } else {
            create_marker(&root, filesystem_device)?;
        }

        let objects = open_or_create_directory(&root, OsStr::new("objects"), RootEntry::Objects)?;
        validate_same_filesystem(
            filesystem_device,
            validate_directory(&objects, RootEntry::Objects)?.st_dev,
        )?;
        let objects_v1 =
            open_or_create_directory(&objects, OsStr::new("v1"), RootEntry::ObjectsV1)?;
        validate_same_filesystem(
            filesystem_device,
            validate_directory(&objects_v1, RootEntry::ObjectsV1)?.st_dev,
        )?;

        let staging = open_or_create_directory(&root, OsStr::new("staging"), RootEntry::Staging)?;
        validate_same_filesystem(
            filesystem_device,
            validate_directory(&staging, RootEntry::Staging)?.st_dev,
        )?;
        let staging_v1 =
            open_or_create_directory(&staging, OsStr::new("v1"), RootEntry::StagingV1)?;
        validate_same_filesystem(
            filesystem_device,
            validate_directory(&staging_v1, RootEntry::StagingV1)?.st_dev,
        )?;

        fsync(&root).map_err(|errno| io_error(LocalFsOperation::SyncDirectory, errno))?;
        let unknown_root_entries = root_entries
            .iter()
            .filter(|name| {
                name.as_os_str() != OsStr::new(LOCAL_ARTIFACT_ROOT_MARKER_NAME)
                    && name.as_os_str() != OsStr::new("objects")
                    && name.as_os_str() != OsStr::new("staging")
            })
            .count();

        Ok(Self {
            inner: Arc::new(LocalArtifactRootInner {
                root,
                objects_v1,
                staging_v1,
                filesystem_device,
                unknown_root_entries,
            }),
        })
    }

    pub(crate) fn unknown_root_entries(&self) -> usize {
        self.inner.unknown_root_entries
    }
}

impl fmt::Debug for LocalArtifactRoot {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalArtifactRoot")
            .field("unknown_root_entries", &self.unknown_root_entries())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LocalArtifactRootPolicy {
    root: PathBuf,
    data_dir: PathBuf,
    config_dir: PathBuf,
    db_dir: PathBuf,
    repository_root: PathBuf,
    home_dir: Option<PathBuf>,
}

impl LocalArtifactRootPolicy {
    pub(crate) fn new(
        root: impl Into<PathBuf>,
        data_dir: impl Into<PathBuf>,
        config_dir: impl Into<PathBuf>,
        db_dir: impl Into<PathBuf>,
        repository_root: impl Into<PathBuf>,
        home_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            root: root.into(),
            data_dir: data_dir.into(),
            config_dir: config_dir.into(),
            db_dir: db_dir.into(),
            repository_root: repository_root.into(),
            home_dir,
        }
    }

    #[cfg(not(test))]
    pub(crate) fn for_current_process(
        root: impl Into<PathBuf>,
        data_dir: impl Into<PathBuf>,
        config_dir: impl Into<PathBuf>,
        db_dir: impl Into<PathBuf>,
    ) -> Self {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let repository_root = manifest_dir.parent().unwrap_or(manifest_dir).to_path_buf();
        Self::new(
            root,
            data_dir,
            config_dir,
            db_dir,
            repository_root,
            std::env::var_os("HOME").map(PathBuf::from),
        )
    }
}

impl fmt::Debug for LocalArtifactRootPolicy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalArtifactRootPolicy")
            .finish_non_exhaustive()
    }
}

fn validate_root_path(policy: &LocalArtifactRootPolicy) -> Result<(), LocalArtifactRootError> {
    let components = strict_absolute_components(&policy.root)?;
    if components.is_empty() {
        return Err(LocalArtifactRootError::UnsafeRoot);
    }
    for forbidden in [
        Some(policy.data_dir.as_path()),
        Some(policy.config_dir.as_path()),
        Some(policy.db_dir.as_path()),
        Some(policy.repository_root.as_path()),
        policy.home_dir.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if strict_absolute_components(forbidden).is_ok() && policy.root == forbidden {
            return Err(LocalArtifactRootError::UnsafeRoot);
        }
    }
    Ok(())
}

fn strict_absolute_components(path: &Path) -> Result<Vec<OsString>, LocalArtifactRootError> {
    if !path.is_absolute() {
        return Err(LocalArtifactRootError::RootNotAbsolute);
    }
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(value) => components.push(value.to_os_string()),
            Component::Prefix(_) | Component::CurDir | Component::ParentDir => {
                return Err(LocalArtifactRootError::RootPathAmbiguous);
            }
        }
    }
    Ok(components)
}

fn open_absolute_parent(path: &Path) -> Result<(OwnedFd, OsString), LocalArtifactRootError> {
    let mut components = strict_absolute_components(path)?;
    let root_name = components.pop().ok_or(LocalArtifactRootError::UnsafeRoot)?;
    let mut current = open(
        "/",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|errno| io_error(LocalFsOperation::OpenRootAncestor, errno))?;
    for component in components {
        current = openat(
            &current,
            component,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(|errno| io_error(LocalFsOperation::OpenRootAncestor, errno))?;
    }
    Ok((current, root_name))
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum RootEntry {
    Root,
    Objects,
    ObjectsV1,
    Staging,
    StagingV1,
    ArtifactDirectory,
}

pub(super) fn open_or_create_directory(
    parent: &OwnedFd,
    name: &OsStr,
    entry: RootEntry,
) -> Result<OwnedFd, LocalArtifactRootError> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    match openat(parent, name, flags, Mode::empty()) {
        Ok(fd) => Ok(fd),
        Err(Errno::NOENT) => {
            mkdirat(parent, name, Mode::from_raw_mode(DIRECTORY_MODE))
                .or_else(|errno| {
                    if errno == Errno::EXIST {
                        Ok(())
                    } else {
                        Err(errno)
                    }
                })
                .map_err(|errno| io_error(LocalFsOperation::CreateDirectory, errno))?;
            let fd = openat(parent, name, flags, Mode::empty())
                .map_err(|errno| io_error(LocalFsOperation::OpenDirectory, errno))?;
            let stat =
                fstat(&fd).map_err(|errno| io_error(LocalFsOperation::InspectDirectory, errno))?;
            if permission_bits(stat.st_mode) != DIRECTORY_MODE {
                return Err(LocalArtifactRootError::DirectoryPermissionInvalid { entry });
            }
            fsync(parent).map_err(|errno| io_error(LocalFsOperation::SyncDirectory, errno))?;
            Ok(fd)
        }
        Err(errno) if errno == Errno::LOOP || errno == Errno::NOTDIR => {
            Err(LocalArtifactRootError::ManagedEntryTypeInvalid { entry })
        }
        Err(errno) => Err(io_error(LocalFsOperation::OpenDirectory, errno)),
    }
}

pub(super) fn validate_directory(
    fd: &OwnedFd,
    entry: RootEntry,
) -> Result<rustix::fs::Stat, LocalArtifactRootError> {
    let stat = fstat(fd).map_err(|errno| io_error(LocalFsOperation::InspectDirectory, errno))?;
    if !FileType::from_raw_mode(stat.st_mode).is_dir() {
        return Err(LocalArtifactRootError::ManagedEntryTypeInvalid { entry });
    }
    if permission_bits(stat.st_mode) != DIRECTORY_MODE {
        return Err(LocalArtifactRootError::DirectoryPermissionInvalid { entry });
    }
    Ok(stat)
}

pub(super) fn validate_same_filesystem(
    root_device: u64,
    child_device: u64,
) -> Result<(), LocalArtifactRootError> {
    if root_device == child_device {
        Ok(())
    } else {
        Err(LocalArtifactRootError::CrossFilesystemLayout)
    }
}

fn directory_entry_names(fd: &OwnedFd) -> Result<Vec<OsString>, LocalArtifactRootError> {
    use std::os::unix::ffi::OsStrExt;

    let directory =
        Dir::read_from(fd).map_err(|errno| io_error(LocalFsOperation::ReadDirectory, errno))?;
    let mut names = Vec::new();
    for entry in directory {
        let entry = entry.map_err(|errno| io_error(LocalFsOperation::ReadDirectory, errno))?;
        let bytes = entry.file_name().to_bytes();
        if bytes != b"." && bytes != b".." {
            names.push(OsStr::from_bytes(bytes).to_os_string());
        }
    }
    Ok(names)
}

fn validate_marker(root: &OwnedFd, filesystem_device: u64) -> Result<(), LocalArtifactRootError> {
    let marker = openat(
        root,
        LOCAL_ARTIFACT_ROOT_MARKER_NAME,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|errno| {
        if errno == Errno::LOOP {
            LocalArtifactRootError::MarkerTypeInvalid
        } else {
            io_error(LocalFsOperation::OpenMarker, errno)
        }
    })?;
    validate_managed_file(&marker, filesystem_device, true)?;
    let mut bytes = [0_u8; LOCAL_ARTIFACT_ROOT_MARKER_CONTENT.len() + 1];
    let mut used = 0;
    loop {
        if used == bytes.len() {
            return Err(LocalArtifactRootError::MarkerContentInvalid);
        }
        match rustix::io::read(&marker, &mut bytes[used..]) {
            Ok(0) => break,
            Ok(read) => used += read,
            Err(Errno::INTR) => {}
            Err(errno) => return Err(io_error(LocalFsOperation::ReadMarker, errno)),
        }
    }
    if &bytes[..used] != LOCAL_ARTIFACT_ROOT_MARKER_CONTENT {
        return Err(LocalArtifactRootError::MarkerContentInvalid);
    }
    Ok(())
}

fn create_marker(root: &OwnedFd, filesystem_device: u64) -> Result<(), LocalArtifactRootError> {
    let marker = openat(
        root,
        LOCAL_ARTIFACT_ROOT_MARKER_NAME,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::from_raw_mode(FILE_MODE),
    )
    .map_err(|errno| io_error(LocalFsOperation::CreateMarker, errno))?;
    validate_managed_file(&marker, filesystem_device, true)?;
    let mut remaining = LOCAL_ARTIFACT_ROOT_MARKER_CONTENT;
    while !remaining.is_empty() {
        match rustix::io::write(&marker, remaining) {
            Ok(0) => return Err(io_error(LocalFsOperation::WriteMarker, Errno::IO)),
            Ok(written) => remaining = &remaining[written..],
            Err(Errno::INTR) => {}
            Err(errno) => return Err(io_error(LocalFsOperation::WriteMarker, errno)),
        }
    }
    fsync(&marker).map_err(|errno| io_error(LocalFsOperation::SyncMarker, errno))?;
    fsync(root).map_err(|errno| io_error(LocalFsOperation::SyncDirectory, errno))?;
    Ok(())
}

pub(super) fn validate_managed_file(
    fd: &OwnedFd,
    filesystem_device: u64,
    require_exact_permissions: bool,
) -> Result<rustix::fs::Stat, LocalArtifactRootError> {
    let stat = fstat(fd).map_err(|errno| io_error(LocalFsOperation::InspectFile, errno))?;
    if !FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err(LocalArtifactRootError::MarkerTypeInvalid);
    }
    validate_same_filesystem(filesystem_device, stat.st_dev)?;
    if require_exact_permissions && permission_bits(stat.st_mode) != FILE_MODE {
        return Err(LocalArtifactRootError::FilePermissionInvalid);
    }
    Ok(stat)
}

fn permission_bits(mode: u32) -> u32 {
    mode & 0o777
}

fn io_error(operation: LocalFsOperation, errno: Errno) -> LocalArtifactRootError {
    LocalArtifactRootError::Io { operation, errno }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalFsOperation {
    OpenRootAncestor,
    OpenDirectory,
    CreateDirectory,
    InspectDirectory,
    ReadDirectory,
    OpenMarker,
    CreateMarker,
    ReadMarker,
    WriteMarker,
    SyncMarker,
    SyncDirectory,
    InspectFile,
}

#[derive(Debug, Error)]
pub(crate) enum LocalArtifactRootError {
    #[error("Local Artifact storage is unsupported on this platform")]
    UnsupportedPlatform,
    #[error("Local Artifact Root must be absolute")]
    RootNotAbsolute,
    #[error("Local Artifact Root contains ambiguous path components")]
    RootPathAmbiguous,
    #[error("Local Artifact Root targets a prohibited directory")]
    UnsafeRoot,
    #[error("non-empty Local Artifact Root is missing its ownership marker")]
    MarkerMissingForNonEmptyRoot,
    #[error("Local Artifact Root marker content or version is invalid")]
    MarkerContentInvalid,
    #[error("Local Artifact Root marker is not a regular nofollow file")]
    MarkerTypeInvalid,
    #[error("Local Artifact managed directory type is invalid")]
    ManagedEntryTypeInvalid { entry: RootEntry },
    #[error("Local Artifact managed directory permissions are invalid")]
    DirectoryPermissionInvalid { entry: RootEntry },
    #[error("Local Artifact managed file permissions are invalid")]
    FilePermissionInvalid,
    #[error("Local Artifact managed layout crosses filesystem boundaries")]
    CrossFilesystemLayout,
    #[error("Local Artifact filesystem operation failed")]
    Io {
        operation: LocalFsOperation,
        errno: Errno,
    },
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use super::*;

    fn policy(temp: &tempfile::TempDir, root: PathBuf) -> LocalArtifactRootPolicy {
        LocalArtifactRootPolicy::new(
            root,
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("db"),
            temp.path().join("repo"),
            Some(temp.path().join("home")),
        )
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn new_and_existing_empty_roots_create_the_exact_owned_layout() {
        for precreate in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root_path = temp.path().join(if precreate { "existing" } else { "new" });
            if precreate {
                fs::create_dir(&root_path).unwrap();
                fs::set_permissions(&root_path, fs::Permissions::from_mode(0o700)).unwrap();
            }
            let root = LocalArtifactRoot::bootstrap(&policy(&temp, root_path.clone())).unwrap();
            assert_eq!(root.unknown_root_entries(), 0);
            assert_eq!(
                fs::read(root_path.join(LOCAL_ARTIFACT_ROOT_MARKER_NAME)).unwrap(),
                LOCAL_ARTIFACT_ROOT_MARKER_CONTENT
            );
            for directory in [
                root_path.clone(),
                root_path.join("objects"),
                root_path.join("objects/v1"),
                root_path.join("staging"),
                root_path.join("staging/v1"),
            ] {
                assert_eq!(mode(&directory), 0o700);
            }
            assert_eq!(
                mode(&root_path.join(LOCAL_ARTIFACT_ROOT_MARKER_NAME)),
                0o600
            );
        }
    }

    #[test]
    fn nonempty_unowned_and_wrong_marker_roots_fail_without_modifying_unknown_content() {
        let temp = tempfile::tempdir().unwrap();
        let root_path = temp.path().join("artifacts");
        fs::create_dir(&root_path).unwrap();
        fs::set_permissions(&root_path, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(root_path.join("keep.me"), b"do-not-touch").unwrap();
        assert!(matches!(
            LocalArtifactRoot::bootstrap(&policy(&temp, root_path.clone())),
            Err(LocalArtifactRootError::MarkerMissingForNonEmptyRoot)
        ));
        assert_eq!(
            fs::read(root_path.join("keep.me")).unwrap(),
            b"do-not-touch"
        );

        fs::write(
            root_path.join(LOCAL_ARTIFACT_ROOT_MARKER_NAME),
            b"cyder-request-artifact-root:v2\n",
        )
        .unwrap();
        fs::set_permissions(
            root_path.join(LOCAL_ARTIFACT_ROOT_MARKER_NAME),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        assert!(matches!(
            LocalArtifactRoot::bootstrap(&policy(&temp, root_path)),
            Err(LocalArtifactRootError::MarkerContentInvalid)
        ));
    }

    #[test]
    fn owned_root_preserves_and_reports_unknown_entries() {
        let temp = tempfile::tempdir().unwrap();
        let root_path = temp.path().join("artifacts");
        LocalArtifactRoot::bootstrap(&policy(&temp, root_path.clone())).unwrap();
        fs::write(root_path.join("unknown"), b"preserve").unwrap();
        let root = LocalArtifactRoot::bootstrap(&policy(&temp, root_path.clone())).unwrap();
        assert_eq!(root.unknown_root_entries(), 1);
        assert_eq!(fs::read(root_path.join("unknown")).unwrap(), b"preserve");
    }

    #[test]
    fn absolute_dangerous_ambiguous_and_relative_roots_fail_closed() {
        let temp = tempfile::tempdir().unwrap();
        let forbidden = [
            temp.path().join("data"),
            temp.path().join("config"),
            temp.path().join("db"),
            temp.path().join("repo"),
            temp.path().join("home"),
        ];
        for root in forbidden {
            assert!(matches!(
                LocalArtifactRoot::bootstrap(&policy(&temp, root)),
                Err(LocalArtifactRootError::UnsafeRoot)
            ));
        }
        assert!(matches!(
            LocalArtifactRoot::bootstrap(&policy(&temp, PathBuf::from("relative"))),
            Err(LocalArtifactRootError::RootNotAbsolute)
        ));
        assert!(matches!(
            LocalArtifactRoot::bootstrap(&policy(&temp, temp.path().join("parent/../ambiguous"),)),
            Err(LocalArtifactRootError::RootPathAmbiguous)
        ));
        assert!(matches!(
            LocalArtifactRoot::bootstrap(&LocalArtifactRootPolicy::new(
                "/",
                temp.path().join("data"),
                temp.path().join("config"),
                temp.path().join("db"),
                temp.path().join("repo"),
                None,
            )),
            Err(LocalArtifactRootError::UnsafeRoot)
        ));
    }

    #[test]
    fn symlinks_wrong_types_and_permissions_are_rejected() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).unwrap();
        let root_link = temp.path().join("root-link");
        symlink(&target, &root_link).unwrap();
        assert!(LocalArtifactRoot::bootstrap(&policy(&temp, root_link)).is_err());

        let root_path = temp.path().join("wrong-permission");
        fs::create_dir(&root_path).unwrap();
        fs::set_permissions(&root_path, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            LocalArtifactRoot::bootstrap(&policy(&temp, root_path)),
            Err(LocalArtifactRootError::DirectoryPermissionInvalid { .. })
        ));

        let child_root = temp.path().join("child-link");
        LocalArtifactRoot::bootstrap(&policy(&temp, child_root.clone())).unwrap();
        fs::remove_dir_all(child_root.join("objects")).unwrap();
        symlink(&target, child_root.join("objects")).unwrap();
        assert!(LocalArtifactRoot::bootstrap(&policy(&temp, child_root)).is_err());
    }

    #[test]
    fn marker_and_managed_entry_substitution_are_rejected() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let root_path = temp.path().join("marker-mode");
        LocalArtifactRoot::bootstrap(&policy(&temp, root_path.clone())).unwrap();
        fs::set_permissions(
            root_path.join(LOCAL_ARTIFACT_ROOT_MARKER_NAME),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        assert!(matches!(
            LocalArtifactRoot::bootstrap(&policy(&temp, root_path)),
            Err(LocalArtifactRootError::FilePermissionInvalid)
        ));

        let symlink_root = temp.path().join("marker-link");
        LocalArtifactRoot::bootstrap(&policy(&temp, symlink_root.clone())).unwrap();
        fs::remove_file(symlink_root.join(LOCAL_ARTIFACT_ROOT_MARKER_NAME)).unwrap();
        symlink(
            temp.path().join("outside-marker"),
            symlink_root.join(LOCAL_ARTIFACT_ROOT_MARKER_NAME),
        )
        .unwrap();
        assert!(LocalArtifactRoot::bootstrap(&policy(&temp, symlink_root)).is_err());

        let wrong_type_root = temp.path().join("wrong-type");
        LocalArtifactRoot::bootstrap(&policy(&temp, wrong_type_root.clone())).unwrap();
        fs::remove_dir_all(wrong_type_root.join("staging")).unwrap();
        fs::write(wrong_type_root.join("staging"), b"not-a-directory").unwrap();
        assert!(LocalArtifactRoot::bootstrap(&policy(&temp, wrong_type_root)).is_err());
    }

    #[test]
    fn same_filesystem_guard_is_explicit_and_debug_never_exposes_root() {
        assert!(validate_same_filesystem(7, 7).is_ok());
        assert!(matches!(
            validate_same_filesystem(7, 8),
            Err(LocalArtifactRootError::CrossFilesystemLayout)
        ));
        let temp = tempfile::tempdir().unwrap();
        let root_path = temp.path().join("safe-root");
        let policy_value = policy(&temp, root_path.clone());
        let root = LocalArtifactRoot::bootstrap(&policy_value).unwrap();
        assert!(!format!("{policy_value:?}{root:?}").contains(root_path.to_str().unwrap()));
        let unsafe_path = temp.path().join("data");
        let error = LocalArtifactRoot::bootstrap(&policy(&temp, unsafe_path.clone())).unwrap_err();
        assert!(!format!("{error:?}").contains(unsafe_path.to_str().unwrap()));
    }

    #[test]
    fn production_local_adapter_uses_only_safe_rustix_path_primitives() {
        let root_source = include_str!("root.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        let file_source = include_str!("file.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        let production = format!("{root_source}\n{file_source}");
        assert!(production.contains("rustix"));
        assert!(production.contains("OFlags::NOFOLLOW"));
        assert!(production.contains("RenameFlags::NOREPLACE"));
        assert!(!production.contains("canonicalize"));
        assert!(!production.contains("std::fs"));
        assert!(!production.contains("unsafe"));
        assert!(include_str!("../../../../Cargo.toml").contains("rustix ="));
    }
}
