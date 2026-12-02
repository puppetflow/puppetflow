use indexmap::IndexSet;
use laravel::cache;
use laravel::console::{Console, command};
use laravel::model::update;
use laravel::prelude::*;
use laravel::stream::TryStreamExt;

use super::numeric_option;
use crate::models::{Flow, FlowRun, FlowRunArtifact, Setting, StorageDeletion, StoredUpload, User, Workspace};
use crate::services::media::direct_upload;
use crate::services::storage::deletions::{DeleteStoredFiles, STATUS_READY};
use crate::services::storage::paths::{self, RunPaths};
use crate::services::storage::{finalizer, migrations, recordings, uploads};

const TERMINAL_STATUSES: [&str; 3] = ["success", "error", "cancelled"];

const STORAGE_DISKS: [&str; 3] = ["puppetflow-local", "puppetflow-s3", "puppetflow-r2"];

/// Retry durable file deletions recorded in the storage cleanup outbox
#[command("storage:cleanup-pending")]
pub async fn cleanup_pending(
    /// Maximum deletions processed per run
    #[arg(long, default_value = "100")]
    chunk: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let chunk = chunk_size(&chunk);
    direct_upload::cleanup_expired(chunk).await?;
    let ids: Vec<i64> = StorageDeletion::query()
        .order_by(StorageDeletion::attempts.asc())
        .order_by(StorageDeletion::id.asc())
        .limit(chunk)
        .pluck(StorageDeletion::id)
        .await?;
    if ids.is_empty() {
        return Ok(0);
    }

    let count = ids.len();
    if let Err(error) = (DeleteStoredFiles { deletion_ids: ids }).handle().await {
        console.error(error.to_string());

        return Ok(1);
    }
    console.info(format!("Processed {count} pending storage deletion(s)."));

    Ok(0)
}

/// Index and migrate artifacts and uploads between durable storage disks
#[command("storage:migrate")]
#[allow(clippy::too_many_arguments)]
pub async fn migrate(
    /// Source Laravel filesystem disk
    #[arg(long, default_value = "puppetflow-local")]
    from: String,
    /// Target Laravel filesystem disk
    #[arg(long, default_value = "puppetflow-s3")]
    to: String,
    /// Restrict migration to one flow database ID
    #[arg(long)]
    flow_id: Option<String>,
    /// Number of runs processed per database chunk
    #[arg(long, default_value = "100")]
    chunk: String,
    /// Report the artifacts that would be migrated
    #[arg(long)]
    dry_run: bool,
    /// Keep source objects after verified copies
    #[arg(long)]
    keep_source: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let chunk = chunk_size(&chunk);
    if !STORAGE_DISKS.contains(&from.as_str()) || !STORAGE_DISKS.contains(&to.as_str()) || from == to {
        console.error("Source and target must be different configured Puppetflow storage disks.");

        return Ok(1);
    }

    let mut artifact_count = 0;
    let mut upload_count = 0;
    let mut failures = 0;
    let mut query = FlowRun::query().filter(FlowRun::status.is_in(TERMINAL_STATUSES));
    if let Some(flow_id) = flow_id.as_deref().filter(|flow_id| !flow_id.is_empty()) {
        query = query.filter(FlowRun::flow_id.eq(flow_id));
    }

    let mut pages = query.chunk_by_id(chunk);
    while let Some(runs) = pages.try_next().await? {
        for run in runs {
            match migrate_locked_run(&run, &from, &to, dry_run, keep_source).await {
                Ok(count) => artifact_count += count,
                Err(error) => {
                    failures += 1;
                    console.error(format!("Run {}: {error}", run.id));
                }
            }
        }
    }

    for path in upload_paths(&from).await? {
        match migrate_upload(&path, &from, &to, dry_run, keep_source).await {
            Ok(true) => upload_count += 1,
            Ok(false) => {}
            Err(error) => {
                failures += 1;
                console.error(format!("Upload {path}: {error}"));
            }
        }
    }

    let verb = if dry_run { "Would migrate" } else { "Migrated" };
    console.info(format!(
        "{verb} {artifact_count} artifact(s) and {upload_count} upload(s) from {from} to {to}."
    ));

    Ok(u8::from(failures > 0))
}

/// Move flow artifacts to current owners and seal existing recordings
#[command("artifacts:migrate-owner-storage")]
pub async fn migrate_owner_storage(
    /// Migrate one flow database ID
    #[arg(long)]
    flow_id: Option<String>,
    /// Number of flows or runs processed per batch
    #[arg(long, default_value = "100")]
    chunk: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let chunk = chunk_size(&chunk);
    let mut failures = 0;
    let mut migrated_flows = 0;
    let mut sealed_recordings = 0;

    let mut query = Flow::query();
    if let Some(flow_id) = flow_id.as_deref().filter(|flow_id| !flow_id.is_empty()) {
        query = query.filter(Flow::id.eq(flow_id));
    }

    let mut pages = query.chunk_by_id(chunk);
    while let Some(flows) = pages.try_next().await? {
        for flow in flows {
            let migrated = async {
                migrations::migrate_flow_directories_to_current_owner(&flow).await?;
                migrated_flows += 1;
                seal_recordings(&flow, chunk, &mut sealed_recordings).await
            }
            .await;
            if let Err(error) = migrated {
                failures += 1;
                console.error(format!("Flow {}: {error}", flow.id));
            }
        }
    }

    console.info(format!(
        "Migrated {migrated_flows} flows and validated or created {sealed_recordings} recording markers."
    ));

    Ok(u8::from(failures > 0))
}

