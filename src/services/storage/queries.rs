// The replay recording storage in this file implements paid Puppetflow features and is licensed under
// the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::path::PathBuf;

use serde::Serialize;

use crate::models::{FlowRun, FlowRunArtifact};
use crate::services::storage::deletions::STATUS_READY;
use crate::services::storage::filesystem;
use crate::services::storage::paths::RunPaths;
use crate::services::storage::recordings;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ArtifactFile {
    pub name: String,
    pub size: i64,
    pub modified_at: String,
}

pub async fn exists(path: &str) -> laravel::Result<bool> {
    filesystem::workspace()?
        .exists(&filesystem::normalize_path(path)?)
        .await
}

pub async fn recording_exists(run: &FlowRun, paths: &RunPaths) -> laravel::Result<bool> {
    if has_manifest(run).await? {
        return Ok(recording_artifact(run).await?.is_some());
    }

    recordings::workspace_recording_exists(paths).await
}

pub async fn recording_lastshot_exists(run: &FlowRun, paths: &RunPaths) -> laravel::Result<bool> {
    if has_manifest(run).await? {
        return Ok(recording_lastshot_artifact(run).await?.is_some());
    }

    Ok(recordings::workspace_recording_exists(paths).await?
        && recordings::has_minimum_size(&paths.recording_lastshot_path(), 1).await)
}

/// The run's files of one artifact type, sorted by name.
pub async fn artifact_files(run: &FlowRun, paths: &RunPaths, kind: &str) -> laravel::Result<Vec<ArtifactFile>> {
    let kind = filesystem::normalize_segment(kind)?;
    if has_manifest(run).await? {
        let artifacts = FlowRunArtifact::query()
            .filter(
                FlowRunArtifact::flow_run_id.eq(run.id)
                    & FlowRunArtifact::kind.eq(kind)
                    & FlowRunArtifact::status.eq(STATUS_READY),
            )
            .order_by(FlowRunArtifact::relative_path.asc())
            .get()
            .await?;

        return Ok(artifacts
            .into_iter()
            .map(|artifact| ArtifactFile {
                name: artifact.relative_path,
                size: artifact.size_bytes,
                modified_at: artifact
                    .updated_at
                    .map(|updated_at| updated_at.strftime("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_default(),
            })
            .collect());
    }

    let workspace = filesystem::workspace()?;
    let directory = format!("{}/{kind}", paths.directory);
    let prefix = format!("{directory}/");
    let mut files = Vec::new();
    for path in workspace.all_files(&directory).await? {
        let Some(name) = path.strip_prefix(&prefix) else {
            continue;
        };
        let modified_at = workspace
            .last_modified(&path)
            .await?
            .map(|modified| laravel::time::Timestamp::try_from(modified))
            .transpose()?
            .map(|modified| modified.strftime("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_else(|| "1970-01-01 00:00:00".to_owned());
        files.push(ArtifactFile {
            name: name.to_owned(),
            size: i64::try_from(workspace.size(&path).await?)?,
            modified_at,
        });
    }
    files.sort_by(|left, right| left.name.cmp(&right.name));

    Ok(files)
}

/// The absolute workspace path of an artifact, only when it resolves inside the type's directory.
pub async fn artifact_absolute_path(
    run: &FlowRun,
    paths: &RunPaths,
    kind: &str,
    filename: &str,
) -> laravel::Result<Option<PathBuf>> {
    let directory = format!("{}/{}", paths.directory, filesystem::normalize_segment(kind)?);
    let Ok(filename) = filesystem::normalize_path(filename) else {
        return Ok(None);
    };
    let path = format!("{directory}/{filename}");
    if has_manifest(run).await? && artifact(run, kind, &filename).await?.is_none() {
        return Ok(None);
    }
    let workspace = filesystem::workspace()?;
    if !workspace.exists(&path).await? {
        return Ok(None);
    }

    let (Ok(base), Ok(artifact)) = (
        std::fs::canonicalize(workspace.local_path(&directory)?),
        std::fs::canonicalize(workspace.local_path(&path)?),
    ) else {
        return Ok(None);
    };

    Ok((artifact.starts_with(&base) && artifact != base).then_some(artifact))
}

pub async fn artifact(run: &FlowRun, kind: &str, relative_path: &str) -> laravel::Result<Option<FlowRunArtifact>> {
    let (Ok(kind), Ok(relative_path)) = (
        filesystem::normalize_segment(kind),
        filesystem::normalize_path(relative_path),
    ) else {
        return Ok(None);
    };

    FlowRunArtifact::query()
        .filter(
            FlowRunArtifact::flow_run_id.eq(run.id)
                & FlowRunArtifact::kind.eq(kind)
                & FlowRunArtifact::relative_path.eq(&relative_path)
                & FlowRunArtifact::status.eq(STATUS_READY),
        )
        .first()
        .await
}

pub async fn recording_artifact(run: &FlowRun) -> laravel::Result<Option<FlowRunArtifact>> {
    artifact(run, "recording", "recording.mp4").await
}

pub async fn recording_lastshot_artifact(run: &FlowRun) -> laravel::Result<Option<FlowRunArtifact>> {
    artifact(run, "recording", "lastshot.jpg").await
}

/// Whether the run's artifacts were indexed, so the index is authoritative rather than the workspace.
pub async fn has_manifest(run: &FlowRun) -> laravel::Result<bool> {
    FlowRunArtifact::query()
        .filter(FlowRunArtifact::flow_run_id.eq(run.id))
        .exists()
        .await
}
