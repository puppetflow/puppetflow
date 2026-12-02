use std::collections::HashMap;

use laravel::prelude::*;
use serde_json::{Map, Value, json};

use crate::models::{MediaAsset, StoredUpload, User};
use crate::proprietary::policies::MediaAssetPolicy;
use crate::services::media::preview;
use crate::support::json;

const DEFAULT_MIME_TYPE: &str = "application/octet-stream";

/// The explorer item of an asset, as the sidebar trees list it. Expects `stored_upload` loaded.
pub fn compact(asset: &MediaAsset) -> Value {
    let mime = mime_type(asset);

    json!({
        "id": asset.id,
        "name": asset.name,
        "visibility": asset.visibility,
        "owner_id": asset.user_id,
        "team_id": asset.team_id,
        "folder_id": asset.folder_id,
        "mime_type": mime,
        "thumbnail_url": thumbnail_url(asset, &mime),
    })
}

/// The generated video frame or the inline image that cards and selectors show.
pub fn thumbnail_url(asset: &MediaAsset, mime: &str) -> Option<String> {
    if mime.starts_with("video/") && asset.thumbnail_stored_upload_id.is_some() {
        return Some(format!("/media-library/media/{}/thumbnail", asset.id));
    }

    (mime.starts_with("image/") && preview::supports_inline(Some(mime)))
        .then(|| format!("/media-library/media/{}/preview", asset.id))
}

/// The explorer result and metadata modal of an asset.
pub async fn full(asset: &MediaAsset, actor: &User) -> laravel::Result<Value> {
    Ok(full_many(std::slice::from_ref(asset), actor).await?.remove(0))
}

pub async fn full_many(assets: &[MediaAsset], actor: &User) -> laravel::Result<Vec<Value>> {
    let owners = owner_names(assets).await?;
    let uploads = uploads_of(assets).await?;

    let mut projected = Vec::with_capacity(assets.len());
    for asset in assets {
        let upload = asset
            .stored_upload
            .try_loaded()
            .or_else(|| uploads.get(&asset.stored_upload_id));
        let mime = upload
            .and_then(|upload| upload.mime_type.clone())
            .unwrap_or_else(|| DEFAULT_MIME_TYPE.to_owned());

        let Value::Object(mut item) = json!({
            "id": asset.id,
            "name": asset.name,
            "visibility": asset.visibility,
            "owner_id": asset.user_id,
            "team_id": asset.team_id,
            "folder_id": asset.folder_id,
            "mime_type": mime,
            "thumbnail_url": thumbnail_url(asset, &mime),
        }) else {
            unreachable!();
        };
        let url = if preview::supports_inline(Some(&mime)) {
            format!("/media-library/media/{}/preview", asset.id)
        } else {
            format!("/media-library/media/{}/download", asset.id)
        };
        let extra: Map<String, Value> = [
            ("original_filename", json!(asset.original_filename)),
            ("extension", json!(extension(&asset.original_filename))),
            ("size_bytes", json!(upload.map(|upload| upload.size_bytes))),
            ("url", json!(url)),
            (
                "download_url",
                json!(format!("/media-library/media/{}/download", asset.id)),
            ),
            ("alt_text", json!(asset.alt_text)),
            ("description", json!(asset.description)),
            (
                "tags",
                asset
                    .tags
                    .as_ref()
                    .cloned()
                    .filter(|tags| !tags.is_null())
                    .unwrap_or_else(|| json!([])),
            ),
            (
                "owner",
                owners.get(&asset.user_id).map_or(
                    Value::Null,
                    |name| json!({ "id": asset.user_id, "name": name, "icon_url": null }),
                ),
            ),
            ("can_manage", json!(actor.can(MediaAssetPolicy::update, asset).await?)),
            (
                "can_transfer_ownership",
                json!(actor.can(MediaAssetPolicy::transfer_ownership, asset).await?),
            ),
            ("updated_at", json!(asset.updated_at.as_ref().map(json::format))),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
        item.extend(extra);

        projected.push(Value::Object(item));
    }

    Ok(projected)
}

pub fn mime_type(asset: &MediaAsset) -> String {
    asset
        .stored_upload
        .try_loaded()
        .and_then(|upload| upload.mime_type.clone())
        .unwrap_or_else(|| DEFAULT_MIME_TYPE.to_owned())
}

/// The extension of a file name the way `pathinfo` reads it, or `None` without one.
pub fn extension(filename: &str) -> Option<String> {
    let basename = filename.rsplit('/').next().unwrap_or(filename);

    basename
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_owned())
        .filter(|extension| !extension.is_empty())
}

async fn owner_names(assets: &[MediaAsset]) -> laravel::Result<HashMap<String, String>> {
    let mut ids: Vec<&str> = assets.iter().map(|asset| asset.user_id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let users = User::query().filter(User::id.is_in(ids)).get().await?;

    Ok(users.into_iter().map(|user| (user.id, user.name)).collect())
}

async fn uploads_of(assets: &[MediaAsset]) -> laravel::Result<HashMap<i64, StoredUpload>> {
    let ids: Vec<i64> = assets
        .iter()
        .filter(|asset| !asset.stored_upload.is_loaded())
        .map(|asset| asset.stored_upload_id)
        .collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }

    let uploads = StoredUpload::query().filter(StoredUpload::id.is_in(ids)).get().await?;

    Ok(uploads.into_iter().map(|upload| (upload.id, upload)).collect())
}
