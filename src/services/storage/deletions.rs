use laravel::cache;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::queue::{Queueable, job};
use sha2::{Digest, Sha256};

use crate::config::puppetflow::Puppetflow;
use crate::models::{Flow, FlowRunArtifact, StorageDeletion, StoredUpload};
use crate::services::storage::filesystem;
use crate::services::storage::paths::{self, RunPaths};

pub const STATUS_READY: &str = "ready";

pub async fn delete_run(paths: &RunPaths) -> laravel::Result<()> {
    let workspace = filesystem::workspace()?;
    workspace.delete_directory(&paths.directory).await?;
    filesystem::prune_empty_parents(
        &filesystem::dirname(&paths.directory),
        &format!("{}/runs", paths.flow_directory),
    )
    .await
}

pub async fn delete_stored_artifact_locations(locations: &[(String, String)]) -> laravel::Result<()> {
    for (disk, storage_path) in locations {
        filesystem::disk(disk)?.delete(storage_path).await?;
    }

    Ok(())
}

pub async fn delete_flow(flow: &Flow) -> laravel::Result<()> {
    delete_tree(&paths::flow_directory(flow)).await
}

pub async fn delete_user(user_id: &str) -> laravel::Result<()> {
    delete_tree(&paths::user_directory(user_id)).await
}

pub async fn delete_flow_directory(flow: &Flow, directory: &str) -> laravel::Result<()> {
    filesystem::workspace()?
        .delete_directory(&format!(
            "{}/{}",
            paths::flow_directory(flow),
            filesystem::normalize_path(directory)?
        ))
        .await
}

async fn delete_tree(directory: &str) -> laravel::Result<()> {
    filesystem::workspace()?.delete_directory(directory).await?;
    filesystem::prune_empty_parents(&filesystem::dirname(directory), "").await
}

/// The cache lock that serializes writers and deleters of one object.
pub fn location_lock_name(disk: &str, path: &str) -> String {
    let digest = Sha256::digest(format!("{disk}\0{path}").as_bytes());

    format!("storage-location:{}", hex::encode(digest))
}

/// Records an object to delete once nothing references it anymore.
pub async fn stage(disk: &str, path: &str) -> laravel::Result<i64> {
    let deletion = create!(StorageDeletion {
        disk,
        storage_path: path
    })
    .await?;

    Ok(deletion.id)
}

pub async fn dispatch(deletion_ids: Vec<i64>) {
    if deletion_ids.is_empty() {
        return;
    }
    if let Err(error) = DeleteStoredFiles::dispatch_internal(deletion_ids).await {
        tracing::error!(%error, "unable to dispatch stored file deletions");
    }
}

#[derive(Queueable)]
pub struct DeleteStoredFiles {
    pub deletion_ids: Vec<i64>,
}

impl DeleteStoredFiles {
    async fn dispatch_internal(deletion_ids: Vec<i64>) -> laravel::Result<()> {
        Self { deletion_ids }.dispatch().on_queue(internal_queue()).await?;

        Ok(())
    }
}

#[job(tries = 5, backoff = [10.seconds(), 30.seconds(), 120.seconds(), 300.seconds()], timeout = 630.seconds())]
impl DeleteStoredFiles {
    pub async fn handle(self) -> laravel::Result<()> {
        let deletions = StorageDeletion::query()
            .filter(StorageDeletion::id.is_in(&self.deletion_ids))
            .order_by(StorageDeletion::id.asc())
            .get()
            .await?;

        for mut deletion in deletions {
            if let Err(error) = delete_unreferenced(&deletion).await {
                update!(deletion {
                    attempts += 1,
                    last_error: Some(error.to_string()),
                })
                .await?;

                return Err(error);
            }
        }

        Ok(())
    }
}

async fn delete_unreferenced(deletion: &StorageDeletion) -> laravel::Result<()> {
    let id = deletion.id;
    let lock = location_lock_name(&deletion.disk, &deletion.storage_path);

    cache::lock(&lock, 120.seconds())?
        .block(30.seconds())
        .get(async || {
            let Some(current) = StorageDeletion::find(id).await? else {
                return Ok(());
            };
            let referenced = FlowRunArtifact::query()
                .filter(
                    FlowRunArtifact::disk.eq(&current.disk)
                        & FlowRunArtifact::storage_path.eq(&current.storage_path)
                        & FlowRunArtifact::status.eq(STATUS_READY),
                )
                .exists()
                .await?
                || StoredUpload::query()
                    .filter(
                        StoredUpload::disk.eq(&current.disk)
                            & StoredUpload::storage_path.eq(&current.storage_path)
                            & StoredUpload::status.eq(STATUS_READY),
                    )
                    .exists()
                    .await?;
            if !referenced {
                filesystem::disk(&current.disk)?.delete(&current.storage_path).await?;
            }
            current.delete().await?;

            Ok(())
        })
        .await
}

/// Internal jobs spread over the numbered queues that the workers listen on.
pub fn internal_queue() -> String {
    let counter = laravel::config().section::<Puppetflow>().queues_counter.max(1) as u64;
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("the operating system's random number generator failed");

    (u64::from_le_bytes(bytes) % counter + 1).to_string()
}
