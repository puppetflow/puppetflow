use std::path::{Path, PathBuf};
use std::time::SystemTime;

use laravel::config::filesystems::DiskConfig;
use laravel::http::UploadedFile;
use laravel::storage::{self, ByteStream, Bytes, Contents, Disk, FileResponse, NotFound, ReadFile};
use laravel::stream::TryStreamExt;
use laravel::time::Moment;
use sha2::{Digest, Sha256};

pub use crate::config::filesystems::WORKSPACE_DISK;
use crate::config::filesystems::{AppStorage, LOCAL_DISK};
use crate::support::mime;

/// A configured disk whose keys may live under a prefix, as the bucket disks' `root` option does.
#[derive(Clone, Debug)]
pub struct StorageDisk {
    name: String,
    disk: Disk,
    prefix: String,
    root: Option<PathBuf>,
}

impl StorageDisk {
    pub fn open(name: &str) -> laravel::Result<Self> {
        if name.is_empty() {
            return Err(laravel::Error::msg("Filesystem disk must be a non-empty string."));
        }

        let config = laravel::config();
        let root = match config.filesystems.disks.get(name) {
            Some(DiskConfig::Local(local)) => Some(config.app.base_path.join(&local.root)),
            _ => None,
        };

        Ok(Self {
            name: name.to_owned(),
            disk: storage::disk(name)?,
            prefix: config.section::<AppStorage>().prefix(name).to_owned(),
            root,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_local(&self) -> bool {
        self.root.is_some()
    }

    /// The absolute path of a file on a local disk.
    pub fn path(&self, path: &str) -> Option<PathBuf> {
        self.root.as_ref().map(|root| root.join(path))
    }

    pub fn local_path(&self, path: &str) -> laravel::Result<PathBuf> {
        self.path(path)
            .ok_or_else(|| laravel::Error::msg(format!("Filesystem disk {} is not local.", self.name)))
    }

    pub async fn exists(&self, path: &str) -> laravel::Result<bool> {
        self.disk.exists(&self.key(path)).await
    }

    pub async fn size(&self, path: &str) -> laravel::Result<u64> {
        self.disk.size(&self.key(path)).await
    }

    pub async fn last_modified(&self, path: &str) -> laravel::Result<Option<SystemTime>> {
        self.disk.last_modified(&self.key(path)).await
    }

    pub async fn mime_type(&self, path: &str) -> laravel::Result<Option<String>> {
        match self.path(path) {
            Some(location) if location.is_file() => Ok(mime::detect_file(location).await),
            _ => self.disk.mime_type(&self.key(path)).await,
        }
    }

    pub async fn get(&self, path: &str) -> laravel::Result<Bytes> {
        self.disk.get_with_limit(&self.key(path), u64::MAX).await
    }

    /// The file's contents, or `None` when it doesn't exist.
    pub async fn get_if_exists(&self, path: &str) -> laravel::Result<Option<Bytes>> {
        match self.get(path).await {
            Ok(contents) => Ok(Some(contents)),
            Err(error) if error.is::<NotFound>() => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub async fn put(&self, path: &str, contents: impl Contents) -> laravel::Result<()> {
        self.disk.put(&self.key(path), contents).await
    }

    pub async fn put_upload(&self, path: &str, file: &UploadedFile) -> laravel::Result<()> {
        let key = self.key(path);
        self.disk.put_file_as(&dirname(&key), file, basename(&key)).await?;

        Ok(())
    }

    pub async fn write_stream(&self, path: &str, stream: ByteStream) -> laravel::Result<()> {
        self.disk.write_stream(&self.key(path), stream).await
    }

    pub async fn read_stream(&self, path: &str) -> laravel::Result<ReadFile> {
        self.disk.read_stream(&self.key(path)).await
    }

    pub async fn delete(&self, path: &str) -> laravel::Result<()> {
        self.disk.delete(&self.key(path)).await
    }

    /// Deletes a directory and everything in it. Deleting a missing directory succeeds.
    pub async fn delete_directory(&self, path: &str) -> laravel::Result<()> {
        match self.disk.delete_directory(&self.key(path)).await {
            Err(error) if error.is::<NotFound>() => Ok(()),
            result => result,
        }
    }

    pub async fn make_directory(&self, path: &str) -> laravel::Result<()> {
        self.disk.make_directory(&self.key(path)).await
    }

    pub async fn directory_exists(&self, path: &str) -> laravel::Result<bool> {
        self.disk.directory_exists(&self.key(path)).await
    }

    /// Every file under the directory, relative to the disk, or none when it doesn't exist.
    pub async fn all_files(&self, path: &str) -> laravel::Result<Vec<String>> {
        let files: Vec<String> = match self.disk.all_files(&self.key(path)).try_collect().await {
            Ok(files) => files,
            Err(error) if error.is::<NotFound>() => Vec::new(),
            Err(error) => return Err(error),
        };

        Ok(files.into_iter().map(|file| self.unprefixed(file)).collect())
    }

    pub async fn temporary_url(&self, path: &str, expiration: impl Into<Moment>) -> laravel::Result<String> {
        self.disk.temporary_url(&self.key(path), expiration).await
    }

    pub fn response(&self, path: &str) -> laravel::Result<FileResponse> {
        self.disk.response(&self.key(path))
    }

    pub fn download(&self, path: &str) -> laravel::Result<FileResponse> {
        self.disk.download(&self.key(path))
    }

    fn key(&self, path: &str) -> String {
        if self.prefix.is_empty() {
            path.to_owned()
        } else {
            format!("{}/{path}", self.prefix)
        }
    }

    fn unprefixed(&self, path: String) -> String {
        if self.prefix.is_empty() {
            return path;
        }

        path.strip_prefix(&format!("{}/", self.prefix))
            .map(str::to_owned)
            .unwrap_or(path)
    }
}

pub fn workspace() -> laravel::Result<StorageDisk> {
    StorageDisk::open(WORKSPACE_DISK)
}

pub fn disk(name: &str) -> laravel::Result<StorageDisk> {
    StorageDisk::open(name)
}

/// The disk that keeps uploads and finalized run artifacts.
pub fn durable_disk_name() -> laravel::Result<String> {
    let disk = laravel::config().section::<AppStorage>().disk.clone();
    if disk.is_empty() {
        return Err(laravel::Error::msg(
            "Application storage disk must be a non-empty string.",
        ));
    }

    Ok(disk)
}

pub fn local_disk() -> laravel::Result<StorageDisk> {
    StorageDisk::open(LOCAL_DISK)
}

pub fn configured_disk_name(disk: &str) -> laravel::Result<&str> {
    if disk.is_empty() || !laravel::config().filesystems.disks.contains_key(disk) {
        return Err(laravel::Error::msg(format!(
            "Filesystem disk {disk} is not configured."
        )));
    }

    Ok(disk)
}

#[derive(Debug, thiserror::Error)]
pub enum InvalidStoragePath {
    #[error("Storage path must be a non-empty relative path.")]
    NotRelative,
    #[error("Storage path contains an invalid segment.")]
    InvalidSegment,
    #[error("Storage directory segment is invalid.")]
    InvalidDirectorySegment,
}

pub fn normalize_path(path: &str) -> Result<String, InvalidStoragePath> {
    if path.is_empty() || path.contains('\0') || path.starts_with('/') || path.contains('\\') {
        return Err(InvalidStoragePath::NotRelative);
    }
    if path.split('/').any(|segment| matches!(segment, "" | "." | "..")) {
        return Err(InvalidStoragePath::InvalidSegment);
    }

    Ok(path.to_owned())
}

pub fn normalize_segment(segment: &str) -> Result<&str, InvalidStoragePath> {
    if matches!(segment, "" | "." | "..") || segment.contains('/') || segment.contains('\\') {
        return Err(InvalidStoragePath::InvalidDirectorySegment);
    }

    Ok(segment)
}

/// The absolute workspace path, creating the directory (or the file's directory) on request.
pub async fn absolute_path(path: &str, create: bool, path_is_file: bool) -> laravel::Result<PathBuf> {
    let path = normalize_path(path)?;
    let workspace = workspace()?;
    if create {
        let directory = if path_is_file { dirname(&path) } else { path.clone() };
        if !directory.is_empty() {
            workspace.make_directory(&directory).await?;
        }
    }

    workspace.local_path(&path)
}

pub fn disks_share_local_root(left: &str, right: &str) -> bool {
    let config = laravel::config();
    let (Some(DiskConfig::Local(left)), Some(DiskConfig::Local(right))) =
        (config.filesystems.disks.get(left), config.filesystems.disks.get(right))
    else {
        return false;
    };

    let resolve = |root: &Path| {
        let root = config.app.base_path.join(root);
        std::fs::canonicalize(&root).unwrap_or(root)
    };

    trim_separator(&resolve(&left.root)) == trim_separator(&resolve(&right.root))
}

fn trim_separator(path: &Path) -> String {
    path.to_string_lossy()
        .trim_end_matches(std::path::MAIN_SEPARATOR)
        .to_owned()
}

/// Whether the object exists with exactly this size and SHA-256 checksum.
pub async fn object_matches(disk: &StorageDisk, path: &str, size: i64, checksum: &str) -> bool {
    async {
        if !disk.exists(path).await? || i64::try_from(disk.size(path).await?).ok() != Some(size) {
            return Ok::<_, laravel::Error>(false);
        }
        let actual = sha256_stream(disk.read_stream(path).await?.stream).await?;

        Ok(constant_time_eq(checksum, &actual))
    }
    .await
    .unwrap_or(false)
}

/// Removes empty workspace directories from `directory` up to, but excluding, `stop_at`.
pub async fn prune_empty_parents(directory: &str, stop_at: &str) -> laravel::Result<()> {
    let mut directory = if directory == "." {
        String::new()
    } else {
        normalize_path(directory)?
    };
    let stop_at = if stop_at.is_empty() {
        String::new()
    } else {
        normalize_path(stop_at)?
    };
    let workspace = workspace()?;

    while !directory.is_empty() && directory != stop_at {
        let absolute = workspace.local_path(&directory)?;
        let is_empty = match std::fs::read_dir(&absolute) {
            Ok(mut entries) => entries.next().is_none(),
            Err(_) => false,
        };
        if !is_empty {
            break;
        }
        let _ = std::fs::remove_dir(&absolute);
        directory = dirname(&directory);
    }

    Ok(())
}

pub fn dirname(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(parent, _)| parent.to_owned())
        .unwrap_or_default()
}

pub fn basename(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

pub async fn sha256_stream(mut stream: ByteStream) -> laravel::Result<String> {
    let mut hasher = Sha256::new();
    while let Some(chunk) = stream.try_next().await? {
        hasher.update(&chunk);
    }

    Ok(hex::encode(hasher.finalize()))
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }

    Ok(hex::encode(hasher.finalize()))
}

pub fn constant_time_eq(expected: &str, actual: &str) -> bool {
    expected.len() == actual.len()
        && expected
            .bytes()
            .zip(actual.bytes())
            .fold(0u8, |difference, (left, right)| difference | (left ^ right))
            == 0
}

pub fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).expect("the operating system's random number generator failed");

    hex::encode(buffer)
}
