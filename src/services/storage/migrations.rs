// The replay recording storage in this file implements paid Puppetflow features and is licensed under
// the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use std::path::Path;

use indexmap::IndexSet;
use laravel::cache;
use laravel::db::{self, col};
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::models::{Flow, FlowRun, FlowRunArtifact, User};
use crate::services::storage::deletions::{self, STATUS_READY};
use crate::services::storage::filesystem;
use crate::services::storage::paths;

const OWNER_MIGRATION_MARKER: &str = ".owner-storage-current";
const OWNER_MIGRATION_PROGRESS: &str = ".owner-storage-current-progress";
const OWNER_DISCOVERY_LIMIT: usize = 10_000;
const OWNER_FORCE_DISCOVERY_LIMIT: usize = 100_000;

/// Moves an indexed artifact to another disk, verifying the copy before switching the index.
pub async fn migrate_artifact(
    artifact: &mut FlowRunArtifact,
    target_disk_name: &str,
    delete_source: bool,
) -> laravel::Result<()> {
    let target_disk_name = filesystem::configured_disk_name(target_disk_name)?;
    if artifact.disk == target_disk_name {
        return Ok(());
    }

    let lock = deletions::location_lock_name(target_disk_name, &artifact.storage_path);
    cache::lock(&lock, 300.seconds())?
        .block(30.seconds())
        .get(async || migrate_artifact_locked(artifact, target_disk_name, delete_source).await)
        .await
}

/// Moves a flow's workspace directory to its new owner's tree. Returns whether anything moved.
pub async fn move_flow_to_owner(flow: &Flow, from_owner_id: &str, to_owner_id: &str) -> laravel::Result<bool> {
    if has_active_runs(flow).await? {
        return Err(InvalidInput::new()
            .with(
                "owner_id",
                "Flow ownership cannot be transferred while a run is active.",
            )
            .into());
    }

    let source = paths::flow_directory_for_owner(flow, from_owner_id);
    let destination = paths::flow_directory_for_owner(flow, to_owner_id);
    let disk = filesystem::workspace()?;
    if source == destination || !disk.directory_exists(&source).await? {
        return Ok(false);
    }
    if disk.directory_exists(&destination).await? {
        return Err(laravel::Error::msg(
            "Unable to move flow artifacts because the destination already exists.",
        ));
    }
    disk.make_directory(&filesystem::dirname(&destination)).await?;
    if std::fs::rename(disk.local_path(&source)?, disk.local_path(&destination)?).is_err() {
        return Err(laravel::Error::msg("Unable to move flow artifacts to the new owner."));
    }
    filesystem::prune_empty_parents(&filesystem::dirname(&source), "").await?;

    Ok(true)
}

/// Merges the flow's directories left under previous owners into its current owner's tree, once.
pub async fn migrate_flow_directories_to_current_owner(flow: &Flow) -> laravel::Result<()> {
    let marker = format!(
        "{}/{OWNER_MIGRATION_MARKER}",
        paths::flow_directory_for_owner(flow, &flow.owner_id)
    );
    if filesystem::workspace()?.exists(&marker).await? {
        return Ok(());
    }

    cache::lock(&format!("flow-artifact-migration:{}", flow.id), 300.seconds())?
        .block(30.seconds())
        .get(async || perform_owner_migration(flow).await)
        .await
}

async fn migrate_artifact_locked(
    artifact: &mut FlowRunArtifact,
    target_disk_name: &str,
    delete_source: bool,
) -> laravel::Result<()> {
    let source_disk = filesystem::disk(&artifact.disk)?;
    let target_disk = filesystem::disk(target_disk_name)?;
    let read = source_disk.read_stream(&artifact.storage_path).await.map_err(|_| {
        laravel::Error::msg(format!(
            "Unable to read artifact {} from {}.",
            artifact.id, artifact.disk
        ))
    })?;
    target_disk.write_stream(&artifact.storage_path, read.stream).await?;

    let verified = match artifact.checksum_sha256.as_deref() {
        Some(checksum) => {
            filesystem::object_matches(&target_disk, &artifact.storage_path, artifact.size_bytes, checksum).await
        }
        None => false,
    };
    if !verified {
        target_disk.delete(&artifact.storage_path).await?;
        return Err(laravel::Error::msg(format!(
            "Artifact {} failed target storage verification.",
            artifact.id
        )));
    }

    let source_disk_name = artifact.disk.clone();
    let storage_path = artifact.storage_path.clone();
    let deletion_ids = db::transaction(async |_| {
        update!(artifact {
            disk: target_disk_name,
            status: STATUS_READY,
        })
        .await?;
        if delete_source && !filesystem::disks_share_local_root(&source_disk_name, target_disk_name) {
            return Ok(vec![deletions::stage(&source_disk_name, &storage_path).await?]);
        }

        Ok(Vec::new())
    })
    .await?;
    deletions::dispatch(deletion_ids).await;

    Ok(())
}

