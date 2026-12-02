// The replay recording storage in this file implements paid Puppetflow features and is licensed under
// the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::io::Read;
use std::path::Path;

use laravel::http::File;
use laravel::prelude::*;

use crate::models::{FlowRun, FlowRunArtifact};
use crate::services::storage::paths::RunPaths;
use crate::services::storage::{filesystem, queries, sniff};

const INLINE_RASTER_EXTENSIONS: [(&str, &[&str]); 4] = [
    ("image/jpeg", &["jpg", "jpeg"]),
    ("image/png", &["png"]),
    ("image/gif", &["gif"]),
    ("image/webp", &["webp"]),
];

/// A workspace artifact file: screenshots that really are raster images show inline, anything
/// else downloads.
pub fn make(path: &Path, kind: &str, filename: &str) -> Response {
    let download_name = filesystem::basename(filename);
    if kind == "screenshots"
        && let Some(mime_type) = verified_raster_mime_type(path, download_name)
    {
        return File::new(path)
            .content_type(mime_type)
            .with_header("x-content-type-options", "nosniff")
            .into_response();
    }

    File::download(path)
        .name(download_name)
        .with_header("x-content-type-options", "nosniff")
        .into_response()
}

pub async fn make_for_run(
    run: &FlowRun,
    paths: &RunPaths,
    kind: &str,
    filename: &str,
) -> laravel::Result<Option<Response>> {
    if let Some(artifact) = queries::artifact(run, kind, filename).await? {
        return make_stored(&artifact, kind, filename, None).await;
    }

    Ok(queries::artifact_absolute_path(run, paths, kind, filename)
        .await?
        .map(|path| make(&path, kind, filename)))
}

pub async fn make_recording(run: &FlowRun, paths: &RunPaths, lastshot: bool) -> laravel::Result<Option<Response>> {
    let artifact = if lastshot {
        queries::recording_lastshot_artifact(run).await?
    } else {
        queries::recording_artifact(run).await?
    };
    let (filename, mime_type) = if lastshot {
        ("lastshot.jpg", "image/jpeg")
    } else {
        ("recording.mp4", "video/mp4")
    };

    if let Some(artifact) = artifact {
        return make_stored(&artifact, "recording", filename, Some(mime_type)).await;
    }

    let exists = if lastshot {
        queries::recording_lastshot_exists(run, paths).await?
    } else {
        queries::recording_exists(run, paths).await?
    };
    if !exists {
        return Ok(None);
    }

    let path = if lastshot {
        paths.absolute_recording_lastshot_path(false).await?
    } else {
        paths.absolute_recording_path(false).await?
    };

    Ok(Some(
        File::new(path)
            .content_type(mime_type)
            .with_header("x-content-type-options", "nosniff")
            .into_response(),
    ))
}

/// The raw capture body as text; the client parses it itself.
pub async fn make_sniff_body(run_id: i64, capture_id: &str) -> laravel::Result<Option<Response>> {
    Ok(sniff::read(run_id, capture_id).await?.map(|body| {
        body.into_response().with_headers([
            ("content-type", "text/plain; charset=utf-8"),
            ("cache-control", "private, no-store"),
            ("x-content-type-options", "nosniff"),
        ])
    }))
}

async fn make_stored(
    artifact: &FlowRunArtifact,
    kind: &str,
    filename: &str,
    forced_inline_mime_type: Option<&str>,
) -> laravel::Result<Option<Response>> {
    let disk = filesystem::disk(&artifact.disk)?;
    if !disk.exists(&artifact.storage_path).await? {
        return Ok(None);
    }
    let download_name = filesystem::basename(filename);

    if let Some(path) = disk.path(&artifact.storage_path) {
        if let Some(mime_type) = forced_inline_mime_type {
            return Ok(Some(
                File::new(path)
                    .content_type(mime_type)
                    .with_header("x-content-type-options", "nosniff")
                    .into_response(),
            ));
        }

        return Ok(Some(make(&path, kind, download_name)));
    }

    // Presigned URLs can't override the response's content type or disposition here, so the
    // object is served with the metadata it was stored with.
    let url = disk.temporary_url(&artifact.storage_path, 5.minutes()).await?;

    Ok(Some(Redirect::to(url).into_response()))
}

fn verified_raster_mime_type(path: &Path, filename: &str) -> Option<&'static str> {
    let extension = extension(filename)?;
    let mime_type = sniff_raster(path)?;

    INLINE_RASTER_EXTENSIONS
        .iter()
        .find(|(raster, _)| *raster == mime_type)
        .filter(|(_, extensions)| extensions.contains(&extension.as_str()))
        .map(|(raster, _)| *raster)
}

fn extension(filename: &str) -> Option<String> {
    let (_, extension) = filename.rsplit_once('.')?;
    (!extension.is_empty()).then(|| extension.to_lowercase())
}

fn sniff_raster(path: &Path) -> Option<&'static str> {
    if !std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return None;
    }
    let mut header = [0u8; 12];
    let read = std::fs::File::open(path).ok()?.read(&mut header).ok()?;
    let header = &header[..read];

    if header.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if header.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if header.len() == 12 && &header[..4] == b"RIFF" && &header[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}
