use std::collections::HashMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use laravel::db;
use laravel::model::{create, update};
use laravel::prelude::*;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::models::{MediaAsset, StorageUploadReservation, User};
use crate::proprietary::services::licensing::iso8601;
use crate::services::media::location::MediaLocation;
use crate::services::media::s3::{Bucket, UploadChecksum};
use crate::services::media::{storage, thumbnail, transport};
use crate::services::storage::uploads::{self, StorageLocation};
use crate::services::storage::{filesystem, quota};
use crate::support::ids;

const EXPIRES_MINUTES: i64 = 10;

pub const STATUS_PENDING: &str = "pending";
pub const STATUS_COMPLETED: &str = "completed";
pub const STATUS_CANCELLED: &str = "cancelled";

const INVALID_MANIFEST: &str = "The upload manifest is invalid.";
const NOT_COMPLETABLE: &str = "This upload can no longer be completed.";

/// A file the browser announces before uploading it straight to the bucket.
#[derive(Clone, Debug, Deserialize)]
pub struct DirectUploadFile {
    pub name: String,
    pub size: i64,
    pub mime_type: String,
    pub checksum_sha256: String,
    pub checksum_md5: Option<String>,
}

struct ManifestFile {
    name: String,
    size: i64,
    mime_type: String,
    checksum_sha256: String,
    checksum_md5: Option<String>,
    path: String,
    storage_path: String,
}

/// Reserves quota for the files and signs one upload URL per file. Answers `{ reservation_id,
/// expires_at, uploads: [{ url, method, headers }] }`.
pub async fn initiate(
    actor: &User,
    workspace_id: &str,
    location: &MediaLocation,
    files: &[DirectUploadFile],
) -> laravel::Result<Value> {
    if transport::current() != transport::PRESIGNED {
        return Err(laravel::abort_with(
            409,
            "Direct uploads are not available for the configured storage.",
        ));
    }
    let disk = uploads::selected_disk_name()?;
    let Some(bucket) = Bucket::open(&disk).await else {
        return Err(laravel::abort_with(
            409,
            "Direct uploads require S3-compatible storage.",
        ));
    };
    let checksum_algorithm = transport::checksum_algorithm();
    let expires_at = (laravel::now() + EXPIRES_MINUTES.minutes()).timestamp();

    let mut manifest = Vec::with_capacity(files.len());
    let mut instructions = Vec::with_capacity(files.len());
    for file in files {
        let logical_path = storage::allocate_path(workspace_id, &file.name);
        let target = uploads::allocate_direct_target(&logical_path)?;
        if target.disk != disk {
            return Err(laravel::abort_with(
                409,
                "The configured storage changed during upload initialization.",
            ));
        }
        let mime_type = if file.mime_type.trim().is_empty() {
            "application/octet-stream".to_owned()
        } else {
            file.mime_type.clone()
        };
        let checksum = if checksum_algorithm == transport::CHECKSUM_MD5 {
            UploadChecksum::Md5(hex_to_base64(file.checksum_md5.as_deref().unwrap_or_default()))
        } else {
            UploadChecksum::Sha256(hex_to_base64(&file.checksum_sha256))
        };
        let signed = bucket
            .presign_upload(
                &target.storage_path,
                std::time::Duration::from_secs(EXPIRES_MINUTES as u64 * 60),
                &mime_type,
                &checksum,
            )
            .await?;

        manifest.push(json!({
            "name": file.name,
            "size": file.size,
            "mime_type": mime_type,
            "checksum_sha256": file.checksum_sha256.to_lowercase(),
            "checksum_md5": (checksum_algorithm == transport::CHECKSUM_MD5)
                .then(|| file.checksum_md5.as_ref().map(|md5| md5.to_lowercase()))
                .flatten(),
            "path": logical_path,
            "storage_path": target.storage_path,
        }));
        let mut headers: serde_json::Map<String, Value> = signed
            .headers
            .into_iter()
            .filter(|(name, _)| {
                !matches!(
                    name.to_ascii_lowercase().as_str(),
                    "host" | "content-length" | "content-type"
                )
            })
            .map(|(name, value)| (name, Value::String(value)))
            .collect();
        headers.insert("Content-Type".to_owned(), Value::String(mime_type));
        instructions.push(json!({
            "url": signed.url,
            "method": "PUT",
            "headers": headers,
        }));
    }

    let expected_bytes: i64 = files.iter().map(|file| file.size).sum();
    let payload = json!({
        "location": {
            "user_id": location.user_id,
            "visibility": location.visibility,
            "team_id": location.team_id,
            "folder_id": location.folder_id,
        },
        "files": manifest,
    });
    let reservation = quota::admit(
        async || Ok(expected_bytes),
        async || {
            create!(StorageUploadReservation {
                id: ids::generate(StorageUploadReservation::ID_PREFIX),
                workspace_id,
                user_id: &actor.id,
                disk: &disk,
                status: STATUS_PENDING,
                expected_bytes,
                payload,
                expires_at,
            })
            .await
        },
    )
    .await?;

    Ok(json!({
        "reservation_id": reservation.id,
        "expires_at": iso8601(&expires_at),
        "uploads": instructions,
    }))
}

