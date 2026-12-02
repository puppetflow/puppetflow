use laravel::db;
use laravel::http::{Streamed, UploadedFile};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::str;
use laravel::stream::TryStreamExt;

use crate::config::puppetflow::Puppetflow;
use crate::models::{MediaAsset, MediaFolder, StoredUpload, User};
use crate::proprietary::policies::{MediaAssetPolicy, MediaFolderPolicy};
use crate::services::data_table::validator::invalid;
use crate::services::media::location::MediaLocation;
use crate::services::media::thumbnail;
use crate::services::storage::{filesystem, uploads};
use crate::support::{ids, storage_path};

const EDITABLE_TEXT_EXTENSIONS: [&str; 50] = [
    "bash",
    "c",
    "cc",
    "cfg",
    "cjs",
    "conf",
    "cpp",
    "cs",
    "css",
    "csv",
    "env",
    "fish",
    "go",
    "gql",
    "graphql",
    "h",
    "hpp",
    "htm",
    "html",
    "ini",
    "java",
    "js",
    "json",
    "jsonl",
    "jsx",
    "less",
    "log",
    "markdown",
    "md",
    "mjs",
    "ndjson",
    "php",
    "properties",
    "py",
    "rb",
    "rs",
    "sass",
    "scss",
    "sh",
    "sql",
    "svg",
    "toml",
    "ts",
    "tsv",
    "tsx",
    "txt",
    "xml",
    "yaml",
    "yml",
    "zsh",
];

const EDITABLE_TEXT_MIME_TYPES: [&str; 11] = [
    "application/ecmascript",
    "application/javascript",
    "application/json",
    "application/sql",
    "application/toml",
    "application/x-httpd-php",
    "application/x-sh",
    "application/x-yaml",
    "application/xml",
    "application/yaml",
    "image/svg+xml",
];

/// Stores a batch of files in one location. When one upload fails, the ones already stored are
/// deleted again.
pub async fn store_many(
    files: &[UploadedFile],
    workspace_id: &str,
    location: &MediaLocation,
) -> laravel::Result<Vec<MediaAsset>> {
    let mut created = Vec::with_capacity(files.len());
    for file in files {
        match store(file, workspace_id, location).await {
            Ok(asset) => created.push(asset),
            Err(error) => {
                db::transaction_with_attempts(3, async |_| {
                    for asset in created.clone() {
                        delete_asset(asset).await?;
                    }

                    Ok(())
                })
                .await?;

                return Err(error);
            }
        }
    }

    Ok(created)
}

pub async fn store(file: &UploadedFile, workspace_id: &str, location: &MediaLocation) -> laravel::Result<MediaAsset> {
    let path = allocate_path(workspace_id, file.client_name());
    let path = uploads::store(file, &filesystem::dirname(&path), filesystem::basename(&path)).await?;

    let created = async {
        let upload = uploads::find(&path)
            .await?
            .ok_or_else(|| laravel::Error::msg("Stored media upload could not be resolved."))?;
        let asset = create_asset(&upload, workspace_id, location, file.client_name()).await?;

        Ok::<_, laravel::Error>((upload, asset))
    }
    .await;
    let (upload, asset) = match created {
        Ok(created) => created,
        Err(error) => {
            uploads::delete(&path).await?;
            return Err(error);
        }
    };

    if upload.mime_type.as_deref().unwrap_or_default().starts_with("video/") {
        thumbnail::dispatch(&asset.id).await?;
    }

    Ok(asset)
}

