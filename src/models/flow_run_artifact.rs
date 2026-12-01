use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::FlowRun;

#[model(table = "flow_run_artifacts")]
pub struct FlowRunArtifact {
    pub id: i64,
    pub flow_run_id: i64,
    #[column("type")]
    #[serde(rename = "type")]
    pub kind: String,
    pub relative_path: String,
    pub storage_path: String,
    pub disk: String,
    pub size_bytes: i64,
    pub mime_type: Option<String>,
    pub checksum_sha256: Option<String>,
    pub status: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub flow_run: BelongsTo<FlowRun>,
}
