use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::Flow;
use crate::models::FlowTrigger;
use crate::models::FlowVersion;
use crate::support::crypt::SafeEncrypted;
use crate::support::json_column::JsonText;

#[model(table = "flow_runs")]
pub struct FlowRun {
    pub id: i64,
    pub flow_id: String,
    pub triggered_by: Option<String>,
    #[default]
    pub trigger_type: String,
    #[default]
    pub status: String,
    #[default]
    pub input: JsonText<Option<serde_json::Value>>,
    #[default]
    pub output: JsonText<Option<serde_json::Value>>,
    pub error_message: Option<String>,
    #[serde(skip)]
    #[default]
    pub console_logs: JsonText<Option<serde_json::Value>>,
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
    #[default]
    pub webhook_info: JsonText<Option<serde_json::Value>>,
    #[serde(skip)]
    #[default]
    pub resolved_secrets: JsonText<Option<SafeEncrypted<serde_json::Value, true>>>,
    pub trigger_id: Option<String>,
    #[default]
    pub action_results: JsonText<Option<serde_json::Value>>,
    pub legend: Option<String>,
    #[default]
    pub meta: JsonText<Option<serde_json::Value>>,
    pub running_at: Option<Timestamp>,
    #[serde(skip)]
    #[default]
    pub action_logs: JsonText<Option<serde_json::Value>>,
    #[serde(skip)]
    #[default]
    pub internal_meta: JsonText<Option<serde_json::Value>>,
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
    #[default]
    pub manual_run_score_audit: JsonText<Option<serde_json::Value>>,
    pub queue_index: Option<i32>,
    pub flow_version_id: Option<i64>,
    #[serde(skip)]
    pub runtime_validation_message: Option<String>,
    #[serde(skip)]
    #[default]
    pub proxy_snapshot: JsonText<Option<SafeEncrypted<serde_json::Value, true>>>,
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
