use std::{ffi::CStr, fmt, os::fd::OwnedFd};

use rustix::{
    fs::{Dir, FileType, Mode, OFlags, fstat, openat},
    io::dup,
};
use thiserror::Error;

use super::{
    LocalArtifactRoot, LocalFinalObjectKeyV1, LocalStagingKeyV1, RootEntry, validate_directory,
    validate_same_filesystem,
};
use crate::service::request_evidence::RequestRecordId;

const MANAGED_FILE_MODE: u32 = 0o600;

pub(crate) struct LocalArtifactScanCursor {
    kind: LocalArtifactScanKind,
    base: OwnedFd,
    frames: Vec<ScanFrame>,
    filesystem_device: u64,
    pub(crate) generation: u64,
}

impl LocalArtifactScanCursor {
    fn new(
        kind: LocalArtifactScanKind,
        base: &OwnedFd,
        filesystem_device: u64,
    ) -> Result<Self, LocalArtifactScanError> {
        let base = dup(base).map_err(|_| LocalArtifactScanError::OpenCursorFailed)?;
        let frames = vec![root_frame(&base)?];
        Ok(Self {
            kind,
            base,
            frames,
            filesystem_device,
            generation: 0,
        })
    }

    fn reset(&mut self) -> Result<(), LocalArtifactScanError> {
        self.frames = vec![root_frame(&self.base)?];
        self.generation = self.generation.saturating_add(1);
        Ok(())
    }
}

impl fmt::Debug for LocalArtifactScanCursor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LocalArtifactScanCursor")
            .field("kind", &self.kind)
            .field("generation", &self.generation)
            .finish_non_exhaustive()
    }
}

struct ScanFrame {
    directory: Dir,
    components: Vec<String>,
}

