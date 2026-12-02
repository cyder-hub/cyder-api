use crate::config::PerformanceLogConfig;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    fs::{File, OpenOptions},
    io::{AsyncWriteExt, BufWriter},
    sync::RwLock,
};
use uuid::Uuid;

const FILE_BUFFER_BYTES: usize = 64 * 1024;
pub(crate) const IDENTITY_FILE: &str = "performance-instance-id";

pub(crate) async fn prepare_directory(root: &Path) -> io::Result<()> {
    let logs_parent = root
        .parent()
        .filter(|path| path.file_name().is_some_and(|name| name == "logs"));
    if let Some(parent) = logs_parent {
        match tokio::fs::symlink_metadata(parent).await {
            Ok(metadata) if !metadata.is_dir() => {
                return Err(io::Error::other(
                    "performance logs parent must be a real directory",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(root).await?;
    if !tokio::fs::symlink_metadata(root).await?.is_dir() {
        return Err(io::Error::other(
            "performance directory must be a real directory",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if tokio::fs::symlink_metadata(root)
            .await?
            .permissions()
            .mode()
            & 0o777
            != 0o700
        {
            return Err(io::Error::other(
                "performance directory must be private (0700)",
            ));
        }
    }
    Ok(())
}

pub(crate) async fn instance_id(root: &Path) -> io::Result<Uuid> {
    prepare_directory(root).await?;
    let path = root.join(IDENTITY_FILE);
    match tokio::fs::symlink_metadata(&path).await {
        Ok(metadata) if metadata.is_file() && metadata.len() <= 64 => {
            Uuid::parse_str(tokio::fs::read_to_string(path).await?.trim())
                .map_err(|_| io::Error::other("invalid performance instance identity"))
        }
        Ok(_) => Err(io::Error::other("invalid performance identity file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let id = Uuid::new_v4();
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            let mut file = options.open(path).await?;
            file.write_all(id.to_string().as_bytes()).await?;
            file.flush().await?;
            Ok(id)
        }
        Err(error) => Err(error),
    }
}

/// Strict filename ownership: retention never touches unrelated operator files.
pub(crate) fn file_time(name: &str) -> Option<i64> {
    let name = name.strip_prefix("performance-")?.strip_suffix(".jsonl")?;
    let (stamp, rest) = name.split_once('_')?;
    let (boot, sequence) = rest.rsplit_once('_')?;
    Uuid::parse_str(boot).ok()?;
    sequence.parse::<u64>().ok()?;
    let stamp = stamp.parse::<i64>().ok()?;
    (stamp >= 0).then_some(stamp)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct FileInventory {
    pub bytes: u64,
    pub files: usize,
    pub oldest_ms: Option<i64>,
    pub newest_ms: Option<i64>,
    active_bytes: u64,
    oldest_closed: Option<(PathBuf, i64)>,
}

pub(crate) async fn inventory(root: &Path, active: Option<&Path>) -> io::Result<FileInventory> {
    let mut result = FileInventory::default();
    let mut entries = match tokio::fs::read_dir(root).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(result),
        Err(error) => return Err(error),
    };
    while let Some(entry) = entries.next_entry().await? {
        let Some(time) = entry.file_name().to_str().and_then(file_time) else {
            continue;
        };
        if !entry.file_type().await?.is_file() {
            continue;
        }
        let metadata = entry.metadata().await?;
        result.bytes = result
            .bytes
            .checked_add(metadata.len())
            .ok_or_else(|| io::Error::other("performance size overflow"))?;
        result.files = result.files.saturating_add(1);
        result.oldest_ms = Some(result.oldest_ms.map_or(time, |old| old.min(time)));
        result.newest_ms = Some(result.newest_ms.map_or(time, |old| old.max(time)));
        let path = entry.path();
        if active == Some(path.as_path()) {
            result.active_bytes = metadata.len();
        }
        if active != Some(path.as_path())
            && result
                .oldest_closed
                .as_ref()
                .is_none_or(|(_, old)| time < *old)
        {
            result.oldest_closed = Some((path, time));
        }
    }
    Ok(result)
}

pub(crate) struct Storage {
    root: PathBuf,
    boot: Uuid,
    sequence: u64,
    config: PerformanceLogConfig,
    file: Option<BufWriter<File>>,
    active: Option<PathBuf>,
    opened_day: i64,
    bytes: u64,
    total_bytes: u64,
    pub(crate) unflushed: u64,
    pub(crate) file_boundary: Arc<RwLock<()>>,
}

impl Storage {
    #[cfg(test)]
    pub(crate) fn replace_file_for_test(&mut self, file: File) {
        self.file = Some(BufWriter::with_capacity(FILE_BUFFER_BYTES, file));
    }
    pub(crate) async fn new(
        root: PathBuf,
        config: PerformanceLogConfig,
        boot: Uuid,
        file_boundary: Arc<RwLock<()>>,
    ) -> io::Result<Self> {
        prepare_directory(&root).await?;
        Ok(Self {
            root,
            boot,
            sequence: 0,
            config,
            file: None,
            active: None,
            opened_day: 0,
            bytes: 0,
            total_bytes: 0,
            unflushed: 0,
            file_boundary,
        })
    }

    pub(crate) fn needs_rotation(&self, time: i64, next_bytes: usize) -> bool {
        self.file.is_none()
            || self.opened_day != time.div_euclid(86_400_000)
            || self.bytes.saturating_add(next_bytes as u64) > self.config.rotate_bytes()
    }

    pub(crate) async fn rotate(&mut self, time: i64, header: &[u8]) -> io::Result<u64> {
        let flushed = self.flush().await?;
        self.file = None;
        self.active = None;
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or_else(|| io::Error::other("performance file sequence overflow"))?;
        let path = self.root.join(format!(
            "performance-{time}_{}_{:06}.jsonl",
            self.boot, self.sequence
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let file = options.open(&path).await?;
        let mut file = BufWriter::with_capacity(FILE_BUFFER_BYTES, file);
        file.write_all(header).await?;
        self.bytes = header.len() as u64;
        self.opened_day = time.div_euclid(86_400_000);
        self.active = Some(path);
        self.file = Some(file);
        self.prune(time).await?;
        Ok(flushed)
    }

    pub(crate) async fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.unflushed = self.unflushed.saturating_add(1);
        self.append_control(bytes).await
    }

    pub(crate) async fn append_control(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("performance file not open"))?
            .write_all(bytes)
            .await?;
        self.bytes = self.bytes.saturating_add(bytes.len() as u64);
        self.total_bytes = self.total_bytes.saturating_add(bytes.len() as u64);
        Ok(())
    }

    pub(crate) fn over_space_limit(&self) -> bool {
        self.total_bytes > self.config.max_total_bytes()
    }

    pub(crate) async fn flush(&mut self) -> io::Result<u64> {
        if let Some(file) = self.file.as_mut() {
            file.flush().await?;
        }
        Ok(std::mem::take(&mut self.unflushed))
    }

    pub(crate) async fn prune(&mut self, now: i64) -> io::Result<FileInventory> {
        // Exports open their bounded snapshot of file handles under this same
        // boundary. Unlinking afterwards cannot invalidate an already open file.
        let _boundary = self.file_boundary.write().await;
        loop {
            let mut scan = inventory(&self.root, self.active.as_deref()).await?;
            if self.active.is_some() {
                // Count the active writer's unflushed bytes too; the filesystem
                // length alone would permit excess space between flush ticks.
                scan.bytes = scan
                    .bytes
                    .saturating_add(self.bytes.saturating_sub(scan.active_bytes));
            }
            self.total_bytes = scan.bytes;
            let Some((path, time)) = scan.oldest_closed.as_ref() else {
                return Ok(scan);
            };
            if scan.bytes <= self.config.max_total_bytes()
                && now.saturating_sub(*time) < self.config.retention_ms()
            {
                return Ok(scan);
            }
            tokio::fs::remove_file(path).await?;
        }
    }
}