async fn migrate_locked_run(
    run: &FlowRun,
    from: &str,
    to: &str,
    dry_run: bool,
    keep_source: bool,
) -> laravel::Result<usize> {
    cache::lock(&paths::flow_lock_name(&run.flow_id), 300.seconds())?
        .block(30.seconds())
        .get(async || {
            cache::lock(&paths::writer_lock_name(run.id), 300.seconds())?
                .block(30.seconds())
                .get(async || migrate_run(run, from, to, dry_run, keep_source).await)
                .await
        })
        .await
}

async fn migrate_run(run: &FlowRun, from: &str, to: &str, dry_run: bool, keep_source: bool) -> laravel::Result<usize> {
    let mut artifacts = ready_artifacts(run.id, from).await?;
    let paths = RunPaths::of(run).await?;
    let workspace_count = if from == "puppetflow-local" {
        finalizer::workspace_artifact_count(&paths).await?
    } else {
        0
    };

    if dry_run {
        return Ok(artifacts.len().max(workspace_count));
    }

    if workspace_count > 0 {
        let mut run = run.clone();
        finalizer::finalize_run(&mut run, &paths, Some(from)).await?;
        artifacts = ready_artifacts(run.id, from).await?;
    }

    for artifact in &mut artifacts {
        migrations::migrate_artifact(artifact, to, !keep_source).await?;
    }

    Ok(artifacts.len())
}

async fn ready_artifacts(run_id: i64, disk: &str) -> laravel::Result<Vec<FlowRunArtifact>> {
    FlowRunArtifact::query()
        .filter(FlowRunArtifact::flow_run_id.eq(run_id))
        .filter(FlowRunArtifact::disk.eq(disk))
        .filter(FlowRunArtifact::status.eq(STATUS_READY))
        .order_by(FlowRunArtifact::id.asc())
        .get()
        .await
}

/// Whether the upload at `path` is (or would be) migrated.
async fn migrate_upload(path: &str, from: &str, to: &str, dry_run: bool, keep_source: bool) -> laravel::Result<bool> {
    let mut upload = StoredUpload::query()
        .filter(StoredUpload::path.eq(path))
        .first()
        .await?;
    if upload.is_none() && from == "puppetflow-local" {
        if dry_run {
            return uploads::local_source_exists(path).await;
        }
        upload = uploads::index_local(path, from).await?;
    }
    let Some(mut upload) = upload.filter(|upload| upload.disk == from) else {
        return Ok(false);
    };
    if !dry_run {
        uploads::migrate(&mut upload, to, !keep_source).await?;
    }

    Ok(true)
}

async fn upload_paths(from: &str) -> laravel::Result<IndexSet<String>> {
    let mut paths: IndexSet<String> = User::query()
        .filter(!User::avatar_path.is_null())
        .pluck(User::avatar_path)
        .await?
        .into_iter()
        .flatten()
        .collect();
    paths.extend(
        Flow::query()
            .filter(!Flow::icon_upload_path.is_null())
            .pluck(Flow::icon_upload_path)
            .await?
            .into_iter()
            .flatten(),
    );
    paths.extend(
        Workspace::query()
            .filter(!Workspace::icon_upload_path.is_null())
            .pluck(Workspace::icon_upload_path)
            .await?
            .into_iter()
            .flatten(),
    );
    paths.extend(Setting::value_of("whitelabel_logo_path").await?);
    paths.extend(
        StoredUpload::query()
            .filter(StoredUpload::disk.eq(from))
            .pluck(StoredUpload::path)
            .await?,
    );
    paths.shift_remove("");

    Ok(paths)
}

async fn seal_recordings(flow: &Flow, chunk: u64, sealed: &mut u64) -> laravel::Result<()> {
    let mut pages = FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id))
        .filter(FlowRun::status.is_in(TERMINAL_STATUSES))
        .chunk_by_id(chunk);
    while let Some(runs) = pages.try_next().await? {
        for mut run in runs {
            if recordings::create_marker_for_existing_run(&run, &RunPaths::new(flow, run.id)).await? {
                *sealed += 1;
                if !run.has_recording {
                    update!(run { has_recording: true }).await?;
                }
            }
        }
    }

    Ok(())
}

fn chunk_size(option: &str) -> u64 {
    numeric_option(option).unwrap_or(100).max(1) as u64
}
