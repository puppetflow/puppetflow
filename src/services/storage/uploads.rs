use laravel::cache;
use laravel::db;
use laravel::http::UploadedFile;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::storage::{Bytes, Contents, FileResponse, ReadFile};

use crate::models::{MediaAsset, StoredUpload};
use crate::services::storage::deletions::{self, STATUS_READY};
use crate::services::storage::filesystem::{self, StorageDisk};
use crate::services::storage::quota;
use crate::support::like::like;
use crate::support::mime;

const RASTER_EXTENSIONS: [(&str, &str); 4] = [
    ("image/jpeg", "jpg"),
    ("image/png", "png"),
    ("image/gif", "gif"),
    ("image/webp", "webp"),
];

const SERVED_RASTER_EXTENSIONS: [(&str, &[&str]); 4] = [
    ("image/jpeg", &["jpg", "jpeg"]),
    ("image/png", &["png"]),
    ("image/gif", &["gif"]),
    ("image/webp", &["webp"]),
];

#[derive(Debug, thiserror::Error)]
pub enum InvalidUpload {
    #[error("Uploaded image must be JPEG, PNG, GIF, or WebP.")]
    RasterImage,
    #[error("Upload path must be a non-empty relative path.")]
    NotRelative,
    #[error("Upload path contains an invalid segment.")]
    InvalidSegment,
    #[error("Upload filename is invalid.")]
    Filename,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageLocation {
    pub disk: String,
    pub storage_path: String,
}

/// How the uploads route answers for a stored upload.
pub enum UploadDelivery {
    File(FileResponse),
    Redirect(String),
}

struct Metadata {
    size_bytes: i64,
    mime_type: Option<String>,
    checksum_sha256: String,
}

pub async fn store_raster_image(file: &UploadedFile, directory: &str) -> laravel::Result<String> {
    let extension = mime::detect_file(file.path().to_owned())
        .await
        .and_then(|mime| RASTER_EXTENSIONS.iter().find(|(raster, _)| *raster == mime))
        .map(|(_, extension)| *extension)
        .ok_or(InvalidUpload::RasterImage)?;

    store(file, directory, &format!("{}.{extension}", filesystem::random_hex(20))).await
}

pub async fn store(file: &UploadedFile, directory: &str, filename: &str) -> laravel::Result<String> {
    let path = format!("{}/{}", normalize_path(directory)?, normalize_filename(filename)?);
    let disk_name = selected_disk_name()?;
    let storage_path = versioned_storage_path(&path)?;
    let source_size = i64::try_from(file.size())?;
    let source = file.path().to_owned();
    let (source_checksum, mime_type) = tokio::task::spawn_blocking(move || {
        Ok::<_, std::io::Error>((filesystem::sha256_file(&source)?, mime::detect_path(&source)))
    })
    .await
    .map_err(|_| laravel::Error::msg("Unable to inspect uploaded file."))??;

    write_and_persist(
        &path,
        &disk_name,
        &storage_path,
        async |disk| disk.put_upload(&storage_path, file).await,
        mime_type.map(str::to_owned),
        source_size,
        &source_checksum,
    )
    .await?;

    Ok(path)
}

pub async fn put(
    contents: impl Contents,
    directory: &str,
    filename: &str,
    mime_type: Option<&str>,
) -> laravel::Result<String> {
    let path = format!("{}/{}", normalize_path(directory)?, normalize_filename(filename)?);
    let disk_name = selected_disk_name()?;
    let storage_path = versioned_storage_path(&path)?;
    let contents = contents.into_bytes();
    let checksum = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&contents));
    let size = i64::try_from(contents.len())?;

    write_and_persist(
        &path,
        &disk_name,
        &storage_path,
        async |disk| disk.put(&storage_path, contents).await,
        mime_type.map(str::to_owned),
        size,
        &checksum,
    )
    .await?;

    Ok(path)
}

/// The location a client uploads to directly before the object is registered.
pub fn allocate_direct_target(path: &str) -> laravel::Result<StorageLocation> {
    let path = normalize_path(path)?;

    Ok(StorageLocation {
        disk: selected_disk_name()?,
        storage_path: versioned_storage_path(&path)?,
    })
}

pub async fn register_verified_object(
    path: &str,
    disk: &str,
    storage_path: &str,
    size_bytes: i64,
    mime_type: Option<String>,
    checksum_sha256: &str,
) -> laravel::Result<StoredUpload> {
    let path = normalize_path(path)?;
    let metadata = Metadata {
        size_bytes,
        mime_type,
        checksum_sha256: checksum_sha256.to_owned(),
    };

    persist_metadata(&path, disk, storage_path, &metadata).await
}

