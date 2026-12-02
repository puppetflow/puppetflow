use laravel::cache;
use laravel::errors::Status;
use laravel::http::{Request, StatusCode};
use laravel::prelude::*;
use laravel::validation::InvalidInput;
use serde_json::json;

use crate::models::{FlowRunArtifact, StorageUploadReservation, StoredUpload};
use crate::proprietary::services::feature_flags;
use crate::services::storage::deletions::STATUS_READY;

const LOCK_NAME: &str = "instance-storage:quota-admission";

pub const RESERVATION_PENDING: &str = "pending";

#[derive(Debug, thiserror::Error, Status)]
#[error("Instance storage quota exceeded. Delete stored files or request more storage.")]
#[status(422)]
pub struct InstanceStorageQuotaExceeded {
    pub used_bytes: i64,
    pub requested_bytes: i64,
    pub limit_bytes: i64,
}

/// Answers with the quota message: JSON for API clients, a `storage` error on the previous page otherwise.
pub fn render_quota_exceeded(
    error: &InstanceStorageQuotaExceeded,
    request: &Request,
    _: StatusCode,
) -> Option<Response> {
    let message = error.to_string();
    if request.wants_json() {
        return Some((StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "message": message }))).into_response());
    }

    Some(
        Redirect::back()
            .with_errors(InvalidInput::new().with("storage", message))
            .into_response(),
    )
}

pub async fn limit_bytes() -> laravel::Result<i64> {
    Ok(feature_flags::limit("instance_storage_limit_bytes").await?.max(0))
}

pub async fn used_bytes() -> laravel::Result<i64> {
    let uploads: Option<i64> = StoredUpload::query()
        .filter(StoredUpload::status.eq(STATUS_READY))
        .sum(StoredUpload::size_bytes)
        .await?;
    let artifacts: Option<i64> = FlowRunArtifact::query()
        .filter(FlowRunArtifact::status.eq(STATUS_READY))
        .sum(FlowRunArtifact::size_bytes)
        .await?;
    let reservations: Option<i64> = StorageUploadReservation::query()
        .filter(
            StorageUploadReservation::status.eq(RESERVATION_PENDING)
                & StorageUploadReservation::expires_at.gt(laravel::now().timestamp()),
        )
        .sum(StorageUploadReservation::expected_bytes)
        .await?;

    Ok(uploads.unwrap_or(0) + artifacts.unwrap_or(0) + reservations.unwrap_or(0))
}

/// Runs `callback` once the bytes it adds fit in the instance quota. With a quota, admissions are
/// serialized so concurrent writers can't overshoot it together.
pub async fn admit<T, D, DF, C, CF>(delta: D, callback: C) -> laravel::Result<T>
where
    D: FnOnce() -> DF,
    DF: Future<Output = laravel::Result<i64>>,
    C: FnOnce() -> CF,
    CF: Future<Output = laravel::Result<T>>,
{
    let limit = limit_bytes().await?;
    if limit <= 0 {
        return callback().await;
    }

    cache::lock(LOCK_NAME, 300.seconds())?
        .block(30.seconds())
        .get(move || async move {
            let delta = delta().await?.max(0);
            if delta > 0 {
                let used = used_bytes().await?;
                if used + delta > limit {
                    return Err(InstanceStorageQuotaExceeded {
                        used_bytes: used,
                        requested_bytes: delta,
                        limit_bytes: limit,
                    }
                    .into());
                }
            }

            callback().await
        })
        .await
}
