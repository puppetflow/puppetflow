use std::path::PathBuf;

use crate::models::{Flow, FlowRun};
use crate::services::storage::filesystem::{self, InvalidStoragePath};
use crate::support::storage_path;

pub fn user_directory(user_id: &str) -> String {
    format!("users/{}/user", storage_path::split(user_id))
}

pub fn flow_directory(flow: &Flow) -> String {
    flow_directory_for_owner(flow, &flow.owner_id)
}

pub fn flow_directory_for_owner(flow: &Flow, owner_id: &str) -> String {
    format!(
        "{}/flows/{}/flow",
        user_directory(owner_id),
        storage_path::split(&flow.id)
    )
}

pub fn run_id_directory(run_id: i64) -> String {
    format!("runs/{}", storage_path::split(&run_id.to_string()))
}

pub async fn absolute_flow_path(flow: &Flow, create: bool) -> laravel::Result<PathBuf> {
    filesystem::absolute_path(&flow_directory(flow), create, false).await
}

pub async fn absolute_user_path(user_id: &str, create: bool) -> laravel::Result<PathBuf> {
    filesystem::absolute_path(&user_directory(user_id), create, false).await
}

pub async fn flow_for(run: &FlowRun) -> laravel::Result<Flow> {
    Flow::find(&run.flow_id)
        .await?
        .ok_or_else(|| laravel::Error::msg("Flow run is missing its flow."))
}

/// The workspace locations of one run's artifacts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunPaths {
    pub flow_directory: String,
    pub directory: String,
}

impl RunPaths {
    pub async fn of(run: &FlowRun) -> laravel::Result<Self> {
        Ok(Self::new(&flow_for(run).await?, run.id))
    }

    pub fn new(flow: &Flow, run_id: i64) -> Self {
        let flow_directory = flow_directory(flow);

        Self {
            directory: format!("{flow_directory}/{}/run", run_id_directory(run_id)),
            flow_directory,
        }
    }

    pub fn recording_path(&self) -> String {
        format!("{}/recording/recording.mp4", self.directory)
    }

    pub fn recording_lastshot_path(&self) -> String {
        format!("{}/recording/lastshot.jpg", self.directory)
    }

    pub fn recording_completion_marker_path(&self) -> String {
        format!("{}/.recording-complete", self.directory)
    }

    pub async fn absolute_run_path(&self, create: bool) -> laravel::Result<PathBuf> {
        filesystem::absolute_path(&self.directory, create, false).await
    }

    pub async fn absolute_recording_path(&self, create: bool) -> laravel::Result<PathBuf> {
        filesystem::absolute_path(&self.recording_path(), create, true).await
    }

    pub async fn absolute_recording_lastshot_path(&self, create: bool) -> laravel::Result<PathBuf> {
        filesystem::absolute_path(&self.recording_lastshot_path(), create, true).await
    }

    pub fn artifact_storage_path(&self, kind: &str, relative_path: &str) -> Result<String, InvalidStoragePath> {
        Ok(format!(
            "run-artifacts/{}/{}/{}",
            self.directory,
            filesystem::normalize_segment(kind)?,
            filesystem::normalize_path(relative_path)?
        ))
    }
}

pub fn writer_lock_name(run_id: i64) -> String {
    format!("flow-run-artifact-writer:{run_id}")
}

pub fn flow_lock_name(flow_id: &str) -> String {
    format!("flow-artifact-storage:{flow_id}")
}
