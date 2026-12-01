use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::Flow;
use crate::models::FlowTrigger;
use crate::models::FlowVersion;
use crate::support::crypt::SafeEncrypted;

#[model(table = "flow_runs")]
pub struct FlowRun {
    pub id: i64,
    pub flow_id: String,
    pub triggered_by: Option<String>,
    #[default]
    pub trigger_type: String,
    #[default]
    pub status: String,
    pub input: Option<serde_json::Value>,
    pub output: Option<serde_json::Value>,
    pub error_message: Option<String>,
    #[serde(skip)]
    pub console_logs: Option<serde_json::Value>,
    #[serde(skip)]
    pub code_snapshot: Option<String>,
    pub duration_ms: Option<i32>,
    #[default]
    pub screenshots_count: i32,
    #[default]
    pub downloads_count: i32,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub has_recording: bool,
    pub webhook_info: Option<serde_json::Value>,
    #[serde(skip)]
    pub resolved_secrets: Option<SafeEncrypted<serde_json::Value, true>>,
    pub trigger_id: Option<String>,
    pub action_results: Option<serde_json::Value>,
    pub legend: Option<String>,
    pub meta: Option<serde_json::Value>,
    pub running_at: Option<Timestamp>,
    #[serde(skip)]
    pub action_logs: Option<serde_json::Value>,
    #[serde(skip)]
    pub internal_meta: Option<serde_json::Value>,
    #[serde(skip)]
    pub runtime_wait_id: Option<Uuid>,
    #[serde(skip)]
    pub runtime_waiting_at: Option<Timestamp>,
    #[serde(skip)]
    pub runtime_continue_requested_at: Option<Timestamp>,
    #[serde(skip)]
    pub runtime_consumed_wait_id: Option<Uuid>,
    #[serde(skip)]
    pub runtime_consumed_at: Option<Timestamp>,
    pub cancellation_requested_at: Option<Timestamp>,
    #[default]
    #[serde(skip)]
    pub is_production: bool,
    #[serde(skip)]
    pub manual_run_score_audit: Option<serde_json::Value>,
    pub queue_index: Option<i32>,
    pub flow_version_id: Option<i64>,
    #[serde(skip)]
    pub runtime_validation_message: Option<String>,
    #[serde(skip)]
    pub proxy_snapshot: Option<SafeEncrypted<serde_json::Value, true>>,
    #[default]
    pub recording_size_bytes: i64,
    #[default]
    pub screenshots_size_bytes: i64,
    #[default]
    pub downloads_size_bytes: i64,
    #[default]
    pub flow_data_size_bytes: i64,
    #[default]
    pub console_logs_size_bytes: i64,
    #[default]
    pub storage_size_bytes: i64,
    #[default]
    pub sniff_bodies_size_bytes: i64,

    #[belongs_to]
    pub flow: BelongsTo<Flow>,
    #[belongs_to]
    pub flow_version: BelongsTo<Option<FlowVersion>>,
    #[belongs_to]
    pub trigger: BelongsTo<Option<FlowTrigger>>,
}
