use std::path::{Path, PathBuf};

use laravel::model::update;
use laravel::prelude::*;
use laravel::process::{Process, ProcessTimedOut};
use laravel::queue::{Queueable, job};
use laravel::str;
use laravel::stream::TryStreamExt;
use tokio::io::AsyncWriteExt;

use crate::models::{MediaAsset, StoredUpload};
use crate::services::storage::deletions::internal_queue;
use crate::services::storage::{filesystem, uploads};

/// Stores a frame of a video asset as its JPEG thumbnail. Other assets are left alone.
pub async fn generate(asset: &mut MediaAsset, source_path: Option<&Path>) -> laravel::Result<()> {
    let upload = StoredUpload::query()
        .filter(StoredUpload::id.eq(asset.stored_upload_id))
        .first_or_fail()
        .await?;
    if !upload
        .mime_type
        .as_deref()
        .is_some_and(|mime| mime.starts_with("video/"))
    {
        return Ok(());
    }

    let source = source_path.filter(|path| path.is_file());
    let input = match source {
        Some(path) => path.to_path_buf(),
        None => temporary_file("media-video-").await?,
    };
    let output = temporary_file("media-thumb-").await?;

    let mut thumbnail_path = None;
    let result = async {
        if source.is_none() {
            copy_to_local_file(&upload, &input).await?;
        }
        if !extract_frame(&input, &output, Some("1")).await? {
            extract_frame(&input, &output, None).await?;
        }
        let contents = tokio::fs::read(&output).await.unwrap_or_default();
        if contents.is_empty() {
            return Err(laravel::Error::msg("FFmpeg did not produce a video thumbnail."));
        }

        let path = uploads::put(
            contents,
            &format!("{}/thumbnails", filesystem::dirname(&upload.path)),
            &format!("{}.jpg", str::random(40)),
            Some("image/jpeg"),
        )
        .await?;
        thumbnail_path = Some(path.clone());
        let thumbnail = uploads::find(&path)
            .await?
            .ok_or_else(|| laravel::Error::msg("Stored video thumbnail could not be resolved."))?;

        update!(asset {
            thumbnail_stored_upload_id: Some(thumbnail.id)
        })
        .await?;
        thumbnail_path = None;

        Ok(())
    }
    .await;

    if source.is_none() {
        let _ = tokio::fs::remove_file(&input).await;
    }
    let _ = tokio::fs::remove_file(&output).await;
    if let Some(path) = thumbnail_path {
        let _ = uploads::delete(&path).await;
    }

    result
}

pub async fn dispatch(media_asset_id: &str) -> laravel::Result<()> {
    GenerateMediaVideoThumbnail {
        media_asset_id: media_asset_id.to_owned(),
    }
    .dispatch()
    .on_queue(internal_queue())
    .await?;

    Ok(())
}

#[derive(Queueable)]
pub struct GenerateMediaVideoThumbnail {
    pub media_asset_id: String,
}

#[job(tries = 3, timeout = 630.seconds())]
impl GenerateMediaVideoThumbnail {
    pub async fn handle(self) -> laravel::Result<()> {
        let asset = MediaAsset::query()
            .filter(MediaAsset::id.eq(&self.media_asset_id))
            .first()
            .await?;
        let Some(mut asset) = asset.filter(|asset| asset.thumbnail_stored_upload_id.is_none()) else {
            return Ok(());
        };

        if let Err(error) = generate(&mut asset, None).await {
            tracing::warn!(media_id = %self.media_asset_id, %error, "Video thumbnail generation failed.");
            return Err(error);
        }

        Ok(())
    }
}

async fn copy_to_local_file(upload: &StoredUpload, destination: &Path) -> laravel::Result<()> {
    let stage_error = || laravel::Error::msg("Unable to stage the video for thumbnail generation.");
    let read = uploads::read_stream(&upload.path).await?.ok_or_else(stage_error)?;
    let mut target = tokio::fs::File::create(destination).await.map_err(|_| stage_error())?;

    let mut stream = read.stream;
    while let Some(chunk) = stream
        .try_next()
        .await
        .map_err(|_| laravel::Error::msg("Unable to stage the complete video for thumbnail generation."))?
    {
        target
            .write_all(&chunk)
            .await
            .map_err(|_| laravel::Error::msg("Unable to stage the complete video for thumbnail generation."))?;
    }
    target.flush().await?;

    Ok(())
}

async fn extract_frame(input: &Path, output: &Path, seek: Option<&str>) -> laravel::Result<bool> {
    let mut command: Vec<String> = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y"]
        .map(str::to_owned)
        .to_vec();
    if let Some(seek) = seek {
        command.extend(["-ss".to_owned(), seek.to_owned()]);
    }
    command.extend(
        [
            "-i",
            &input.to_string_lossy(),
            "-frames:v",
            "1",
            "-vf",
            "scale=640:640:force_original_aspect_ratio=decrease",
            "-q:v",
            "3",
            "-f",
            "image2",
            &output.to_string_lossy(),
        ]
        .map(str::to_owned),
    );

    let successful = match Process::new(command).timeout(30.seconds()).run().await {
        Ok(result) => result.successful(),
        Err(error) if error.downcast_ref::<ProcessTimedOut>().is_some() => return Err(error),
        Err(_) => false,
    };

    Ok(successful
        && tokio::fs::metadata(output)
            .await
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0))
}

async fn temporary_file(prefix: &str) -> laravel::Result<PathBuf> {
    let path = std::env::temp_dir().join(format!("{prefix}{}", str::random(6)));
    tokio::fs::File::create(&path)
        .await
        .map_err(|_| laravel::Error::msg("Unable to allocate temporary video thumbnail files."))?;

    Ok(path)
}