async fn perform_owner_migration(flow: &Flow) -> laravel::Result<()> {
    let destination = paths::flow_directory_for_owner(flow, &flow.owner_id);
    let marker = format!("{destination}/{OWNER_MIGRATION_MARKER}");
    let progress_path = format!("{destination}/{OWNER_MIGRATION_PROGRESS}");
    let disk = filesystem::workspace()?;
    if disk.exists(&marker).await? {
        return Ok(());
    }
    if has_active_runs(flow).await? {
        return Err(laravel::Error::msg(format!("Flow {} has active runs.", flow.id)));
    }

    let mut after_user_id = match disk.get_if_exists(&progress_path).await? {
        Some(progress) => String::from_utf8_lossy(&progress).trim().to_owned(),
        None => String::new(),
    };
    let mut scanned_users = 0;
    loop {
        let discovery = owner_candidates(flow, &after_user_id).await?;
        for owner_id in &discovery.owner_ids {
            if *owner_id == flow.owner_id {
                continue;
            }
            let source = paths::flow_directory_for_owner(flow, owner_id);
            if !disk.directory_exists(&source).await? {
                continue;
            }
            let (source_path, destination_path) = (disk.local_path(&source)?, disk.local_path(&destination)?);
            tokio::task::spawn_blocking(move || merge_artifact_directory(&source_path, &destination_path)).await??;
            filesystem::prune_empty_parents(&filesystem::dirname(&source), "").await?;
        }
        if discovery.complete {
            disk.put(&marker, laravel::now().timestamp().as_second().to_string())
                .await?;
            disk.delete(&progress_path).await?;
            break;
        }
        after_user_id = discovery.last_user_id;
        scanned_users += discovery.scanned_users;
        disk.put(&progress_path, after_user_id.clone()).await?;
        if scanned_users >= OWNER_FORCE_DISCOVERY_LIMIT {
            return Err(laravel::Error::msg(
                "Flow artifact owner discovery exceeded its safety limit.",
            ));
        }
    }

    Ok(())
}

struct OwnerDiscovery {
    owner_ids: Vec<String>,
    last_user_id: String,
    scanned_users: usize,
    complete: bool,
}

async fn owner_candidates(flow: &Flow, after_user_id: &str) -> laravel::Result<OwnerDiscovery> {
    let mut candidates = IndexSet::from([flow.owner_id.clone()]);
    let add = |candidates: &mut IndexSet<String>, ids: Vec<String>| {
        for id in ids {
            if candidates.len() >= OWNER_DISCOVERY_LIMIT {
                break;
            }
            candidates.insert(id);
        }
    };

    let members: Vec<String> = db::table("user_workspace")
        .filter(col("workspace_id").eq(&flow.workspace_id))
        .limit((OWNER_DISCOVERY_LIMIT / 4) as u64)
        .pluck("user_id")
        .await?;
    add(&mut candidates, members);
    let triggerers = FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id) & FlowRun::triggered_by.is_not_null())
        .distinct()
        .limit((OWNER_DISCOVERY_LIMIT / 4) as u64)
        .pluck(FlowRun::triggered_by)
        .await?;
    add(&mut candidates, triggerers.into_iter().flatten().collect());

    let global_limit = OWNER_DISCOVERY_LIMIT.saturating_sub(candidates.len()).max(1);
    let global_ids: Vec<String> = User::query()
        .filter(User::id.gt(after_user_id))
        .order_by(User::id.asc())
        .limit(global_limit as u64)
        .pluck(User::id)
        .await?;
    let scanned_users = global_ids.len();
    let last_user_id = global_ids.last().cloned().unwrap_or_else(|| after_user_id.to_owned());
    add(&mut candidates, global_ids);

    Ok(OwnerDiscovery {
        owner_ids: candidates.into_iter().collect(),
        last_user_id,
        scanned_users,
        complete: scanned_users < global_limit,
    })
}

async fn has_active_runs(flow: &Flow) -> laravel::Result<bool> {
    FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id) & FlowRun::status.is_in(["pending", "running"]))
        .exists()
        .await
}

fn merge_artifact_directory(source: &Path, destination: &Path) -> laravel::Result<()> {
    if !destination.is_dir() {
        create_private_directory(destination)
            .map_err(|_| laravel::Error::msg("Unable to create the migrated flow artifact directory."))?;
    }

    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            return Err(laravel::Error::msg("Flow artifacts contain a symbolic link."));
        }
        if file_type.is_dir() {
            if destination_path.is_file() {
                return Err(laravel::Error::msg("Unable to merge conflicting flow artifact paths."));
            }
            merge_artifact_directory(&source_path, &destination_path)?;
            continue;
        }
        if destination_path.is_dir() {
            return Err(laravel::Error::msg("Unable to merge conflicting flow artifact paths."));
        }
        if destination_path.is_file() {
            if modified_seconds(&source_path) <= modified_seconds(&destination_path) {
                std::fs::remove_file(&source_path)
                    .map_err(|_| laravel::Error::msg("Unable to remove a duplicate flow artifact."))?;
                continue;
            }
            std::fs::remove_file(&destination_path)
                .map_err(|_| laravel::Error::msg("Unable to replace an older flow artifact."))?;
        }
        std::fs::rename(&source_path, &destination_path)
            .map_err(|_| laravel::Error::msg("Unable to migrate a flow artifact."))?;
    }

    std::fs::remove_dir(source).map_err(|_| laravel::Error::msg("Unable to remove a migrated flow artifact directory."))
}

fn modified_seconds(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |duration| duration.as_secs() as i64)
}

fn create_private_directory(path: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o770);

    builder.create(path)
}