fn root_frame(base: &OwnedFd) -> Result<ScanFrame, LocalArtifactScanError> {
    Ok(ScanFrame {
        directory: Dir::read_from(base).map_err(|_| LocalArtifactScanError::OpenCursorFailed)?,
        components: Vec::new(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalArtifactScanKind {
    Staging,
    Final,
}

#[derive(Debug)]
pub(crate) struct LocalArtifactScanBatch {
    pub(crate) entries: Vec<LocalArtifactScannedEntry>,
    pub(crate) examined: usize,
    pub(crate) unknown: usize,
    #[cfg(test)]
    pub(crate) completed_cycle: bool,
    #[cfg(test)]
    pub(crate) generation: u64,
}

#[derive(Debug)]
pub(crate) enum LocalArtifactScannedEntry {
    Structural,
    Unknown,
    Staging {
        key: LocalStagingKeyV1,
        modified_at_millis: i64,
    },
    Final {
        key: LocalFinalObjectKeyV1,
        modified_at_millis: i64,
    },
}

impl LocalArtifactRoot {
    pub(crate) fn staging_scan_cursor(
        &self,
    ) -> Result<LocalArtifactScanCursor, LocalArtifactScanError> {
        LocalArtifactScanCursor::new(
            LocalArtifactScanKind::Staging,
            &self.inner.staging_v1,
            self.inner.filesystem_device,
        )
    }

    pub(crate) fn final_scan_cursor(
        &self,
    ) -> Result<LocalArtifactScanCursor, LocalArtifactScanError> {
        LocalArtifactScanCursor::new(
            LocalArtifactScanKind::Final,
            &self.inner.objects_v1,
            self.inner.filesystem_device,
        )
    }

    pub(crate) fn scan_batch(
        &self,
        cursor: &mut LocalArtifactScanCursor,
        limit: usize,
    ) -> Result<LocalArtifactScanBatch, LocalArtifactScanError> {
        let mut entries = Vec::with_capacity(limit);
        let mut examined = 0;
        let mut unknown = 0;
        #[cfg(test)]
        let mut completed_cycle = false;
        while examined < limit {
            let Some(entry) = next_entry(cursor)? else {
                #[cfg(test)]
                {
                    completed_cycle = true;
                }
                cursor.reset()?;
                break;
            };
            examined += 1;
            if matches!(entry, LocalArtifactScannedEntry::Unknown) {
                unknown += 1;
            }
            entries.push(entry);
        }
        Ok(LocalArtifactScanBatch {
            entries,
            examined,
            unknown,
            #[cfg(test)]
            completed_cycle,
            #[cfg(test)]
            generation: cursor.generation,
        })
    }
}

fn next_entry(
    cursor: &mut LocalArtifactScanCursor,
) -> Result<Option<LocalArtifactScannedEntry>, LocalArtifactScanError> {
    loop {
        let Some(frame) = cursor.frames.last_mut() else {
            return Ok(None);
        };
        let Some(entry) = frame.directory.next() else {
            cursor.frames.pop();
            continue;
        };
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => return Ok(Some(LocalArtifactScannedEntry::Unknown)),
        };
        let name = entry.file_name();
        if name.to_bytes() == b"." || name.to_bytes() == b".." {
            continue;
        }
        let parent = frame
            .directory
            .fd()
            .map_err(|_| LocalArtifactScanError::ReadDirectoryFailed)?;
        let (scanned, child) = classify_entry(
            cursor.kind,
            &frame.components,
            parent,
            name,
            cursor.filesystem_device,
        );
        if let Some(child) = child {
            cursor.frames.push(child);
        }
        return Ok(Some(scanned));
    }
}

fn classify_entry(
    kind: LocalArtifactScanKind,
    components: &[String],
    parent: std::os::fd::BorrowedFd<'_>,
    name: &CStr,
    filesystem_device: u64,
) -> (LocalArtifactScannedEntry, Option<ScanFrame>) {
    let Ok(name_text) = name.to_str() else {
        return (LocalArtifactScannedEntry::Unknown, None);
    };
    let should_descend = match kind {
        LocalArtifactScanKind::Staging => {
            components.is_empty() && RequestRecordId::parse(name_text).is_ok()
        }
        LocalArtifactScanKind::Final => match components.len() {
            0 | 1 => is_lower_hex_pair(name_text),
            2 => {
                RequestRecordId::parse(name_text).is_ok()
                    && name_text.starts_with(&components[0])
                    && name_text[2..].starts_with(&components[1])
            }
            _ => false,
        },
    };
    if should_descend {
        let Ok(directory) = openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        ) else {
            return (LocalArtifactScannedEntry::Unknown, None);
        };
        let Ok(stat) = validate_directory(&directory, RootEntry::ArtifactDirectory) else {
            return (LocalArtifactScannedEntry::Unknown, None);
        };
        if validate_same_filesystem(filesystem_device, stat.st_dev).is_err() {
            return (LocalArtifactScannedEntry::Unknown, None);
        }
        let Ok(directory) = Dir::new(directory) else {
            return (LocalArtifactScannedEntry::Unknown, None);
        };
        let mut child_components = components.to_vec();
        child_components.push(name_text.to_string());
        return (
            LocalArtifactScannedEntry::Structural,
            Some(ScanFrame {
                directory,
                components: child_components,
            }),
        );
    }

    let relative_key = match kind {
        LocalArtifactScanKind::Staging if components.len() == 1 => {
            format!("staging/v1/{}/{name_text}", components[0])
        }
        LocalArtifactScanKind::Final if components.len() == 3 => format!(
            "objects/v1/{}/{}/{}/{name_text}",
            components[0], components[1], components[2]
        ),
        _ => return (LocalArtifactScannedEntry::Unknown, None),
    };
    let parsed = match kind {
        LocalArtifactScanKind::Staging => {
            LocalStagingKeyV1::parse(&relative_key).map(ParsedScannedKey::Staging)
        }
        LocalArtifactScanKind::Final => {
            LocalFinalObjectKeyV1::parse(&relative_key).map(ParsedScannedKey::Final)
        }
    };
    let Ok(parsed) = parsed else {
        return (LocalArtifactScannedEntry::Unknown, None);
    };
    let Ok(file) = openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::empty(),
    ) else {
        return (LocalArtifactScannedEntry::Unknown, None);
    };
    let Ok(stat) = fstat(&file) else {
        return (LocalArtifactScannedEntry::Unknown, None);
    };
    if !FileType::from_raw_mode(stat.st_mode).is_file()
        || stat.st_mode & 0o777 != MANAGED_FILE_MODE
        || validate_same_filesystem(filesystem_device, stat.st_dev).is_err()
    {
        return (LocalArtifactScannedEntry::Unknown, None);
    }
    let Some(modified_at_millis) = stat.st_mtime.checked_mul(1_000).and_then(|seconds| {
        i64::try_from(stat.st_mtime_nsec / 1_000_000)
            .ok()
            .and_then(|millis| seconds.checked_add(millis))
    }) else {
        return (LocalArtifactScannedEntry::Unknown, None);
    };
    match parsed {
        ParsedScannedKey::Staging(key) => (
            LocalArtifactScannedEntry::Staging {
                key,
                modified_at_millis,
            },
            None,
        ),
        ParsedScannedKey::Final(key) => (
            LocalArtifactScannedEntry::Final {
                key,
                modified_at_millis,
            },
            None,
        ),
    }
}

enum ParsedScannedKey {
    Staging(LocalStagingKeyV1),
    Final(LocalFinalObjectKeyV1),
}

fn is_lower_hex_pair(value: &str) -> bool {
    value.len() == 2
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Debug, Error)]
pub(crate) enum LocalArtifactScanError {
    #[error("Local Artifact scan cursor could not be opened")]
    OpenCursorFailed,
    #[error("Local Artifact directory scan failed")]
    ReadDirectoryFailed,
}

