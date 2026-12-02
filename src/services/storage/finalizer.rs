// The replay recording storage in this file implements paid Puppetflow features and is licensed under
// the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::collections::HashMap;

use laravel::db;
use laravel::model::create;
use serde::Serialize;

use crate::models::{FlowRun, FlowRunArtifact};
use crate::services::storage::deletions::{self, STATUS_READY};
use crate::services::storage::paths::RunPaths;
use crate::services::storage::{accounting, filesystem, quota, recordings};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RunArtifactSummary {
    pub screenshots_count: i32,
    pub downloads_count: i32,
    pub has_recording: bool,
}

#[derive(Clone, Debug)]
struct ExportableFile {
    kind: String,
    relative_path: String,
    workspace_path: String,
    storage_path: String,
    size_bytes: i64,
    mime_type: Option<String>,
    checksum_sha256: String,
}

struct Prepared {
    file: ExportableFile,
    previous_disk: Option<String>,
    previous_storage_path: Option<String>,
}

/// Copies the run's workspace artifacts to durable storage, indexes them, then empties the workspace.
/// The caller holds the run's writer lock.
pub async fn finalize_run(
    run: &mut FlowRun,
    paths: &RunPaths,
    disk_name: Option<&str>,
) -> laravel::Result<RunArtifactSummary> {
    let files = exportable_files(paths).await?;
    let disk_name = match disk_name {
        Some(disk_name) => disk_name.to_owned(),
        None => filesystem::durable_disk_name()?,
    };
    let durable_disk = filesystem::disk(&disk_name)?;
    let existing: HashMap<(String, String), FlowRunArtifact> = FlowRunArtifact::query()
        .filter(FlowRunArtifact::flow_run_id.eq(run.id))
        .get()
        .await?
        .into_iter()
        .map(|artifact| ((artifact.kind.clone(), artifact.relative_path.clone()), artifact))
        .collect();

    let mut written_paths = Vec::new();
    let result = async {
        let workspace = filesystem::workspace()?;
        let mut prepared = Vec::new();
        for file in &files {
            let artifact = existing.get(&(file.kind.clone(), file.relative_path.clone()));
            if !filesystem::object_matches(
                &durable_disk,
                &file.storage_path,
                file.size_bytes,
                &file.checksum_sha256,
            )
            .await
            {
                let read = workspace
                    .read_stream(&file.workspace_path)
                    .await
                    .map_err(|_| laravel::Error::msg("Unable to open an artifact workspace stream."))?;
                durable_disk.write_stream(&file.storage_path, read.stream).await?;
                written_paths.push(file.storage_path.clone());
            }
            if !filesystem::object_matches(
                &durable_disk,
                &file.storage_path,
                file.size_bytes,
                &file.checksum_sha256,
            )
            .await
            {
                return Err(laravel::Error::msg(
                    "Artifact verification failed after durable storage write.",
                ));
            }
            prepared.push(Prepared {
                file: file.clone(),
                previous_disk: artifact.map(|artifact| artifact.disk.clone()),
                previous_storage_path: artifact.map(|artifact| artifact.storage_path.clone()),
            });
        }

        quota::admit(
            async || Ok(artifact_delta(&existing, &files)),
            async || index_artifacts(run.id, &prepared, &disk_name).await,
        )
        .await
    }
    .await;

    let deletion_ids = match result {
        Ok(deletion_ids) => deletion_ids,
        Err(error) => {
            for storage_path in &written_paths {
                let _ = durable_disk.delete(storage_path).await;
            }
            return Err(error);
        }
    };
    deletions::dispatch(deletion_ids).await;

    let workspace = filesystem::workspace()?;
    for file in &files {
        workspace.delete(&file.workspace_path).await?;
    }
    workspace.delete(&paths.recording_completion_marker_path()).await?;
    workspace.delete_directory(&paths.directory).await?;

    let summary = stored_summary(run.id).await?;
    accounting::refresh(run).await?;

    Ok(summary)
}

pub async fn workspace_summary(paths: &RunPaths) -> laravel::Result<RunArtifactSummary> {
    let files = exportable_files(paths).await?;
    let count = |kind: &str| files.iter().filter(|file| file.kind == kind).count() as i32;

    Ok(RunArtifactSummary {
        screenshots_count: count("screenshots"),
        downloads_count: count("downloads"),
        has_recording: files
            .iter()
            .filter(|file| file.kind == "recording" && file.relative_path == "recording.mp4")
            .count()
            == 1,
    })
}

pub async fn workspace_artifact_count(paths: &RunPaths) -> laravel::Result<usize> {
    Ok(exportable_files(paths).await?.len())
}