/// Checks the uploaded objects against the reservation and creates their assets. Completing twice
/// answers the assets of the first completion.
pub async fn complete(reservation: &StorageUploadReservation, actor: &User) -> laravel::Result<Vec<MediaAsset>> {
    if reservation.user_id != actor.id {
        return Err(laravel::abort(404));
    }

    let reservation = StorageUploadReservation::query()
        .filter(StorageUploadReservation::id.eq(&reservation.id))
        .first_or_fail()
        .await?;
    if reservation.status == STATUS_COMPLETED {
        return completed_assets(&reservation).await;
    }
    if reservation.status != STATUS_PENDING {
        return Err(laravel::abort_with(409, NOT_COMPLETABLE));
    }
    if reservation.expires_at < laravel::now().timestamp() {
        return Err(laravel::abort_with(410, "This upload expired before it was completed."));
    }
    let payload = reservation.payload.clone();
    let files = manifest(&payload)?;
    for file in &files {
        verify_object(&reservation.disk, file).await?;
    }

    let (assets, completed_now) = db::transaction_with_attempts(3, async |_| {
        let locked = StorageUploadReservation::query()
            .filter(StorageUploadReservation::id.eq(&reservation.id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        if locked.status == STATUS_COMPLETED {
            return Ok((completed_assets(&locked).await?, false));
        }
        if locked.status != STATUS_PENDING {
            return Err(laravel::abort_with(409, NOT_COMPLETABLE));
        }
        let location = placement(&payload)?;

        let mut assets = Vec::with_capacity(files.len());
        for file in &files {
            let upload = uploads::register_verified_object(
                &file.path,
                &locked.disk,
                &file.storage_path,
                file.size,
                Some(file.mime_type.clone()),
                &file.checksum_sha256,
            )
            .await?;
            assets.push(storage::create_asset(&upload, &locked.workspace_id, &location, &file.name).await?);
        }
        let mut payload = payload.clone();
        payload["media_ids"] = json!(assets.iter().map(|asset| asset.id.clone()).collect::<Vec<_>>());
        update!(StorageUploadReservation::query().filter(StorageUploadReservation::id.eq(&locked.id)) {
            status: STATUS_COMPLETED,
            payload,
        })
        .await?;

        Ok((assets, true))
    })
    .await?;

    if completed_now {
        for (asset, file) in assets.iter().zip(&files) {
            if !file.mime_type.starts_with("video/") {
                continue;
            }
            if let Err(error) = thumbnail::dispatch(&asset.id).await {
                tracing::error!(error = %error, "Unable to dispatch the media video thumbnail.");
            }
        }
    }

    Ok(assets)
}

pub async fn cancel(reservation: &StorageUploadReservation, actor: &User) -> laravel::Result<()> {
    if reservation.user_id != actor.id {
        return Err(laravel::abort(404));
    }

    update!(StorageUploadReservation::query()
        .filter(StorageUploadReservation::id.eq(&reservation.id))
        .filter(StorageUploadReservation::status.eq(STATUS_PENDING)) {
        status: STATUS_CANCELLED,
    })
    .await?;

    Ok(())
}

/// Deletes reservations expired for five minutes, with the objects of those never completed.
/// Returns how many were deleted.
pub async fn cleanup_expired(limit: u64) -> laravel::Result<usize> {
    let reservation_ids: Vec<String> = StorageUploadReservation::query()
        .filter(StorageUploadReservation::expires_at.le((laravel::now() - 5.minutes()).timestamp()))
        .order_by(StorageUploadReservation::expires_at.asc())
        .limit(limit)
        .pluck(StorageUploadReservation::id)
        .await?;

    db::transaction_with_attempts(3, async |_| {
        let locked = StorageUploadReservation::query()
            .filter(StorageUploadReservation::id.is_in(&reservation_ids))
            .order_by(StorageUploadReservation::id.asc())
            .lock_for_update()
            .get()
            .await?;
        let mut locations = Vec::new();
        for reservation in locked
            .iter()
            .filter(|reservation| reservation.status != STATUS_COMPLETED)
        {
            let Some(files) = reservation.payload.get("files").and_then(Value::as_array) else {
                continue;
            };
            for storage_path in files
                .iter()
                .filter_map(|file| file.get("storage_path").and_then(Value::as_str))
            {
                locations.push(StorageLocation {
                    disk: reservation.disk.clone(),
                    storage_path: storage_path.to_owned(),
                });
            }
        }
        uploads::queue_physical_deletions(&locations).await?;
        let ids: Vec<&str> = locked.iter().map(|reservation| reservation.id.as_str()).collect();
        StorageUploadReservation::query()
            .filter(StorageUploadReservation::id.is_in(ids))
            .delete()
            .await?;

        Ok(locked.len())
    })
    .await
}

fn manifest(payload: &Value) -> laravel::Result<Vec<ManifestFile>> {
    let invalid = || laravel::abort_with(422, INVALID_MANIFEST);
    let raw_files = match payload.get("files") {
        Some(Value::Array(files)) => files.clone(),
        Some(Value::Object(files)) => files.values().cloned().collect(),
        _ => return Err(invalid()),
    };

    raw_files
        .iter()
        .map(|file| {
            let text = |key: &str| file.get(key).and_then(Value::as_str).map(str::to_owned);
            let (Some(name), Some(size), Some(mime_type), Some(checksum_sha256), Some(path), Some(storage_path)) = (
                text("name"),
                file.get("size").and_then(Value::as_i64),
                text("mime_type"),
                text("checksum_sha256"),
                text("path"),
                text("storage_path"),
            ) else {
                return Err(invalid());
            };

            Ok(ManifestFile {
                name,
                size,
                mime_type,
                checksum_sha256,
                checksum_md5: text("checksum_md5"),
                path,
                storage_path,
            })
        })
        .collect()
}

fn placement(payload: &Value) -> laravel::Result<MediaLocation> {
    let location = payload.get("location").filter(|location| location.is_object());
    let text = |key: &str| {
        location
            .and_then(|location| location.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let (Some(user_id), Some(visibility)) = (text("user_id"), text("visibility")) else {
        return Err(laravel::abort_with(422, "The upload placement is invalid."));
    };

    Ok(MediaLocation::new(
        user_id,
        visibility,
        text("team_id"),
        text("folder_id"),
    ))
}

async fn verify_object(disk: &str, file: &ManifestFile) -> laravel::Result<()> {
    let Some(bucket) = Bucket::open(disk).await else {
        return Err(laravel::abort_with(
            409,
            "Direct upload verification requires S3-compatible storage.",
        ));
    };
    if bucket.bucket().is_empty() {
        return Err(laravel::abort_with(500, "The cloud storage bucket is not configured."));
    }

    let head = bucket.head(&file.storage_path, file.checksum_md5.is_none()).await?;
    if head.size != Some(file.size) {
        return Err(laravel::abort_with(
            422,
            "The uploaded file size does not match the reservation.",
        ));
    }
    if head.content_type.as_deref() != Some(file.mime_type.as_str()) {
        return Err(laravel::abort_with(
            422,
            "The uploaded file type does not match the reservation.",
        ));
    }
    let valid = match &file.checksum_md5 {
        Some(md5) => head
            .etag
            .is_some_and(|etag| filesystem::constant_time_eq(md5, &etag.trim_matches('"').to_lowercase())),
        None => head
            .checksum_sha256
            .is_some_and(|actual| filesystem::constant_time_eq(&hex_to_base64(&file.checksum_sha256), &actual)),
    };
    if !valid {
        return Err(laravel::abort_with(422, "The uploaded file checksum is invalid."));
    }

    Ok(())
}

async fn completed_assets(reservation: &StorageUploadReservation) -> laravel::Result<Vec<MediaAsset>> {
    let ids: Vec<String> = match reservation.payload.get("media_ids") {
        Some(Value::Array(ids)) => ids
            .iter()
            .filter_map(|id| match id {
                Value::String(id) => Some(id.clone()),
                Value::Number(id) => Some(id.to_string()),
                _ => None,
            })
            .collect(),
        _ => return Ok(Vec::new()),
    };
    let mut assets: HashMap<String, MediaAsset> = MediaAsset::query()
        .filter(MediaAsset::id.is_in(&ids))
        .get()
        .await?
        .into_iter()
        .map(|asset| (asset.id.clone(), asset))
        .collect();

    Ok(ids.iter().filter_map(|id| assets.remove(id)).collect())
}

fn hex_to_base64(hex: &str) -> String {
    STANDARD.encode(hex::decode(hex).unwrap_or_default())
}
