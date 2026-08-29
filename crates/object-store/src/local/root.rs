use std::{
    ffi::{OsStr, OsString},
    os::fd::OwnedFd,
    path::{Component, Path},
    sync::Arc,
};

use rustix::{
    fs::{
        AtFlags, Dir, FileType, Mode, OFlags, RenameFlags, Stat, fstat, fstatvfs, fsync, mkdirat,
        open, openat, renameat_with, unlinkat,
    },
    io::{Errno, dup},
};

use crate::{
    NamespaceMarker, ObjectCapacity, ObjectKey, ObjectMetadata, ObjectWriteCondition,
    ObjectWriteSpec, StagingObjectKey,
};

const DIRECTORY_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;

#[derive(Clone)]
pub(super) struct LocalRoot {
    inner: Arc<LocalRootInner>,
}

struct LocalRootInner {
    root: OwnedFd,
    filesystem_device: u64,
    unknown_root_entries: usize,
}

impl LocalRoot {
    pub(super) fn bootstrap(
        root_path: &Path,
        marker: &NamespaceMarker,
    ) -> Result<(Self, bool), LocalFailure> {
        if !cfg!(target_os = "linux") {
            return Err(LocalFailure::UnsupportedPlatform);
        }
        let (parent, root_name) = open_absolute_parent(root_path)?;
        let root = open_or_create_directory(&parent, &root_name, ManagedEntry::Root)?;
        let root_stat = validate_directory(&root, ManagedEntry::Root)?;
        let filesystem_device = root_stat.st_dev;

        let root_entries = directory_entry_names(&root)?;
        let root_is_empty = root_entries.is_empty();
        let marker_exists = root_entries
            .iter()
            .any(|name| name == OsStr::new(marker.name()));
        if !root_is_empty && !marker_exists {
            return Err(LocalFailure::MarkerMissingForNonEmptyRoot);
        }
        if marker_exists {
            validate_marker(&root, filesystem_device, marker)?;
        } else {
            create_marker(&root, filesystem_device, marker)?;
        }

        for (parent_name, version_entry) in [
            ("objects", ManagedEntry::ObjectsV1),
            ("staging", ManagedEntry::StagingV1),
        ] {
            let parent = open_or_create_directory(
                &root,
                OsStr::new(parent_name),
                if parent_name == "objects" {
                    ManagedEntry::Objects
                } else {
                    ManagedEntry::Staging
                },
            )?;
            validate_same_filesystem(
                filesystem_device,
                validate_directory(
                    &parent,
                    if parent_name == "objects" {
                        ManagedEntry::Objects
                    } else {
                        ManagedEntry::Staging
                    },
                )?
                .st_dev,
            )?;
            let version = open_or_create_directory(&parent, OsStr::new("v1"), version_entry)?;
            validate_same_filesystem(
                filesystem_device,
                validate_directory(&version, version_entry)?.st_dev,
            )?;
        }

        fsync(&root).map_err(|_| LocalFailure::Io)?;
        let unknown_root_entries = root_entries
            .iter()
            .filter(|name| {
                name.as_os_str() != OsStr::new(marker.name())
                    && name.as_os_str() != OsStr::new("objects")
                    && name.as_os_str() != OsStr::new("staging")
            })
            .count();

        Ok((
            Self {
                inner: Arc::new(LocalRootInner {
                    root,
                    filesystem_device,
                    unknown_root_entries,
                }),
            },
            !marker_exists,
        ))
    }

    pub(super) fn unknown_root_entries(&self) -> usize {
        self.inner.unknown_root_entries
    }

    pub(super) fn capacity(&self) -> Result<ObjectCapacity, LocalFailure> {
        let stat = fstatvfs(&self.inner.root).map_err(|_| LocalFailure::Capacity)?;
        let fragment_size = u64::try_from(stat.f_frsize).map_err(|_| LocalFailure::Capacity)?;
        let total_blocks = u64::try_from(stat.f_blocks).map_err(|_| LocalFailure::Capacity)?;
        let available_blocks = u64::try_from(stat.f_bavail).map_err(|_| LocalFailure::Capacity)?;
        Ok(ObjectCapacity {
            total_bytes: fragment_size
                .checked_mul(total_blocks)
                .ok_or(LocalFailure::Capacity)?,
            available_bytes: fragment_size
                .checked_mul(available_blocks)
                .ok_or(LocalFailure::Capacity)?,
        })
    }

