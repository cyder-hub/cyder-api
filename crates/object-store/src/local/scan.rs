use std::{
    collections::BTreeMap,
    ffi::CStr,
    os::fd::{BorrowedFd, OwnedFd},
};

use rustix::fs::{Dir, Mode, OFlags, openat};

use crate::{
    ObjectKey, ScanCursor, ScanEntry, ScanEntryKind, ScanPage, ScanRequest, ScanSpace,
    StagingObjectKey,
};

use super::root::{
    LocalFailure, LocalRoot, ManagedEntry, metadata, validate_directory, validate_same_filesystem,
};

const MAX_ACTIVE_SCAN_CURSORS: usize = 64;

pub(super) struct LocalScanRegistry {
    sequence: u64,
    active: BTreeMap<String, LocalScanCursor>,
}

impl LocalScanRegistry {
    pub(super) const fn new() -> Self {
        Self {
            sequence: 0,
            active: BTreeMap::new(),
        }
    }

    pub(super) fn scan(
        &mut self,
        root: &LocalRoot,
        request: ScanRequest,
    ) -> Result<ScanPage, LocalFailure> {
        let (token, mut cursor) = if let Some(token) = request.cursor() {
            let token = token.as_str().to_string();
            let cursor = self
                .active
                .remove(&token)
                .ok_or(LocalFailure::InvalidInput)?;
            if cursor.space != request.space() || cursor.prefix.as_deref() != request.prefix() {
                return Err(LocalFailure::InvalidInput);
            }
            (token, cursor)
        } else {
            if self.active.len() >= MAX_ACTIVE_SCAN_CURSORS {
                return Err(LocalFailure::Capacity);
            }
            self.sequence = self.sequence.saturating_add(1);
            let token = encode_cursor(request.space(), self.sequence);
            let cursor = LocalScanCursor::new(root, request.space(), request.prefix())?;
            (token, cursor)
        };

        let batch = cursor.next_batch(request.limit())?;
        let next_cursor = if batch.completed {
            None
        } else {
            self.active.insert(token.clone(), cursor);
            Some(ScanCursor::new(token))
        };
        let unknown = batch
            .entries
            .iter()
            .filter(|entry| entry.kind() == ScanEntryKind::Unknown)
            .count();
        Ok(ScanPage {
            entries: batch.entries,
            next_cursor,
            examined: batch.examined,
            unknown,
        })
    }
}

struct LocalScanCursor {
    space: ScanSpace,
    prefix: Option<String>,
    frames: Vec<ScanFrame>,
    filesystem_device: u64,
}

impl LocalScanCursor {
    fn new(root: &LocalRoot, space: ScanSpace, prefix: Option<&str>) -> Result<Self, LocalFailure> {
        let base = match space {
            ScanSpace::Objects => root.namespace_base(true)?,
            ScanSpace::Staging => root.namespace_base(false)?,
            ScanSpace::Multipart => return Err(LocalFailure::UnsupportedPlatform),
        };
        Ok(Self {
            space,
            prefix: prefix.map(str::to_string),
            frames: vec![ScanFrame {
                directory: Dir::new(base).map_err(|_| LocalFailure::Io)?,
                components: Vec::new(),
            }],
            filesystem_device: root.filesystem_device(),
        })
    }

    fn next_batch(&mut self, limit: usize) -> Result<ScanBatch, LocalFailure> {
        let mut entries = Vec::new();
        let mut examined = 0;
        while examined < limit {
            let Some(scanned) = self.next_entry()? else {
                return Ok(ScanBatch {
                    entries,
                    examined,
                    completed: true,
                });
            };
            examined += 1;
            if let Some(entry) = scanned {
                entries.push(entry);
            }
        }
        Ok(ScanBatch {
            entries,
            examined,
            completed: false,
        })
    }

