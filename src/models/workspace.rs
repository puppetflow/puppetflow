use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;
use crate::support::json_column::JsonText;

#[model(table = "workspaces")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub icon_type: String,
    pub icon_value: Option<String>,
    pub icon_color: Option<String>,
    pub icon_upload_path: Option<String>,
    #[default]
    pub runs_retention_default: i32,
    #[default]
    pub runs_retention_max: i32,
    #[default]
    pub viewport_width: i16,
    #[default]
    pub viewport_height: i16,
    #[default]
    pub allow_trigger_advertising: bool,
    pub owner_id: String,
    #[default]
    pub require_two_factor: bool,
    pub default_flow_code: Option<String>,
    pub lookup_key: Option<String>,
    #[default]
    pub default_flow_timeout_seconds: i32,
    #[default]
    pub max_flow_timeout_seconds: i32,
    #[default]
    pub max_retries_default: i16,
    #[default]
    pub max_retries_max: i16,
    #[default]
    pub default_flow_type: String,
    #[default]
    pub default_flow_nodal_graph: JsonText<Option<serde_json::Value>>,
    #[default]
    pub debug_log_object_depth: i16,
    #[default]
    pub debug_log_array_limit: i16,
    pub expires_at: Option<Timestamp>,
    #[default]
    pub keyboard_speed: i16,
    pub default_user_agent: Option<String>,
    pub default_language: Option<String>,
    #[default]
    pub flow_run_access_follows_visibility: bool,
    #[default]
    pub click_markers_enabled: bool,

    #[belongs_to]
    pub owner: BelongsTo<User>,
}

impl Workspace {
    pub const ID_PREFIX: &str = "work";
}