    pub(super) fn head_object(&self, key: &ObjectKey) -> Result<ObjectMetadata, LocalFailure> {
        let fd = self.open_object(key)?;
        metadata(&fd, self.inner.filesystem_device)
    }

    pub(super) fn open_object(&self, key: &ObjectKey) -> Result<OwnedFd, LocalFailure> {
        let (parent, file_name) = self.object_parent(key, false)?;
        open_managed_file(&parent, &file_name, self.inner.filesystem_device)
    }

    pub(super) fn create_staging(&self, spec: &ObjectWriteSpec) -> Result<OwnedFd, LocalFailure> {
        if !matches!(spec.condition(), ObjectWriteCondition::IfAbsent) {
            return Err(LocalFailure::InvalidInput);
        }
        let staging_key = spec.staging_key().ok_or(LocalFailure::InvalidInput)?;
        validate_object_namespace(spec.key())?;
        let (parent, file_name) = self.staging_parent(staging_key, true)?;
        let fd = openat(
            &parent,
            &file_name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::from_raw_mode(FILE_MODE),
        )
        .map_err(|errno| {
            if errno == Errno::EXIST {
                LocalFailure::AlreadyExists
            } else {
                LocalFailure::Io
            }
        })?;
        validate_file(&fd, self.inner.filesystem_device)?;
        fsync(&parent).map_err(|_| LocalFailure::Io)?;
        Ok(fd)
    }

    pub(super) fn finish_write(
        &self,
        spec: &ObjectWriteSpec,
        fd: OwnedFd,
    ) -> Result<ObjectMetadata, LocalFailure> {
        fsync(&fd).map_err(|_| LocalFailure::Io)?;
        let staged = metadata(&fd, self.inner.filesystem_device)?;
        if spec
            .expected_size_bytes()
            .is_some_and(|expected| expected != staged.size_bytes)
        {
            return Err(LocalFailure::InvalidInput);
        }
        drop(fd);
        let staging_key = spec.staging_key().ok_or(LocalFailure::InvalidInput)?;
        let (staging_parent, staging_name) = self.staging_parent(staging_key, false)?;
        let (final_parent, final_name) = self.object_parent(spec.key(), true)?;
        match renameat_with(
            &staging_parent,
            &staging_name,
            &final_parent,
            &final_name,
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => {}
            Err(Errno::EXIST) => return Err(LocalFailure::AlreadyExists),
            Err(_) => return Err(LocalFailure::Io),
        }
        fsync(&final_parent).map_err(|_| LocalFailure::Io)?;
        fsync(&staging_parent).map_err(|_| LocalFailure::Io)?;
        let final_fd = open_managed_file(&final_parent, &final_name, self.inner.filesystem_device)?;
        metadata(&final_fd, self.inner.filesystem_device)
    }

    pub(super) fn remove_object(&self, key: &ObjectKey) -> Result<(), LocalFailure> {
        let (parent, file_name) = self.object_parent(key, false)?;
        remove_file(&parent, &file_name)?;
        fsync(&parent).map_err(|_| LocalFailure::Io)
    }

    pub(super) fn remove_staging(&self, key: &StagingObjectKey) -> Result<(), LocalFailure> {
        let (parent, file_name) = self.staging_parent(key, false)?;
        remove_file(&parent, &file_name)?;
        fsync(&parent).map_err(|_| LocalFailure::Io)
    }