pub async fn queue_physical_deletions(locations: &[StorageLocation]) -> laravel::Result<()> {
    if locations.is_empty() {
        return Ok(());
    }

    let ids = db::transaction(async |_| {
        let mut ids = Vec::with_capacity(locations.len());
        for location in locations {
            ids.push(deletions::stage(&location.disk, &location.storage_path).await?);
        }

        Ok(ids)
    })
    .await?;
    deletions::dispatch(ids).await;

    Ok(())
}

pub async fn contents(path: &str) -> laravel::Result<Option<Bytes>> {
    let Some(upload) = find(path).await? else {
        return Ok(None);
    };

    filesystem::disk(&upload.disk)?
        .get_if_exists(&upload.storage_path)
        .await
}

pub async fn read_stream(path: &str) -> laravel::Result<Option<ReadFile>> {
    let Some(upload) = find(path).await? else {
        return Ok(None);
    };
    let disk = filesystem::disk(&upload.disk)?;
    if !disk.exists(&upload.storage_path).await? {
        return Ok(None);
    }

    Ok(Some(disk.read_stream(&upload.storage_path).await?))
}

pub async fn exists(path: &str) -> laravel::Result<bool> {
    match find(path).await? {
        Some(upload) => filesystem::disk(&upload.disk)?.exists(&upload.storage_path).await,
        None => Ok(false),
    }
}

pub async fn delete(path: &str) -> laravel::Result<()> {
    let path = normalize_path(path)?;
    let Some(upload) = StoredUpload::query()
        .filter(StoredUpload::path.eq(&path))
        .first()
        .await?
    else {
        return Ok(());
    };

    let ids = db::transaction(async |_| {
        let id = deletions::stage(&upload.disk, &upload.storage_path).await?;
        upload.delete().await?;

        Ok(vec![id])
    })
    .await?;
    deletions::dispatch(ids).await;

    Ok(())
}

pub async fn delete_directory(path: &str) -> laravel::Result<()> {
    let path = normalize_path(path)?;
    let uploads = StoredUpload::query()
        .filter(StoredUpload::path.eq(&path) | like(StoredUpload::path, format!("{path}/%"))?)
        .get()
        .await?;
    if uploads.is_empty() {
        return Ok(());
    }

    let ids = db::transaction(async |_| {
        let mut ids = Vec::with_capacity(uploads.len());
        for upload in &uploads {
            ids.push(deletions::stage(&upload.disk, &upload.storage_path).await?);
            upload.clone().delete().await?;
        }

        Ok(ids)
    })
    .await?;
    deletions::dispatch(ids).await;

    Ok(())
}

pub async fn copy(source: &str, destination: &str) -> laravel::Result<()> {
    let source = find(source)
        .await?
        .ok_or_else(|| laravel::Error::msg("Uploaded source file is not indexed."))?;
    let destination = normalize_path(destination)?;
    let target_disk_name = selected_disk_name()?;
    let target_path = versioned_storage_path(&destination)?;
    let read = filesystem::disk(&source.disk)?
        .read_stream(&source.storage_path)
        .await
        .map_err(|_| laravel::Error::msg("Unable to read uploaded source file."))?;

    write_and_persist(
        &destination,
        &target_disk_name,
        &target_path,
        async |disk| disk.write_stream(&target_path, read.stream).await,
        source.mime_type.clone(),
        source.size_bytes,
        &source.checksum_sha256,
    )
    .await
}

/// The public URL of an upload, served by the `uploads.show` route.
pub fn url(path: &str, version: Option<i64>) -> laravel::Result<String> {
    let url = format!("/uploads/{}", normalize_path(path)?);

    Ok(match version {
        Some(version) => format!("{url}?v={version}"),
        None => url,
    })
}

pub async fn find(path: &str) -> laravel::Result<Option<StoredUpload>> {
    let Ok(path) = normalize_path(path) else {
        return Ok(None);
    };

    StoredUpload::query()
        .filter(StoredUpload::path.eq(&path) & StoredUpload::status.eq(STATUS_READY))
        .first()
        .await
}

