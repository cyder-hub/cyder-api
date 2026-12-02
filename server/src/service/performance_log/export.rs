//! One request owns the finite source snapshot, compression and download.
use super::*;
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Read, Write};
use tokio::sync::OwnedSemaphorePermit;
use tokio_util::sync::CancellationToken;

pub(crate) const MAX_COMPRESSED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_SOURCE_FILES: usize = 256;
const COPY_BUFFER_BYTES: usize = 64 * 1024;
const TEMP_DIRECTORY: &str = "exports";

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExportRange {
    pub from_ms: i64,
    pub to_ms: i64,
}
impl ExportRange {
    pub(crate) fn validate(self) -> Result<Self, ExportError> {
        if self.from_ms < 0 || self.to_ms <= self.from_ms {
            return Err(ExportError::InvalidRange);
        }
        Ok(self)
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ExportError {
    #[error("invalid UTC half-open range")]
    InvalidRange,
    #[error("another performance export is active")]
    Busy,
    #[error("compressed export exceeds 128 MiB; select a smaller range")]
    TooLarge,
    #[error("source snapshot exceeds the bounded 256-file limit")]
    TooManyFiles,
    #[error("a source file is missing, unreadable or changed")]
    SourceUnavailable,
    #[error("a complete source record is invalid")]
    InvalidRecord,
    #[error("performance export was cancelled")]
    Cancelled,
    #[error("performance export temporary storage failed")]
    Storage,
}

struct Source {
    name: String,
    length: u64,
    file: std::fs::File,
}
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct ExportCounts {
    pub events: u64,
    pub server_events: u64,
    pub client_events: u64,
    pub source_files: usize,
    pub incomplete_tail_files: usize,
    pub first_event_ms: Option<i64>,
    pub last_event_ms: Option<i64>,
}

pub(crate) struct ExportArtifact {
    pub file: tempfile::NamedTempFile,
    pub length: u64,
    pub range: ExportRange,
    pub counts: ExportCounts,
    _permit: OwnedSemaphorePermit,
}

struct CancelOnDrop(CancellationToken);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

fn owned_temporary(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("performance-export-")
        .and_then(|s| s.strip_suffix(".tmp"))
    else {
        return false;
    };
    let Some((id, random)) = rest.split_once('_') else {
        return false;
    };
    Uuid::parse_str(id).is_ok()
        && !random.is_empty()
        && random.len() <= 16
        && random.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Serve startup only. The offline config checker never calls this service.
pub(super) async fn cleanup_temporary(root: &Path) -> io::Result<()> {
    match tokio::fs::symlink_metadata(root).await {
        Ok(metadata) if !metadata.is_dir() => {
            return Err(io::Error::other("performance root is not a real directory"));
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    }
    let directory = root.join(TEMP_DIRECTORY);
    let metadata = match tokio::fs::symlink_metadata(&directory).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !metadata.is_dir() {
        return Err(io::Error::other(
            "performance export directory is not a real directory",
        ));
    }
    let mut entries = tokio::fs::read_dir(directory).await?;
    while let Some(entry) = entries.next_entry().await? {
        if entry.file_name().to_str().is_some_and(owned_temporary)
            && entry.file_type().await?.is_file()
        {
            tokio::fs::remove_file(entry.path()).await?;
        }
    }
    Ok(())
}

impl PerformanceLog {
    pub(crate) async fn file_status(&self) -> Result<serde_json::Value, ExportError> {
        let _boundary = self.file_boundary.read().await;
        validate_root(&self.root).await?;
        let files = storage::inventory(&self.root, None)
            .await
            .map_err(|_| ExportError::SourceUnavailable)?;
        Ok(
            serde_json::json!({"collector":self.snapshot(),"available_file_time_range":{
            "from_ms":files.oldest_ms,"to_ms":files.newest_ms,"basis":"FILE_CREATION_UTC; EVENT_COVERAGE_IS_REPORTED_BY_EXPORT"},
            "disk_bytes":files.bytes,"files":files.files,"export_active":self.export_slot.available_permits()==0,
            "max_compressed_bytes":MAX_COMPRESSED_BYTES,"max_source_files":MAX_SOURCE_FILES}),
        )
    }

    pub(crate) async fn export(
        self: &Arc<Self>,
        range: ExportRange,
    ) -> Result<ExportArtifact, ExportError> {
        let range = range.validate()?;
        let permit = self
            .export_slot
            .clone()
            .try_acquire_owned()
            .map_err(|_| ExportError::Busy)?;
        let snapshot = self.snapshot();
        let sources = self.capture_sources().await?;
        let captured_at_ms = chrono::Utc::now().timestamp_millis();
        storage::prepare_directory(&self.root)
            .await
            .map_err(|_| ExportError::Storage)?;
        let root = self.root.clone();
        let cancellation = CancellationToken::new();
        let _request_owner = CancelOnDrop(cancellation.clone());
        // This job retains the single slot after a caller disappears. A
        // cancellation check per bounded record makes its eventual drop clean
        // the temporary file; a late successful output also drops unclaimed.
        tokio::task::spawn_blocking(move || {
            generate(
                root,
                range,
                captured_at_ms,
                snapshot,
                sources,
                permit,
                cancellation,
                MAX_COMPRESSED_BYTES,
            )
        })
        .await
        .map_err(|_| ExportError::Storage)?
    }

    async fn capture_sources(&self) -> Result<Vec<Source>, ExportError> {
        let _boundary = self.file_boundary.read().await;
        validate_root(&self.root).await?;
        let mut sources = Vec::new();
        let mut entries = match tokio::fs::read_dir(&self.root).await {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(sources),
            Err(_) => return Err(ExportError::SourceUnavailable),
        };
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(|_| ExportError::SourceUnavailable)?
        {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if storage::file_time(&name).is_none() {
                continue;
            }
            if !entry
                .file_type()
                .await
                .map_err(|_| ExportError::SourceUnavailable)?
                .is_file()
            {
                return Err(ExportError::SourceUnavailable);
            }
            if sources.len() == MAX_SOURCE_FILES {
                return Err(ExportError::TooManyFiles);
            }
            let file = tokio::fs::File::open(entry.path())
                .await
                .map_err(|_| ExportError::SourceUnavailable)?;
            let length = file
                .metadata()
                .await
                .map_err(|_| ExportError::SourceUnavailable)?
                .len();
            sources.push(Source {
                name,
                length,
                file: file.into_std().await,
            });
        }
        sources.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        Ok(sources)
    }
}

async fn validate_root(root: &Path) -> Result<(), ExportError> {
    match tokio::fs::symlink_metadata(root).await {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(ExportError::SourceUnavailable),
    }
}

struct LimitedOutput {
    file: std::fs::File,
    bytes: u64,
    limit: u64,
    exceeded: Arc<std::sync::atomic::AtomicBool>,
}
impl Write for LimitedOutput {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self
            .bytes
            .checked_add(data.len() as u64)
            .is_none_or(|size| size > self.limit)
        {
            self.exceeded
                .store(true, std::sync::atomic::Ordering::Relaxed);
            return Err(io::Error::other("performance compressed byte limit"));
        }
        let written = self.file.write(data)?;
        self.bytes += written as u64;
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
fn write_json(output: &mut impl Write, value: &serde_json::Value) -> Result<(), ExportError> {
    serde_json::to_writer(&mut *output, value).map_err(|_| ExportError::Storage)?;
    output.write_all(b"\n").map_err(|_| ExportError::Storage)
}

fn generate(
    root: PathBuf,
    range: ExportRange,
    captured_at_ms: i64,
    snapshot: PerformanceLogSnapshot,
    sources: Vec<Source>,
    permit: OwnedSemaphorePermit,
    cancelled: CancellationToken,
    limit: u64,
) -> Result<ExportArtifact, ExportError> {
    if cancelled.is_cancelled() {
        return Err(ExportError::Cancelled);
    }
    use std::sync::atomic::{AtomicBool, Ordering};
    let directory = root.join(TEMP_DIRECTORY);
    std::fs::create_dir_all(&directory).map_err(|_| ExportError::Storage)?;
    if !std::fs::symlink_metadata(&directory)
        .map_err(|_| ExportError::Storage)?
        .is_dir()
    {
        return Err(ExportError::Storage);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| ExportError::Storage)?;
    }
    let prefix = format!("performance-export-{}_", Uuid::new_v4());
    let file = tempfile::Builder::new()
        .prefix(&prefix)
        .suffix(".tmp")
        .tempfile_in(directory)
        .map_err(|_| ExportError::Storage)?;
    let exceeded = Arc::new(AtomicBool::new(false));
    let target = LimitedOutput {
        file: file.reopen().map_err(|_| ExportError::Storage)?,
        bytes: 0,
        limit,
        exceeded: exceeded.clone(),
    };
    let mut output = flate2::write::GzEncoder::new(target, flate2::Compression::default());
    let mut counts = ExportCounts {
        source_files: sources.len(),
        ..Default::default()
    };
    let result = (|| {
        write_json(
            &mut output,
            &serde_json::json!({"kind":"EXPORT_BEGIN","range":range,
            "captured_at_ms":captured_at_ms,"collector_at_capture":snapshot,
            "source_boundary":"FIXED_OPEN_FILE_HANDLES_AND_LENGTHS; UNFLUSHED_QUEUE_EXCLUDED",
            "completeness":"ONLY_COMPLETE_RETAINED_RECORDS; PREVIOUS_BOOT_TAIL_AND_DELETED_HISTORY_UNKNOWN",
            "stage_semantics":"ELAPSED_INTERVALS_CAN_OVERLAP; NOT_DB_CPU_SCAN_ROWS_OR_BROWSER_PAINT"}),
        )?;
        let mut line = Vec::with_capacity(event::MAX_EVENT_BYTES);
        for source in sources {
            if cancelled.is_cancelled() {
                return Err(ExportError::Cancelled);
            }
            write_json(
                &mut output,
                &serde_json::json!({"kind":"EXPORT_SOURCE",
                "name":source.name,"snapshot_bytes":source.length}),
            )?;
            let mut reader = std::io::BufReader::with_capacity(
                COPY_BUFFER_BYTES,
                source.file.take(source.length),
            );
            let expected_length = source.length;
            let mut consumed = 0_u64;
            let mut saw_boot = false;
            loop {
                if cancelled.is_cancelled() {
                    return Err(ExportError::Cancelled);
                }
                line.clear();
                let mut limited = (&mut reader).take((event::MAX_EVENT_BYTES + 1) as u64);
                let read = limited
                    .read_until(b'\n', &mut line)
                    .map_err(|_| ExportError::SourceUnavailable)?;
                if read == 0 {
                    break;
                }
                consumed = consumed.saturating_add(read as u64);
                if line.len() > event::MAX_EVENT_BYTES {
                    return Err(ExportError::InvalidRecord);
                }
                if line.last() != Some(&b'\n') {
                    counts.incomplete_tail_files += 1;
                    break;
                }
                let record: serde_json::Value =
                    serde_json::from_slice(&line).map_err(|_| ExportError::InvalidRecord)?;
                let utc = record["utc_ms"]
                    .as_i64()
                    .ok_or(ExportError::InvalidRecord)?;
                let source = record["source"]
                    .as_str()
                    .ok_or(ExportError::InvalidRecord)?;
                if !["SERVER", "CLIENT"].contains(&source) {
                    return Err(ExportError::InvalidRecord);
                }
                if record["kind"] == "BOOT" && !saw_boot {
                    saw_boot = true;
                    write_json(
                        &mut output,
                        &serde_json::json!({"kind":"EXPORT_BOOT",
                        "instance_id":record["instance_id"],"boot_id":record["boot_id"],"collector":record["collector"]}),
                    )?;
                }
                if utc < range.from_ms || utc >= range.to_ms {
                    continue;
                }
                output.write_all(&line).map_err(|_| ExportError::Storage)?;
                counts.events += 1;
                counts.server_events += u64::from(source == "SERVER");
                counts.client_events += u64::from(source == "CLIENT");
                counts.first_event_ms = Some(counts.first_event_ms.map_or(utc, |at| at.min(utc)));
                counts.last_event_ms = Some(counts.last_event_ms.map_or(utc, |at| at.max(utc)));
            }
            if consumed != expected_length {
                return Err(ExportError::SourceUnavailable);
            }
            if !saw_boot {
                write_json(
                    &mut output,
                    &serde_json::json!({"kind":"EXPORT_GAP","reason":"BOOT_METADATA_UNAVAILABLE"}),
                )?;
            }
        }
        if cancelled.is_cancelled() {
            return Err(ExportError::Cancelled);
        }
        write_json(
            &mut output,
            &serde_json::json!({"kind":"EXPORT_COMPLETE","range":range,"counts":counts,
            "unknown_gaps":true,"incomplete_tails_ignored":counts.incomplete_tail_files}),
        )?;
        let mut finished = output.finish().map_err(|_| ExportError::Storage)?;
        finished.flush().map_err(|_| ExportError::Storage)?;
        Ok(finished.bytes)
    })();
    match result {
        Ok(length) => Ok(ExportArtifact {
            file,
            length,
            range,
            counts,
            _permit: permit,
        }),
        Err(_) if exceeded.load(Ordering::Relaxed) => Err(ExportError::TooLarge),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::logger;
    use super::*;
    use std::io::Read;

    fn decoded(artifact: &ExportArtifact) -> Vec<serde_json::Value> {
        let mut raw = Vec::new();
        flate2::read::GzDecoder::new(artifact.file.reopen().unwrap())
            .read_to_end(&mut raw)
            .unwrap();
        String::from_utf8(raw)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
    async fn populated(root: PathBuf) -> Arc<PerformanceLog> {
        let (log, _) = logger(root, Default::default()).await;
        let log = Arc::new(log);
        assert!(log.record(PerformanceEvent::summary(
            Operation::SelfStatistics,
            1,
            Outcome::Success
        )));
        log.close_and_drain_until(Deadline::now() + Duration::from_secs(5))
            .await;
        log
    }

    #[tokio::test]
    async fn export_crosses_boots_fixed_open_lengths_tail_and_download_owner() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("logs/performance");
        let first = populated(root.clone()).await;
        let second = populated(root.clone()).await;
        let mut entries = std::fs::read_dir(&root).unwrap();
        let path = entries
            .find_map(|entry| {
                let entry = entry.unwrap();
                storage::file_time(&entry.file_name().to_string_lossy()).map(|_| entry.path())
            })
            .unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .unwrap()
            .write_all(b"{\"unfinished\":")
            .unwrap();
        let source = second.capture_sources().await.unwrap();
        let source_length: u64 = source.iter().map(|file| file.length).sum();
        let permit = second.export_slot.clone().try_acquire_owned().unwrap();
        // A source unlinked after snapshot remains readable through its owned
        // handle; new files and suffix writes do not enter this export.
        let removed = root.join(&source[0].name);
        std::fs::remove_file(removed).unwrap();
        let artifact = generate(
            root.clone(),
            ExportRange {
                from_ms: 0,
                to_ms: i64::MAX,
            },
            chrono::Utc::now().timestamp_millis(),
            second.snapshot(),
            source,
            permit,
            CancellationToken::new(),
            MAX_COMPRESSED_BYTES,
        )
        .unwrap();
        assert!(source_length > 0);
        assert_eq!(artifact.counts.source_files, 2);
        assert_eq!(artifact.counts.incomplete_tail_files, 1);
        let rows = decoded(&artifact);
        for row in &rows {
            let expected: &[&str] = match row["kind"].as_str().unwrap() {
                "EXPORT_BEGIN" => &[
                    "kind",
                    "range",
                    "captured_at_ms",
                    "collector_at_capture",
                    "source_boundary",
                    "completeness",
                    "stage_semantics",
                ],
                "EXPORT_SOURCE" => &["kind", "name", "snapshot_bytes"],
                "EXPORT_BOOT" => &["kind", "instance_id", "boot_id", "collector"],
                "EXPORT_COMPLETE" => &[
                    "kind",
                    "range",
                    "counts",
                    "unknown_gaps",
                    "incomplete_tails_ignored",
                ],
                _ => {
                    assert_eq!(row.as_object().unwrap().len(), 34);
                    continue;
                }
            };
            assert_eq!(
                row.as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect::<std::collections::BTreeSet<_>>(),
                expected.iter().copied().collect()
            );
        }
        assert_eq!(rows.first().unwrap()["kind"], "EXPORT_BEGIN");
        assert_eq!(rows.last().unwrap()["kind"], "EXPORT_COMPLETE");
        assert_eq!(
            rows.iter()
                .filter(|row| row["kind"] == "EXPORT_BOOT")
                .count(),
            2
        );
        assert_eq!(
            rows.iter().filter(|row| row["kind"] == "REQUEST").count(),
            2
        );
        assert_eq!(
            rows.last().unwrap()["counts"]["events"],
            artifact.counts.events
        );
        assert!(matches!(
            second
                .export(ExportRange {
                    from_ms: 0,
                    to_ms: 1
                })
                .await,
            Err(ExportError::Busy)
        ));
        let path = artifact.file.path().to_owned();
        assert!(path.exists());
        drop(artifact);
        assert!(!path.exists());
        assert_eq!(second.export_slot.available_permits(), 1);
        drop(first);
    }

    #[tokio::test]
    async fn disabled_collection_can_export_retained_files_and_empty_intervals() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("logs/performance");
        let prior = populated(root.clone()).await;
        let (log, _) = logger(
            root,
            PerformanceLogConfig {
                enabled: false,
                ..Default::default()
            },
        )
        .await;
        let log = Arc::new(log);
        let empty = log
            .export(ExportRange {
                from_ms: 0,
                to_ms: 1,
            })
            .await
            .unwrap();
        assert_eq!(empty.counts.events, 0);
        assert_eq!(decoded(&empty).last().unwrap()["kind"], "EXPORT_COMPLETE");
        drop(empty);
        let full = log
            .export(ExportRange {
                from_ms: 0,
                to_ms: i64::MAX,
            })
            .await
            .unwrap();
        assert!(full.counts.events > 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                full.file.as_file().metadata().unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(full.file.path().parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
        drop(full);
        drop(prior);
    }

    #[tokio::test]
    async fn invalid_record_byte_cap_and_cancel_do_not_publish_partial_gzip() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("logs/performance");
        let log = populated(root.clone()).await;
        let range = ExportRange {
            from_ms: 0,
            to_ms: i64::MAX,
        };
        let tiny = generate(
            root.clone(),
            range,
            0,
            log.snapshot(),
            log.capture_sources().await.unwrap(),
            log.export_slot.clone().try_acquire_owned().unwrap(),
            CancellationToken::new(),
            1,
        );
        assert!(matches!(tiny, Err(ExportError::TooLarge)));
        assert_eq!(
            std::fs::read_dir(root.join(TEMP_DIRECTORY))
                .unwrap()
                .count(),
            0
        );
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let output = generate(
            root.clone(),
            range,
            0,
            log.snapshot(),
            Vec::new(),
            log.export_slot.clone().try_acquire_owned().unwrap(),
            cancelled,
            MAX_COMPRESSED_BYTES,
        );
        assert!(matches!(output, Err(ExportError::Cancelled)));
        let sources = log.capture_sources().await.unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(root.join(&sources[0].name))
            .unwrap()
            .write_all(b"not-json\n")
            .unwrap();
        assert!(matches!(
            log.export(range).await,
            Err(ExportError::InvalidRecord)
        ));
        assert_eq!(
            std::fs::read_dir(root.join(TEMP_DIRECTORY))
                .unwrap()
                .count(),
            0
        );
        assert_eq!(log.export_slot.available_permits(), 1);
    }

    #[tokio::test]
    async fn export_uses_time_and_source_checks_without_a_format_gate() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("logs/performance");
        let (log, _) = logger(
            root.clone(),
            PerformanceLogConfig {
                enabled: false,
                ..Default::default()
            },
        )
        .await;
        let log = Arc::new(log);
        crate::service::performance_log::storage::prepare_directory(&root)
            .await
            .unwrap();
        let source = root.join(format!("performance-0_{}_000001.jsonl", Uuid::new_v4()));
        std::fs::write(&source, b"{\"utc_ms\":2,\"source\":\"CLIENT\",\"producer_tag\":987,\"extension\":true}\n{\"tail\":").unwrap();
        let range = ExportRange {
            from_ms: 1,
            to_ms: 3,
        };
        let artifact = log.export(range).await.unwrap();
        let rows = decoded(&artifact);
        let gap = rows.iter().find(|row| row["kind"] == "EXPORT_GAP").unwrap();
        assert_eq!(
            gap,
            &serde_json::json!({"kind":"EXPORT_GAP","reason":"BOOT_METADATA_UNAVAILABLE"})
        );
        assert_eq!(artifact.counts.events, 1);
        assert_eq!(artifact.counts.client_events, 1);
        assert_eq!(artifact.counts.incomplete_tail_files, 1);
        assert!(
            rows.iter()
                .any(|row| row["extension"] == true && row["producer_tag"] == 987)
        );
        drop(artifact);
        for record in [
            serde_json::json!({"utc_ms":0,"source":"OTHER"}),
            serde_json::json!({"utc_ms":"0","source":"SERVER"}),
            serde_json::json!({"source":"SERVER"}),
        ] {
            std::fs::write(&source, format!("{record}\n")).unwrap();
            assert!(
                matches!(log.export(range).await, Err(ExportError::InvalidRecord)),
                "complete bad records outside range also fail: {record}"
            );
            assert_eq!(log.export_slot.available_permits(), 1);
        }
    }

    #[tokio::test]
    async fn restart_cleanup_is_strictly_module_owned() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("performance");
        let directory = root.join(TEMP_DIRECTORY);
        std::fs::create_dir_all(&directory).unwrap();
        let own = directory.join(format!("performance-export-{}_Abc123.tmp", Uuid::new_v4()));
        let other = directory.join("performance-export-not-a-uuid_Abc123.tmp");
        std::fs::write(&own, b"stale").unwrap();
        std::fs::write(&other, b"operator").unwrap();
        cleanup_temporary(&root).await.unwrap();
        assert!(!own.exists());
        assert!(other.exists());
    }

    #[tokio::test]
    async fn cancelled_caller_does_not_release_accepted_compressor_slot_early() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("logs/performance");
        let log = populated(root.clone()).await;
        let source = log.capture_sources().await.unwrap();
        let snapshot = log.snapshot();
        let permit = log.export_slot.clone().try_acquire_owned().unwrap();
        let cancellation = CancellationToken::new();
        let request_cancel = cancellation.clone();
        let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let owned_gate = gate.clone();
        let (entered, wait) = tokio::sync::oneshot::channel();
        let request = tokio::spawn(async move {
            let _owner = CancelOnDrop(request_cancel);
            tokio::task::spawn_blocking(move || {
                entered.send(()).unwrap();
                let (lock, ready) = &*owned_gate;
                let mut released = lock.lock().unwrap();
                while !*released {
                    released = ready.wait(released).unwrap();
                }
                generate(
                    root,
                    ExportRange {
                        from_ms: 0,
                        to_ms: i64::MAX,
                    },
                    0,
                    snapshot,
                    source,
                    permit,
                    cancellation,
                    MAX_COMPRESSED_BYTES,
                )
            })
            .await
        });
        wait.await.unwrap();
        request.abort();
        let _ = request.await;
        assert_eq!(
            log.export_slot.available_permits(),
            0,
            "accepted backend job remains owner"
        );
        let (lock, ready) = &*gate;
        *lock.lock().unwrap() = true;
        ready.notify_all();
        tokio::time::timeout(Duration::from_secs(2), async {
            while log.export_slot.available_permits() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            !log.root().join(TEMP_DIRECTORY).exists(),
            "cancel before generation creates no artifact"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn non_utf8_operator_files_are_ignored_and_symlink_roots_are_never_followed() {
        use std::{
            ffi::OsString,
            os::unix::{ffi::OsStringExt, fs::symlink},
        };
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("logs/performance");
        let log = populated(root.clone()).await;
        std::fs::write(
            root.join(OsString::from_vec(b"operator-\xff.txt".to_vec())),
            b"private",
        )
        .unwrap();
        let artifact = log
            .export(ExportRange {
                from_ms: 0,
                to_ms: 1,
            })
            .await
            .unwrap();
        drop(artifact);
        let foreign = temp.path().join("foreign");
        std::fs::create_dir_all(foreign.join(TEMP_DIRECTORY)).unwrap();
        let stale = foreign
            .join(TEMP_DIRECTORY)
            .join(format!("performance-export-{}_Abc123.tmp", Uuid::new_v4()));
        std::fs::write(&stale, b"operator").unwrap();
        let linked = temp.path().join("linked");
        symlink(&foreign, &linked).unwrap();
        assert!(cleanup_temporary(&linked).await.is_err());
        assert!(stale.exists());
        assert!(matches!(
            validate_root(&linked).await,
            Err(ExportError::SourceUnavailable)
        ));
        let module = root.join(format!("performance-0_{}_000001.jsonl", Uuid::new_v4()));
        symlink(&stale, module).unwrap();
        assert!(matches!(
            log.export(ExportRange {
                from_ms: 0,
                to_ms: 1
            })
            .await,
            Err(ExportError::SourceUnavailable)
        ));
    }

    #[tokio::test]
    async fn source_handle_limit_and_invalid_ranges_fail_without_temporary_output() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("logs/performance");
        let (log, _) = logger(
            root.clone(),
            PerformanceLogConfig {
                enabled: false,
                ..Default::default()
            },
        )
        .await;
        let log = Arc::new(log);
        storage::prepare_directory(&root).await.unwrap();
        assert!(matches!(
            log.export(ExportRange {
                from_ms: 1,
                to_ms: 1
            })
            .await,
            Err(ExportError::InvalidRange)
        ));
        for index in 0..=MAX_SOURCE_FILES {
            std::fs::write(
                root.join(format!("performance-0_{}_{index:06}.jsonl", Uuid::new_v4())),
                b"",
            )
            .unwrap();
        }
        assert!(matches!(
            log.export(ExportRange {
                from_ms: 0,
                to_ms: 1
            })
            .await,
            Err(ExportError::TooManyFiles)
        ));
        assert!(!root.join(TEMP_DIRECTORY).exists());
        assert_eq!(log.export_slot.available_permits(), 1);
    }
}