#[cfg(test)]
mod tests {
    use std::{fs, os::fd::AsFd};

    use rustix::io::write;

    use super::*;
    use crate::service::artifact::{ArtifactKindV3, local::LocalArtifactRootPolicy};

    const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

    fn root() -> (tempfile::TempDir, LocalArtifactRoot, std::path::PathBuf) {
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

    #[test]
    fn unknown_heavy_root_counts_every_examined_entry_against_batch_limit() {
        let (_temp, root, root_path) = root();
        let staging = root_path.join("staging/v1");
        for index in 0..200 {
            fs::write(staging.join(format!("unknown-{index:03}")), b"unknown").unwrap();
        }

        let mut cursor = root.staging_scan_cursor().unwrap();
        let first = root.scan_batch(&mut cursor, 128).unwrap();
        assert_eq!(first.examined, 128);
        assert_eq!(first.unknown, 128);
        assert_eq!(first.entries.len(), 128);
        assert!(!first.completed_cycle);

        let second = root.scan_batch(&mut cursor, 128).unwrap();
        assert_eq!(second.examined, 72);
        assert_eq!(second.unknown, 72);
        assert!(second.completed_cycle);
        assert_eq!(second.generation, 1);
    }

    #[test]
    fn strict_files_are_candidates_but_unknown_and_symlink_entries_are_preserved() {
        let (_temp, root, root_path) = root();
        let request_id = RequestRecordId::parse(REQUEST_ID).unwrap();
        let staging_keys = ArtifactKindV3::ALL
            .into_iter()
            .enumerate()
            .map(|(index, kind)| {
                let key = LocalStagingKeyV1::for_request(
                    request_id.clone(),
                    kind,
                    super::super::ArtifactStagingNonceV1::from_bytes([index as u8 + 1; 16]),
                );
                drop(root.create_staging_new(&key).unwrap());
                key
            })
            .collect::<Vec<_>>();
        let unknown = root_path.join("staging/v1/unknown-file");
        fs::write(&unknown, b"keep").unwrap();
        let symlink = root_path.join("staging/v1/unknown-link");
        std::os::unix::fs::symlink(&unknown, &symlink).unwrap();

        let final_keys = ArtifactKindV3::ALL
            .into_iter()
            .enumerate()
            .map(|(index, kind)| {
                let final_key = LocalFinalObjectKeyV1::for_request(request_id.clone(), kind);
                let staging_key = LocalStagingKeyV1::for_request(
                    request_id.clone(),
                    kind,
                    super::super::ArtifactStagingNonceV1::from_bytes([index as u8 + 9; 16]),
                );
                let staging = root.create_staging_new(&staging_key).unwrap();
                write(staging.into_fd().as_fd(), b"object").unwrap();
                root.finalize_staging(&staging_key, &final_key).unwrap();
                final_key
            })
            .collect::<Vec<_>>();

        let mut staging_cursor = root.staging_scan_cursor().unwrap();
        let staging_batch = root.scan_batch(&mut staging_cursor, 128).unwrap();
        for staging_key in &staging_keys {
            assert!(staging_batch.entries.iter().any(|entry| matches!(
                entry,
                LocalArtifactScannedEntry::Staging { key, .. } if key == staging_key
            )));
        }
        assert!(staging_batch.unknown >= 2);
        assert!(unknown.exists());
        assert!(fs::symlink_metadata(&symlink).is_ok());

        let mut final_cursor = root.final_scan_cursor().unwrap();
        let final_batch = root.scan_batch(&mut final_cursor, 128).unwrap();
        for final_key in &final_keys {
            assert!(final_batch.entries.iter().any(|entry| matches!(
                entry,
                LocalArtifactScannedEntry::Final { key, .. }
                    if key.object_key() == final_key.object_key()
            )));
        }
    }
}