    pub(super) fn namespace_base(&self, objects: bool) -> Result<OwnedFd, LocalFailure> {
        let namespace = if objects { "objects" } else { "staging" };
        let parent = open_existing_directory(
            &self.inner.root,
            OsStr::new(namespace),
            if objects {
                ManagedEntry::Objects
            } else {
                ManagedEntry::Staging
            },
        )?;
        validate_same_filesystem(
            self.inner.filesystem_device,
            validate_directory(
                &parent,
                if objects {
                    ManagedEntry::Objects
                } else {
                    ManagedEntry::Staging
                },
            )?
            .st_dev,
        )?;
        let version = open_existing_directory(
            &parent,
            OsStr::new("v1"),
            if objects {
                ManagedEntry::ObjectsV1
            } else {
                ManagedEntry::StagingV1
            },
        )?;
        validate_same_filesystem(
            self.inner.filesystem_device,
            validate_directory(
                &version,
                if objects {
                    ManagedEntry::ObjectsV1
                } else {
                    ManagedEntry::StagingV1
                },
            )?
            .st_dev,
        )?;
        Ok(version)
    }

    pub(super) fn filesystem_device(&self) -> u64 {
        self.inner.filesystem_device
    }

    fn object_parent(
        &self,
        key: &ObjectKey,
        create: bool,
    ) -> Result<(OwnedFd, OsString), LocalFailure> {
        let components = validate_object_namespace(key)?;
        self.open_parent(components, create)
    }

    fn staging_parent(
        &self,
        key: &StagingObjectKey,
        create: bool,
    ) -> Result<(OwnedFd, OsString), LocalFailure> {
        let components = validate_staging_namespace(key)?;
        self.open_parent(components, create)
    }

    fn open_parent(
        &self,
        components: Vec<&str>,
        create: bool,
    ) -> Result<(OwnedFd, OsString), LocalFailure> {
        let (file_name, directories) = components.split_last().ok_or(LocalFailure::InvalidInput)?;
        let mut current = dup(&self.inner.root).map_err(|_| LocalFailure::Io)?;
        for component in directories {
            current = if create {
                open_or_create_directory(
                    &current,
                    OsStr::new(component),
                    ManagedEntry::ManagedDirectory,
                )?
            } else {
                open_existing_directory(
                    &current,
                    OsStr::new(component),
                    ManagedEntry::ManagedDirectory,
                )?
            };
            validate_same_filesystem(
                self.inner.filesystem_device,
                validate_directory(&current, ManagedEntry::ManagedDirectory)?.st_dev,
            )?;
        }
        Ok((current, OsString::from(file_name)))
    }
}

fn validate_object_namespace(key: &ObjectKey) -> Result<Vec<&str>, LocalFailure> {
    validate_namespace(key.as_str(), "objects")
}

fn validate_staging_namespace(key: &StagingObjectKey) -> Result<Vec<&str>, LocalFailure> {
    validate_namespace(key.as_str(), "staging")
}

fn validate_namespace<'a>(value: &'a str, expected: &str) -> Result<Vec<&'a str>, LocalFailure> {
    let components = value.split('/').collect::<Vec<_>>();
    if components.len() < 3 || components[0] != expected || components[1] != "v1" {
        return Err(LocalFailure::InvalidInput);
    }
    Ok(components)
}

fn strict_absolute_components(path: &Path) -> Result<Vec<OsString>, LocalFailure> {
    if !path.is_absolute() {
        return Err(LocalFailure::InvalidInput);
    }
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::RootDir => {}
            Component::Normal(value) => components.push(value.to_os_string()),
            Component::Prefix(_) | Component::CurDir | Component::ParentDir => {
                return Err(LocalFailure::InvalidInput);
            }
        }
    }
    Ok(components)
}

