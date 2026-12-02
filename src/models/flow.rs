use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::FlowVersion;
use crate::models::Folder;
use crate::models::User;
use crate::models::Workspace;
use crate::models::WorkspaceProxy;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::json_column::JsonText;

#[model(table = "flows")]
pub struct Flow {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub code: Option<String>,
    pub workspace_id: String,
    pub folder_id: Option<String>,
    pub owner_id: String,
    #[default]
    pub is_published: bool,
    #[default]
    pub visibility: String,
    #[default]
    pub last_run_result: JsonText<Option<serde_json::Value>>,
    pub last_run_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub timeout_seconds: i32,
    #[default]
    pub max_retries: i16,
    #[default]
    pub include_raw_output: bool,
    #[default]
    pub manual_input: JsonText<Option<serde_json::Value>>,
    pub runs_retention_limit: Option<i32>,
    pub viewport_width: Option<i16>,
    pub viewport_height: Option<i16>,
    #[default]
    pub default_inputs: JsonText<Option<serde_json::Value>>,
    #[default]
    pub export_artifacts_screenshots: bool,
    #[default]
    pub export_artifacts_downloads: bool,
    #[default]
    pub icon_type: String,
    pub icon_value: Option<String>,
    pub icon_color: Option<String>,
    pub icon_upload_path: Option<String>,
    #[default]
    pub export_artifacts_recording: bool,
    #[default]
    pub source_type: String,
    pub workspace_folder_id: Option<String>,
    pub team_id: Option<String>,
    #[default]
    pub include_input_in_output: bool,
    #[default]
    pub include_context_in_output: bool,
    pub readme: Option<String>,
    pub cover_color: Option<String>,
    #[default]
    pub always_success_response: bool,
    pub disable_web_security: Option<bool>,
    #[default]
    pub operator_seconds: i32,
    pub library_external_id: Option<i64>,
    pub library_external_key: Option<String>,
    pub library_namespace: Option<String>,
    pub library_reference: Option<String>,
    pub library_source_path: Option<String>,
    pub library_source_sha: Option<String>,
    pub library_source_url: Option<String>,
    pub library_imported_at: Option<Timestamp>,
    #[default]
    pub flow_type: String,
    #[default]
    pub nodal_graph: JsonText<Option<serde_json::Value>>,
    #[default]
    pub available_in_mcp: bool,
    pub content_updated_at: Option<Timestamp>,
    #[default]
    #[serde(skip)]
    pub manual_run_score: i16,
    #[default]
    #[serde(skip)]
    pub manual_run_production_mode: bool,
    #[serde(skip)]
    #[default]
    pub manual_run_score_state: JsonText<Option<serde_json::Value>>,
    #[serde(skip)]
    pub manual_run_score_updated_at: Option<Timestamp>,
    pub queue_index: Option<i32>,
    pub published_version_id: Option<i64>,
    #[default]
    pub blueprint_input_definitions: JsonText<Option<serde_json::Value>>,
    pub keyboard_speed: Option<i16>,
    #[default]
    pub proxy_mode: String,
    pub workspace_proxy_id: Option<i64>,
    #[default]
    pub proxy_filter_rules: JsonText<Option<serde_json::Value>>,
    #[default]
    pub finally_enabled: bool,
    #[default]
    pub cookie_generation: i64,
    pub user_agent: Option<String>,
    pub language: Option<String>,
    pub click_markers_enabled: Option<bool>,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub workspace_proxy: BelongsTo<Option<WorkspaceProxy>>,
    #[belongs_to]
    pub folder: BelongsTo<Option<Folder>>,
    #[belongs_to]
    pub workspace_folder: BelongsTo<Option<Folder>>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to]
    pub owner: BelongsTo<User>,
    #[belongs_to]
    pub published_version: BelongsTo<Option<FlowVersion>>,
}

impl Flow {
    pub const ID_PREFIX: &str = "flow";
}