/// What the uploads route serves for `path`: only raster images that aren't media library assets.
pub async fn delivery(path: &str) -> laravel::Result<Option<UploadDelivery>> {
    let Some(upload) = find(path).await? else {
        return Ok(None);
    };
    if MediaAsset::query()
        .filter(MediaAsset::stored_upload_id.eq(upload.id))
        .exists()
        .await?
    {
        return Ok(None);
    }

    let extension = upload
        .path
        .rsplit_once('.')
        .filter(|(_, extension)| !extension.contains('/'))
        .map(|(_, extension)| extension.to_lowercase())
        .unwrap_or_default();
    let mime_type = upload.mime_type.clone().unwrap_or_default();
    let allowed = SERVED_RASTER_EXTENSIONS
        .iter()
        .find(|(raster, _)| *raster == mime_type)
        .is_some_and(|(_, extensions)| extensions.contains(&extension.as_str()));
    if !allowed {
        return Ok(None);
    }

    let disk = filesystem::disk(&upload.disk)?;
    if !disk.exists(&upload.storage_path).await? {
        return Ok(None);
    }
    if disk.is_local() {
        return Ok(Some(UploadDelivery::File(
            disk.response(&upload.storage_path)?.content_type(mime_type),
        )));
    }

    Ok(Some(UploadDelivery::Redirect(
        disk.temporary_url(&upload.storage_path, 5.minutes()).await?,
    )))
}

pub async fn index_local(path: &str, disk_name: &str) -> laravel::Result<Option<StoredUpload>> {
    let path = normalize_path(path)?;
    let storage_path = storage_path(&path)?;
    if !filesystem::disk(disk_name)?.exists(&storage_path).await? {
        return Ok(None);
    }

    Ok(Some(
        persist_verified(&path, disk_name, &storage_path, None, None, None).await?,
    ))
}

pub async fn local_source_exists(path: &str) -> laravel::Result<bool> {
    let path = normalize_path(path)?;

    filesystem::local_disk()?.exists(&storage_path(&path)?).await
}

pub async fn migrate(upload: &mut StoredUpload, target_disk_name: &str, delete_source: bool) -> laravel::Result<()> {
    if upload.disk == target_disk_name {
        return Ok(());
    }

    let lock = deletions::location_lock_name(target_disk_name, &upload.storage_path);
    cache::lock(&lock, 300.seconds())?
        .block(30.seconds())
        .get(async || migrate_locked(upload, target_disk_name, delete_source).await)
        .await
}

async fn migrate_locked(upload: &mut StoredUpload, target_disk_name: &str, delete_source: bool) -> laravel::Result<()> {
    let source_disk = filesystem::disk(&upload.disk)?;
    let target_disk = filesystem::disk(target_disk_name)?;
    let read = source_disk
        .read_stream(&upload.storage_path)
        .await
        .map_err(|_| laravel::Error::msg(format!("Unable to read upload {}.", upload.path)))?;
    target_disk.write_stream(&upload.storage_path, read.stream).await?;

    let metadata = verified_metadata(&target_disk, &upload.storage_path).await?;
    if metadata.size_bytes != upload.size_bytes
        || !filesystem::constant_time_eq(&upload.checksum_sha256, &metadata.checksum_sha256)
    {
        target_disk.delete(&upload.storage_path).await?;
        return Err(laravel::Error::msg(format!(
            "Upload {} failed target storage verification.",
            upload.path
        )));
    }

    let source_disk_name = upload.disk.clone();
    let storage_path = upload.storage_path.clone();
    let ids = db::transaction(async |_| {
        update!(upload { disk: target_disk_name }).await?;
        if delete_source {
            return Ok(vec![deletions::stage(&source_disk_name, &storage_path).await?]);
        }

        Ok(Vec::new())
    })
    .await?;
    deletions::dispatch(ids).await;

    Ok(())
}

pub fn normalize_path(path: &str) -> Result<String, InvalidUpload> {
    if path.is_empty() || path.contains('\0') || path.starts_with('/') || path.contains('\\') {
        return Err(InvalidUpload::NotRelative);
    }
    if path.split('/').any(|segment| matches!(segment, "" | "." | "..")) {
        return Err(InvalidUpload::InvalidSegment);
    }

    Ok(path.to_owned())
}

fn normalize_filename(filename: &str) -> Result<&str, InvalidUpload> {
    if matches!(filename, "" | "." | "..") || filename.contains('/') || filename.contains('\0') {
        return Err(InvalidUpload::Filename);
    }

    Ok(filename)
}

pub fn selected_disk_name() -> laravel::Result<String> {
    filesystem::durable_disk_name()
}

fn storage_path(path: &str) -> Result<String, InvalidUpload> {
    Ok(format!("uploads/{}", normalize_path(path)?))
}

fn versioned_storage_path(path: &str) -> Result<String, InvalidUpload> {
    let storage_path = storage_path(path)?;

    Ok(format!(
        "{}/.versions/{}-{}",
        filesystem::dirname(&storage_path),
        filesystem::random_hex(20),
        filesystem::basename(&storage_path)
    ))
}