/// Deletes the given assets and folders of a workspace, which the actor must be allowed to delete.
/// Unknown IDs answer `404`. Returns how many items were deleted.
pub async fn delete_batch(
    actor: &User,
    workspace_id: &str,
    asset_ids: &[String],
    folder_ids: &[String],
) -> laravel::Result<usize> {
    let assets = MediaAsset::query()
        .filter(MediaAsset::workspace_id.eq(workspace_id))
        .filter(MediaAsset::id.is_in(asset_ids))
        .get()
        .await?;
    let folders = MediaFolder::query()
        .filter(MediaFolder::workspace_id.eq(workspace_id))
        .filter(MediaFolder::id.is_in(folder_ids))
        .get()
        .await?;
    laravel::abort_unless(
        assets.len() == asset_ids.len() && folders.len() == folder_ids.len(),
        404,
    )?;
    for asset in &assets {
        actor.authorize(MediaAssetPolicy::delete, asset).await?;
    }
    for folder in &folders {
        actor.authorize(MediaFolderPolicy::delete, folder).await?;
    }

    let count = assets.len() + folders.len();
    db::transaction_with_attempts(3, async |_| {
        for asset in assets.clone() {
            delete_asset(asset).await?;
        }
        for folder in folders.clone() {
            if MediaFolder::query()
                .filter(MediaFolder::id.eq(&folder.id))
                .exists()
                .await?
            {
                delete_folder(folder).await?;
            }
        }

        Ok(())
    })
    .await?;

    Ok(count)
}

/// Deletes an asset row, then its stored files once the transaction commits.
pub async fn delete_asset(asset: MediaAsset) -> laravel::Result<()> {
    let upload_ids: Vec<i64> = [Some(asset.stored_upload_id), asset.thumbnail_stored_upload_id]
        .into_iter()
        .flatten()
        .collect();
    asset.delete().await?;

    let paths: Vec<String> = StoredUpload::query()
        .filter(StoredUpload::id.is_in(upload_ids))
        .pluck(StoredUpload::path)
        .await?;
    for path in paths.into_iter().filter(|path| !path.is_empty()) {
        db::after_commit(async move || uploads::delete(&path).await).await?;
    }

    Ok(())
}

/// Deletes a folder with its subfolders and their assets.
pub async fn delete_folder(folder: MediaFolder) -> laravel::Result<()> {
    let children = MediaFolder::query()
        .filter(MediaFolder::parent_id.eq(&folder.id))
        .order_by(MediaFolder::sort_order.asc())
        .order_by(MediaFolder::name.asc())
        .get()
        .await?;
    for child in children {
        Box::pin(delete_folder(child)).await?;
    }
    let assets = MediaAsset::query()
        .filter(MediaAsset::folder_id.eq(&folder.id))
        .get()
        .await?;
    for asset in assets {
        delete_asset(asset).await?;
    }

    folder.delete().await
}