fn open_absolute_parent(path: &Path) -> Result<(OwnedFd, OsString), LocalFailure> {
    let mut components = strict_absolute_components(path)?;
    let root_name = components.pop().ok_or(LocalFailure::InvalidInput)?;
    let mut current = open(
        "/",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|_| LocalFailure::Io)?;
    for component in components {
        current = openat(
            &current,
            component,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(|_| LocalFailure::Io)?;
    }
    Ok((current, root_name))
}

fn open_or_create_directory(
    parent: &OwnedFd,
    name: &OsStr,
    entry: ManagedEntry,
) -> Result<OwnedFd, LocalFailure> {
    match open_existing_directory(parent, name, entry) {
        Ok(fd) => Ok(fd),
        Err(LocalFailure::NotFound) => {
            mkdirat(parent, name, Mode::from_raw_mode(DIRECTORY_MODE))
                .or_else(|errno| {
                    if errno == Errno::EXIST {
                        Ok(())
                    } else {
                        Err(errno)
                    }
                })
                .map_err(|_| LocalFailure::Io)?;
            let fd = open_existing_directory(parent, name, entry)?;
            let stat = validate_directory(&fd, entry)?;
            if permission_bits(stat.st_mode) != DIRECTORY_MODE {
                return Err(LocalFailure::EntryPermissionInvalid);
            }
            fsync(parent).map_err(|_| LocalFailure::Io)?;
            Ok(fd)
        }
        Err(error) => Err(error),
    }
}

fn open_existing_directory(
    parent: &OwnedFd,
    name: &OsStr,
    _entry: ManagedEntry,
) -> Result<OwnedFd, LocalFailure> {
    openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|errno| match errno {
        Errno::NOENT => LocalFailure::NotFound,
        Errno::LOOP | Errno::NOTDIR => LocalFailure::EntryTypeInvalid,
        _ => LocalFailure::Io,
    })
}

pub(super) fn validate_directory(fd: &OwnedFd, _entry: ManagedEntry) -> Result<Stat, LocalFailure> {
    let stat = fstat(fd).map_err(|_| LocalFailure::Io)?;
    if !FileType::from_raw_mode(stat.st_mode).is_dir() {
        return Err(LocalFailure::EntryTypeInvalid);
    }
    if permission_bits(stat.st_mode) != DIRECTORY_MODE {
        return Err(LocalFailure::EntryPermissionInvalid);
    }
    Ok(stat)
}

pub(super) fn validate_same_filesystem(
    root_device: u64,
    child_device: u64,
) -> Result<(), LocalFailure> {
    if root_device == child_device {
        Ok(())
    } else {
        Err(LocalFailure::CrossFilesystemLayout)
    }
}

fn directory_entry_names(fd: &OwnedFd) -> Result<Vec<OsString>, LocalFailure> {
    use std::os::unix::ffi::OsStrExt;

    let directory = Dir::read_from(fd).map_err(|_| LocalFailure::Io)?;
    let mut names = Vec::new();
    for entry in directory {
        let entry = entry.map_err(|_| LocalFailure::Io)?;
        let bytes = entry.file_name().to_bytes();
        if bytes != b"." && bytes != b".." {
            names.push(OsStr::from_bytes(bytes).to_os_string());
        }
    }
    Ok(names)
}

fn validate_marker(
    root: &OwnedFd,
    filesystem_device: u64,
    marker: &NamespaceMarker,
) -> Result<(), LocalFailure> {
    let fd = openat(
        root,
        marker.name(),
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|errno| {
        if errno == Errno::LOOP {
            LocalFailure::EntryTypeInvalid
        } else {
            LocalFailure::Io
        }
    })?;
    validate_file(&fd, filesystem_device)?;
    let mut bytes = vec![0_u8; marker.content().len() + 1];
    let mut used = 0;
    loop {
        if used == bytes.len() {
            return Err(LocalFailure::MarkerContentInvalid);
        }
        match rustix::io::read(&fd, &mut bytes[used..]) {
            Ok(0) => break,
            Ok(read) => used += read,
            Err(Errno::INTR) => {}
            Err(_) => return Err(LocalFailure::Io),
        }
    }
    if &bytes[..used] != marker.content().as_ref() {
        return Err(LocalFailure::MarkerContentInvalid);
    }
    Ok(())
}

