use std::collections::{BTreeMap, HashMap};

use laravel::cache::{self, Lock, LockTimeout};
use laravel::db;
use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::models::{Flow, FlowRun, FlowRunArtifact};
use crate::services::storage::deletions;
use crate::services::storage::paths::{self, RunPaths};

const TERMINAL_STATUSES: [&str; 3] = ["success", "error", "cancelled"];

pub async fn delete_run(run: &FlowRun) -> laravel::Result<()> {
    delete_runs(std::slice::from_ref(run)).await
}

/// Deletes stopped runs and their artifacts, refusing while a run still executes or finalizes.
pub async fn delete_runs(runs: &[FlowRun]) -> laravel::Result<()> {
    let runs_by_id: BTreeMap<i64, &FlowRun> = runs.iter().map(|run| (run.id, run)).collect();
    if runs_by_id.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = runs_by_id.keys().copied().collect();
    let mut artifacts_by_run: HashMap<i64, Vec<FlowRunArtifact>> = HashMap::new();
    for artifact in FlowRunArtifact::query()
        .filter(FlowRunArtifact::flow_run_id.is_in(&ids))
        .order_by(FlowRunArtifact::id.asc())
        .get()
        .await?
    {
        artifacts_by_run.entry(artifact.flow_run_id).or_default().push(artifact);
    }

    let result = with_writer_locks(&ids, async || {
        let deleted = db::transaction(async |_| {
            let locked_runs = FlowRun::query()
                .filter(FlowRun::id.is_in(&ids))
                .order_by(FlowRun::id.asc())
                .lock_for_update()
                .get()
                .await?;

            if locked_runs
                .iter()
                .any(|run| !TERMINAL_STATUSES.contains(&run.status.as_str()))
            {
                return Err(InvalidInput::new()
                    .with("runs", "Runs can only be deleted after execution has fully stopped.")
                    .into());
            }

            let mut deletion_ids = Vec::new();
            let mut run_paths = Vec::new();
            for run in locked_runs {
                deletion_ids.extend(
                    stage_artifact_deletions(artifacts_by_run.get(&run.id).map_or(&[][..], Vec::as_slice)).await?,
                );
                run_paths.push(RunPaths::of(&run).await);
                run.delete().await?;
            }

            Ok((deletion_ids, run_paths))
        })
        .await?;

        let (deletion_ids, run_paths) = deleted;
        deletions::dispatch(deletion_ids).await;
        for paths in run_paths {
            let outcome = match paths {
                Ok(paths) => deletions::delete_run(&paths).await,
                Err(error) => Err(error),
            };
            if let Err(error) = outcome {
                tracing::error!(%error, "unable to delete run artifacts");
            }
        }

        Ok(())
    })
    .await;

    match result {
        Err(error) if error.is::<LockTimeout>() => Err(InvalidInput::new()
            .with(
                "runs",
                "Run artifacts are still being finalized. Try deleting them again shortly.",
            )
            .into()),
        other => other,
    }
}

/// Deletes every stopped run of the flow and returns how many were deleted.
pub async fn delete_all_runs(flow: &Flow) -> laravel::Result<usize> {
    let runs = FlowRun::query()
        .filter(FlowRun::flow_id.eq(&flow.id))
        .filter(FlowRun::status.is_in(TERMINAL_STATUSES))
        .get()
        .await?;

    delete_runs(&runs).await?;

    Ok(runs.len())
}

/// Deletes the flow's artifact tree while no run of `runs` writes into it.
pub async fn delete_flow_artifacts(flow: &Flow, runs: &[FlowRun]) -> laravel::Result<()> {
    let ids = sorted_ids(runs);

    with_writer_locks(&ids, async || deletions::delete_flow(flow).await).await
}

/// Deletes the user's artifact tree while no run of `runs` writes into it.
pub async fn delete_user_artifacts(user_id: &str, runs: &[FlowRun]) -> laravel::Result<()> {
    let ids = sorted_ids(runs);

    with_writer_locks(&ids, async || deletions::delete_user(user_id).await).await
}

/// Records the stored objects of the artifacts for deletion, returning the deletion ids.
pub async fn stage_artifact_deletions(artifacts: &[FlowRunArtifact]) -> laravel::Result<Vec<i64>> {
    let mut ids = Vec::new();
    for artifact in artifacts {
        if !artifact.disk.is_empty() && !artifact.storage_path.is_empty() {
            ids.push(deletions::stage(&artifact.disk, &artifact.storage_path).await?);
        }
    }

    Ok(ids)
}

fn sorted_ids(runs: &[FlowRun]) -> Vec<i64> {
    let mut ids: Vec<i64> = runs.iter().map(|run| run.id).collect();
    ids.sort_unstable();
    ids.dedup();

    ids
}

async fn with_writer_locks<T>(
    run_ids: &[i64],
    callback: impl AsyncFnOnce() -> laravel::Result<T>,
) -> laravel::Result<T> {
    let mut locks: Vec<Lock> = Vec::new();
    let mut outcome = Ok(());
    for run_id in run_ids {
        let lock = match cache::lock(&paths::writer_lock_name(*run_id), 300.seconds()) {
            Ok(lock) => lock,
            Err(error) => {
                outcome = Err(error);
                break;
            }
        };
        if let Err(error) = lock.block(5.seconds()).await {
            outcome = Err(error);
            break;
        }
        locks.push(lock);
    }

    let result = match outcome {
        Ok(()) => callback().await,
        Err(error) => Err(error),
    };

    for lock in locks.iter().rev() {
        if let Err(error) = lock.release().await {
            tracing::warn!(%error, "unable to release a run writer lock");
        }
    }

    result
}