pub fn allocate_path(workspace_id: &str, filename: &str) -> String {
    let extension = crate::services::media::projector::extension(filename)
        .map(|extension| extension.to_lowercase())
        .filter(|extension| {
            (1..=12).contains(&extension.len())
                && extension
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
        .unwrap_or_else(|| "bin".to_owned());

    format!(
        "workspaces/{}/media/{}.{extension}",
        storage_path::split(workspace_id),
        str::random(40)
    )
}

pub async fn create_asset(
    upload: &StoredUpload,
    workspace_id: &str,
    location: &MediaLocation,
    original_filename: &str,
) -> laravel::Result<MediaAsset> {
    let original_name = safe_filename(original_filename);
    let stem = filename_stem(&original_name);
    let name = if stem.is_empty() { original_name.clone() } else { stem };

    create!(MediaAsset {
        id: ids::generate(MediaAsset::ID_PREFIX),
        workspace_id,
        user_id: &location.user_id,
        visibility: &location.visibility,
        team_id: location.team_id.clone(),
        folder_id: location.folder_id.clone(),
        stored_upload_id: upload.id,
        name,
        original_filename: original_name,
    })
    .await
}

pub async fn text_content(asset: &MediaAsset) -> laravel::Result<String> {
    let upload = upload_of(asset).await?;
    if !is_editable_text_file(upload.mime_type.as_deref(), &asset.original_filename) {
        return Err(invalid("content", "Only UTF-8 text media files can be edited."));
    }

    uploads::contents(&upload.path)
        .await?
        .and_then(|contents| String::from_utf8(contents.to_vec()).ok())
        .ok_or_else(|| invalid("content", "This text file is not valid UTF-8 and cannot be edited."))
}

pub async fn replace_text_content(asset: &mut MediaAsset, contents: &str) -> laravel::Result<()> {
    let upload = upload_of(asset).await?;
    if !is_editable_text_file(upload.mime_type.as_deref(), &asset.original_filename) {
        return Err(invalid("content", "Only UTF-8 text media files can be edited."));
    }

    let max_bytes = laravel::config().section::<Puppetflow>().media.max_upload_bytes;
    if i64::try_from(contents.len()).unwrap_or(i64::MAX) > max_bytes {
        let megabytes = (max_bytes as f64 / 1024.0 / 1024.0).ceil() as i64;
        return Err(invalid(
            "content",
            format!("Text media content may not exceed {megabytes} MB."),
        ));
    }

    uploads::put(
        contents.to_owned(),
        &filesystem::dirname(&upload.path),
        filesystem::basename(&upload.path),
        upload.mime_type.as_deref(),
    )
    .await?;
    update!(asset {
        updated_at: laravel::now()
    })
    .await?;

    Ok(())
}

/// The asset's file, shown inline (preview) or as an attachment (download).
pub async fn stream(asset: &MediaAsset, inline: bool) -> laravel::Result<Response> {
    let upload = upload_of(asset).await?;

    stream_upload(&upload, &asset.original_filename, inline).await
}

pub async fn stream_thumbnail(asset: &MediaAsset) -> laravel::Result<Response> {
    let upload = StoredUpload::query()
        .filter(StoredUpload::id.eq(asset.thumbnail_stored_upload_id.unwrap_or_default()))
        .first_or_fail()
        .await?;

    stream_upload(&upload, &format!("{}-thumbnail.jpg", asset.id), true).await
}

async fn stream_upload(upload: &StoredUpload, filename: &str, inline: bool) -> laravel::Result<Response> {
    let read = uploads::read_stream(&upload.path)
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    let mime = upload
        .mime_type
        .clone()
        .filter(|mime| !mime.is_empty())
        .unwrap_or_else(|| "application/octet-stream".to_owned());

    let mut chunks = read.stream;
    let response = Streamed::channel(async move |sender| {
        while let Some(chunk) = chunks.try_next().await? {
            sender.send(chunk).await?;
        }

        Ok(())
    })
    .content_type(mime)
    .into_response()
    .with_headers([
        ("content-length", upload.size_bytes.to_string()),
        (
            "content-disposition",
            disposition(if inline { "inline" } else { "attachment" }, filename),
        ),
        ("x-content-type-options", "nosniff".to_owned()),
        ("content-security-policy", "default-src 'none'; sandbox".to_owned()),
        ("cache-control", "private, no-store".to_owned()),
    ]);

    Ok(response)
}

/// A `Content-Disposition` header with an ASCII `media` fallback name and the UTF-8 name.
fn disposition(kind: &str, filename: &str) -> String {
    if filename == "media" {
        return format!("{kind}; filename=media");
    }

    format!(
        "{kind}; filename=media; filename*=utf-8''{}",
        urlencoding::encode(filename)
    )
}

async fn upload_of(asset: &MediaAsset) -> laravel::Result<StoredUpload> {
    StoredUpload::query()
        .filter(StoredUpload::id.eq(asset.stored_upload_id))
        .first_or_fail()
        .await
}

fn is_editable_text_file(mime_type: Option<&str>, filename: &str) -> bool {
    let normalized = mime_type
        .map(|mime| mime.split(';').next().unwrap_or_default().trim().to_lowercase())
        .unwrap_or_default();
    let extension = crate::services::media::projector::extension(filename)
        .map(|extension| extension.to_lowercase())
        .unwrap_or_default();

    normalized.starts_with("text/")
        || EDITABLE_TEXT_MIME_TYPES.contains(&normalized.as_str())
        || normalized.ends_with("+json")
        || normalized.ends_with("+xml")
        || EDITABLE_TEXT_EXTENSIONS.contains(&extension.as_str())
}

fn safe_filename(filename: &str) -> String {
    let filename: String = filename
        .chars()
        .filter(|char| !char.is_ascii_control())
        .filter(|char| *char != '/' && *char != '\\')
        .collect();
    let filename = filename.trim();
    if filename.is_empty() {
        return "media".to_owned();
    }

    filename.chars().take(255).collect()
}

/// The file name without its extension, as `pathinfo` reads it.
fn filename_stem(filename: &str) -> String {
    let basename = filename.rsplit('/').next().unwrap_or(filename);

    match basename.rfind('.') {
        Some(index) => basename[..index].to_owned(),
        None => basename.to_owned(),
    }
}