    fn next_entry(&mut self) -> Result<Option<Option<ScanEntry>>, LocalFailure> {
        loop {
            let Some(frame) = self.frames.last_mut() else {
                return Ok(None);
            };
            let Some(entry) = frame.directory.next() else {
                self.frames.pop();
                continue;
            };
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => return Ok(Some(Some(ScanEntry::unknown(None)))),
            };
            let name = entry.file_name();
            if name.to_bytes() == b"." || name.to_bytes() == b".." {
                continue;
            }
            let parent = frame.directory.fd().map_err(|_| LocalFailure::Io)?;
            let path_bytes = relative_path_bytes(self.space, &frame.components, name);

            let Some(name_text) = name.to_str().ok().filter(|value| valid_segment(value)) else {
                return Ok(Some(
                    prefix_matches_bytes(&path_bytes, self.prefix.as_deref())
                        .then(|| ScanEntry::unknown(None)),
                ));
            };
            match open_directory(parent, name) {
                Ok(directory) => {
                    let valid = validate_directory(&directory, ManagedEntry::ManagedDirectory)
                        .and_then(|stat| {
                            validate_same_filesystem(self.filesystem_device, stat.st_dev)
                        })
                        .is_ok();
                    if !valid {
                        return Ok(Some(
                            prefix_matches_bytes(&path_bytes, self.prefix.as_deref())
                                .then(|| ScanEntry::unknown(None)),
                        ));
                    }
                    let mut components = frame.components.clone();
                    components.push(name_text.to_string());
                    if relative_key_len(self.space, &components) > 1_024 {
                        return Ok(Some(
                            prefix_matches_bytes(&path_bytes, self.prefix.as_deref())
                                .then(|| ScanEntry::unknown(None)),
                        ));
                    }
                    self.frames.push(ScanFrame {
                        directory: Dir::new(directory).map_err(|_| LocalFailure::Io)?,
                        components,
                    });
                    return Ok(Some(None));
                }
                Err(DirectoryOpen::NotDirectory) => {
                    return Ok(Some(classify_file(
                        self.space,
                        parent,
                        name,
                        &path_bytes,
                        self.filesystem_device,
                        self.prefix.as_deref(),
                    )));
                }
                Err(DirectoryOpen::Unknown) => {
                    return Ok(Some(
                        prefix_matches_bytes(&path_bytes, self.prefix.as_deref())
                            .then(|| ScanEntry::unknown(None)),
                    ));
                }
            }
        }
    }
}

struct ScanFrame {
    directory: Dir,
    components: Vec<String>,
}

struct ScanBatch {
    entries: Vec<ScanEntry>,
    examined: usize,
    completed: bool,
}

fn classify_file(
    space: ScanSpace,
    parent: BorrowedFd<'_>,
    name: &CStr,
    path_bytes: &[u8],
    filesystem_device: u64,
    prefix: Option<&str>,
) -> Option<ScanEntry> {
    if !prefix_matches_bytes(path_bytes, prefix) {
        return None;
    }
    let Ok(fd) = openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    ) else {
        return Some(ScanEntry::unknown(None));
    };
    let Ok(metadata) = metadata(&fd, filesystem_device) else {
        return Some(ScanEntry::unknown(None));
    };
    let Some(key_text) = std::str::from_utf8(path_bytes).ok() else {
        return Some(ScanEntry::unknown(metadata.modified_at_unix_ms));
    };
    match space {
        ScanSpace::Objects => ObjectKey::parse(key_text)
            .map(|key| ScanEntry::object(key, metadata.modified_at_unix_ms))
            .ok()
            .or_else(|| Some(ScanEntry::unknown(metadata.modified_at_unix_ms))),
        ScanSpace::Staging => StagingObjectKey::parse(key_text)
            .map(|key| ScanEntry::staging(key, metadata.modified_at_unix_ms))
            .ok()
            .or_else(|| Some(ScanEntry::unknown(metadata.modified_at_unix_ms))),
        ScanSpace::Multipart => Some(ScanEntry::unknown(metadata.modified_at_unix_ms)),
    }
}

enum DirectoryOpen {
    NotDirectory,
    Unknown,
}

fn open_directory(parent: BorrowedFd<'_>, name: &CStr) -> Result<OwnedFd, DirectoryOpen> {
    openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    )
    .map_err(|errno| {
        if errno == rustix::io::Errno::NOTDIR {
            DirectoryOpen::NotDirectory
        } else {
            DirectoryOpen::Unknown
        }
    })
}

fn valid_segment(value: &str) -> bool {
    !value.is_empty()
        && !matches!(value, "." | "..")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn namespace_prefix(space: ScanSpace) -> &'static str {
    match space {
        ScanSpace::Objects => "objects/v1",
        ScanSpace::Staging => "staging/v1",
        ScanSpace::Multipart => "multipart",
    }
}

fn relative_path_bytes(space: ScanSpace, components: &[String], name: &CStr) -> Vec<u8> {
    let mut path = namespace_prefix(space).as_bytes().to_vec();
    for component in components {
        path.push(b'/');
        path.extend_from_slice(component.as_bytes());
    }
    path.push(b'/');
    path.extend_from_slice(name.to_bytes());
    path
}

fn relative_key_len(space: ScanSpace, components: &[String]) -> usize {
    namespace_prefix(space).len()
        + components
            .iter()
            .map(|component| component.len() + 1)
            .sum::<usize>()
}

fn prefix_matches_bytes(value: &[u8], prefix: Option<&str>) -> bool {
    prefix.is_none_or(|prefix| value.starts_with(prefix.as_bytes()))
}

fn encode_cursor(space: ScanSpace, sequence: u64) -> String {
    format!(
        "local-{}-{sequence:016x}",
        match space {
            ScanSpace::Objects => "objects",
            ScanSpace::Staging => "staging",
            ScanSpace::Multipart => "multipart",
        }
    )
}