fn create_marker(
    root: &OwnedFd,
    filesystem_device: u64,
    marker: &NamespaceMarker,
) -> Result<(), LocalFailure> {
    let fd = openat(
        root,
        marker.name(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::from_raw_mode(FILE_MODE),
    )
    .map_err(|_| LocalFailure::Io)?;
    validate_file(&fd, filesystem_device)?;
    let mut remaining = marker.content().as_ref();
    while !remaining.is_empty() {
        match rustix::io::write(&fd, remaining) {
            Ok(0) => return Err(LocalFailure::Io),
            Ok(written) => remaining = &remaining[written..],
            Err(Errno::INTR) => {}
            Err(_) => return Err(LocalFailure::Io),
        }
    }
    fsync(&fd).map_err(|_| LocalFailure::Io)?;
    fsync(root).map_err(|_| LocalFailure::Io)
}

pub(super) fn validate_file(fd: &OwnedFd, filesystem_device: u64) -> Result<Stat, LocalFailure> {
    let stat = fstat(fd).map_err(|_| LocalFailure::Io)?;
    if !FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err(LocalFailure::EntryTypeInvalid);
    }
    if permission_bits(stat.st_mode) != FILE_MODE {
        return Err(LocalFailure::EntryPermissionInvalid);
    }
    validate_same_filesystem(filesystem_device, stat.st_dev)?;
    Ok(stat)
}

fn open_managed_file(
    parent: &OwnedFd,
    file_name: &OsStr,
    filesystem_device: u64,
) -> Result<OwnedFd, LocalFailure> {
    let fd = openat(
        parent,
        file_name,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|errno| match errno {
        Errno::NOENT => LocalFailure::NotFound,
        Errno::LOOP => LocalFailure::EntryTypeInvalid,
        _ => LocalFailure::Io,
    })?;
    validate_file(&fd, filesystem_device)?;
    Ok(fd)
}

fn remove_file(parent: &OwnedFd, file_name: &OsStr) -> Result<(), LocalFailure> {
    unlinkat(parent, file_name, AtFlags::empty()).map_err(|errno| match errno {
        Errno::NOENT => LocalFailure::NotFound,
        _ => LocalFailure::Io,
    })
}

pub(super) fn metadata(
    fd: &OwnedFd,
    filesystem_device: u64,
) -> Result<ObjectMetadata, LocalFailure> {
    let stat = validate_file(fd, filesystem_device)?;
    let size_bytes = u64::try_from(stat.st_size).map_err(|_| LocalFailure::Corrupt)?;
    let modified_at_unix_ms = stat.st_mtime.checked_mul(1_000).and_then(|seconds| {
        i64::try_from(stat.st_mtime_nsec / 1_000_000)
            .ok()
            .and_then(|millis| seconds.checked_add(millis))
    });
    Ok(ObjectMetadata {
        size_bytes,
        entity_tag: None,
        modified_at_unix_ms,
    })
}

const fn permission_bits(mode: u32) -> u32 {
    mode & 0o777
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ManagedEntry {
    Root,
    Objects,
    ObjectsV1,
    Staging,
    StagingV1,
    ManagedDirectory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LocalFailure {
    UnsupportedPlatform,
    InvalidInput,
    MarkerMissingForNonEmptyRoot,
    MarkerContentInvalid,
    EntryTypeInvalid,
    EntryPermissionInvalid,
    CrossFilesystemLayout,
    NotFound,
    AlreadyExists,
    Corrupt,
    Capacity,
    Io,
}

impl LocalFailure {
    pub(super) const fn object_store_kind(self) -> crate::ObjectStoreErrorKind {
        use crate::ObjectStoreErrorKind;
        match self {
            Self::UnsupportedPlatform => ObjectStoreErrorKind::BackendUnavailable,
            Self::InvalidInput => ObjectStoreErrorKind::InvalidInput,
            Self::NotFound => ObjectStoreErrorKind::NotFound,
            Self::AlreadyExists => ObjectStoreErrorKind::AlreadyExists,
            Self::MarkerMissingForNonEmptyRoot
            | Self::MarkerContentInvalid
            | Self::EntryTypeInvalid
            | Self::EntryPermissionInvalid
            | Self::CrossFilesystemLayout
            | Self::Corrupt => ObjectStoreErrorKind::Corrupt,
            Self::Capacity => ObjectStoreErrorKind::Capacity,
            Self::Io => ObjectStoreErrorKind::Transport,
        }
    }
}