pub async fn stored_summary(run_id: i64) -> laravel::Result<RunArtifactSummary> {
    let ready = FlowRunArtifact::flow_run_id.eq(run_id) & FlowRunArtifact::status.eq(STATUS_READY);
    let screenshots = FlowRunArtifact::query()
        .filter(ready.clone() & FlowRunArtifact::kind.eq("screenshots"))
        .count()
        .await?;
    let downloads = FlowRunArtifact::query()
        .filter(ready.clone() & FlowRunArtifact::kind.eq("downloads"))
        .count()
        .await?;
    let recordings = FlowRunArtifact::query()
        .filter(ready & FlowRunArtifact::kind.eq("recording") & FlowRunArtifact::relative_path.eq("recording.mp4"))
        .count()
        .await?;

    Ok(RunArtifactSummary {
        screenshots_count: i32::try_from(screenshots)?,
        downloads_count: i32::try_from(downloads)?,
        has_recording: recordings > 0,
    })
}

pub async fn discard_workspace(paths: &RunPaths) -> laravel::Result<()> {
    filesystem::workspace()?.delete_directory(&paths.directory).await
}

async fn index_artifacts(run_id: i64, prepared: &[Prepared], disk_name: &str) -> laravel::Result<Vec<i64>> {
    db::transaction(async |_| {
        let mut deletion_ids = Vec::new();
        for item in prepared {
            let file = &item.file;
            FlowRunArtifact::update_or_create(
                FlowRunArtifact::flow_run_id.eq(run_id)
                    & FlowRunArtifact::kind.eq(&file.kind)
                    & FlowRunArtifact::relative_path.eq(&file.relative_path),
                create!(FlowRunArtifact {
                    storage_path: &file.storage_path,
                    disk: disk_name,
                    size_bytes: file.size_bytes,
                    mime_type: file.mime_type.clone(),
                    checksum_sha256: Some(file.checksum_sha256.clone()),
                    status: STATUS_READY,
                    ..
                }),
            )
            .await?;

            if let (Some(previous_disk), Some(previous_storage_path)) =
                (item.previous_disk.as_deref(), item.previous_storage_path.as_deref())
                && !previous_disk.is_empty()
                && previous_disk != disk_name
                && !previous_storage_path.is_empty()
                && !filesystem::disks_share_local_root(previous_disk, disk_name)
            {
                deletion_ids.push(deletions::stage(previous_disk, previous_storage_path).await?);
            }
        }

        Ok(deletion_ids)
    })
    .await
}

async fn exportable_files(paths: &RunPaths) -> laravel::Result<Vec<ExportableFile>> {
    let workspace = filesystem::workspace()?;
    let mut files = Vec::new();
    for kind in ["screenshots", "downloads"] {
        let directory = format!("{}/{kind}", paths.directory);
        let prefix = format!("{directory}/");
        for storage_path in workspace.all_files(&directory).await? {
            if let Some(relative_path) = storage_path.strip_prefix(&prefix) {
                files.push(exportable_file(kind, relative_path, &storage_path).await?);
            }
        }
    }
    if recordings::workspace_recording_exists(paths).await? {
        files.push(exportable_file("recording", "recording.mp4", &paths.recording_path()).await?);
        if recordings::has_minimum_size(&paths.recording_lastshot_path(), 1).await {
            files.push(exportable_file("recording", "lastshot.jpg", &paths.recording_lastshot_path()).await?);
        }
    }

    Ok(files)
}

async fn exportable_file(kind: &str, relative_path: &str, storage_path: &str) -> laravel::Result<ExportableFile> {
    let kind = filesystem::normalize_segment(kind)?;
    let relative_path = filesystem::normalize_path(relative_path)?;
    let storage_path = filesystem::normalize_path(storage_path)?;
    let workspace = filesystem::workspace()?;
    let absolute = workspace.local_path(&storage_path)?;
    if !std::fs::symlink_metadata(&absolute).is_ok_and(|metadata| metadata.is_file()) {
        return Err(laravel::Error::msg("Run artifact is not a regular workspace file."));
    }

    let (size_bytes, checksum_sha256) = tokio::task::spawn_blocking(move || {
        Ok::<_, std::io::Error>((std::fs::metadata(&absolute)?.len(), filesystem::sha256_file(&absolute)?))
    })
    .await?
    .map_err(|_| laravel::Error::msg("Unable to inspect a run artifact workspace file."))?;
    let mime_type = workspace.mime_type(&storage_path).await.ok().flatten();

    Ok(ExportableFile {
        kind: kind.to_owned(),
        relative_path,
        storage_path: format!("run-artifacts/{storage_path}"),
        workspace_path: storage_path,
        size_bytes: i64::try_from(size_bytes)?,
        mime_type,
        checksum_sha256,
    })
}

fn artifact_delta(existing: &HashMap<(String, String), FlowRunArtifact>, files: &[ExportableFile]) -> i64 {
    files
        .iter()
        .map(|file| {
            let previous = existing
                .get(&(file.kind.clone(), file.relative_path.clone()))
                .filter(|artifact| artifact.status == STATUS_READY)
                .map_or(0, |artifact| artifact.size_bytes);

            file.size_bytes - previous
        })
        .sum()
}