async fn write_and_persist(
    path: &str,
    disk_name: &str,
    storage_path: &str,
    write: impl AsyncFnOnce(&StorageDisk) -> laravel::Result<()>,
    mime_type: Option<String>,
    expected_size: i64,
    expected_checksum: &str,
) -> laravel::Result<()> {
    let disk = filesystem::disk(disk_name)?;
    let result = async {
        write(&disk).await?;
        persist_verified(
            path,
            disk_name,
            storage_path,
            mime_type,
            Some(expected_size),
            Some(expected_checksum),
        )
        .await
    }
    .await;

    if let Err(error) = result {
        let _ = disk.delete(storage_path).await;
        return Err(error);
    }

    Ok(())
}

async fn persist_verified(
    path: &str,
    disk_name: &str,
    storage_path: &str,
    verified_mime_type: Option<String>,
    expected_size: Option<i64>,
    expected_checksum: Option<&str>,
) -> laravel::Result<StoredUpload> {
    let disk = filesystem::disk(disk_name)?;
    let previous = StoredUpload::query()
        .filter(StoredUpload::path.eq(path))
        .first()
        .await?;

    let result = async {
        let mut metadata = verified_metadata(&disk, storage_path).await?;
        if expected_size.is_some_and(|size| size != metadata.size_bytes)
            || expected_checksum
                .is_some_and(|checksum| !filesystem::constant_time_eq(checksum, &metadata.checksum_sha256))
        {
            return Err(laravel::Error::msg(
                "Uploaded file failed durable storage verification.",
            ));
        }
        if verified_mime_type.is_some() {
            metadata.mime_type = verified_mime_type;
        }
        let size_bytes = metadata.size_bytes;

        quota::admit(
            async || Ok(size_bytes - ready_size(path).await?),
            async || persist_metadata(path, disk_name, storage_path, &metadata).await,
        )
        .await
    }
    .await;

    if result.is_err()
        && previous
            .as_ref()
            .is_none_or(|previous| previous.disk != disk_name || previous.storage_path != storage_path)
    {
        let _ = disk.delete(storage_path).await;
    }

    result
}

async fn persist_metadata(
    path: &str,
    disk_name: &str,
    storage_path: &str,
    metadata: &Metadata,
) -> laravel::Result<StoredUpload> {
    db::transaction(async |_| {
        let current = StoredUpload::query()
            .filter(StoredUpload::path.eq(path))
            .lock_for_update()
            .first()
            .await?;
        let Some(mut current) = current else {
            return create!(StoredUpload {
                path,
                storage_path,
                disk: disk_name,
                size_bytes: metadata.size_bytes,
                mime_type: metadata.mime_type.clone(),
                checksum_sha256: &metadata.checksum_sha256,
                status: STATUS_READY,
            })
            .await;
        };

        let previous_disk = current.disk.clone();
        let previous_storage_path = current.storage_path.clone();
        update!(current {
            storage_path,
            disk: disk_name,
            size_bytes: metadata.size_bytes,
            mime_type: metadata.mime_type.clone(),
            checksum_sha256: &metadata.checksum_sha256,
            status: STATUS_READY,
        })
        .await?;
        if previous_disk != disk_name || previous_storage_path != storage_path {
            let id = deletions::stage(&previous_disk, &previous_storage_path).await?;
            deletions::dispatch(vec![id]).await;
        }

        Ok(current)
    })
    .await
}

async fn ready_size(path: &str) -> laravel::Result<i64> {
    let size: Option<i64> = StoredUpload::query()
        .filter(StoredUpload::path.eq(path) & StoredUpload::status.eq(STATUS_READY))
        .value(StoredUpload::size_bytes)
        .await?;

    Ok(size.unwrap_or(0))
}

async fn verified_metadata(disk: &StorageDisk, storage_path: &str) -> laravel::Result<Metadata> {
    if !disk.exists(storage_path).await? {
        return Err(laravel::Error::msg("Uploaded file is missing after storage write."));
    }
    let read = disk
        .read_stream(storage_path)
        .await
        .map_err(|_| laravel::Error::msg("Unable to verify uploaded file."))?;
    let checksum_sha256 = filesystem::sha256_stream(read.stream).await?;

    Ok(Metadata {
        size_bytes: i64::try_from(disk.size(storage_path).await?)?,
        mime_type: disk.mime_type(storage_path).await?,
        checksum_sha256,
    })
}
