use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Workspace;
use crate::support::json_column::JsonText;

#[model(table = "workspace_mcp_settings")]
pub struct WorkspaceMcpSetting {
    pub id: i64,
    pub workspace_id: String,
    #[default]
    pub enabled: bool,
    #[default]
    pub include_unexposed_flow_previews: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub enabled_tools: JsonText<Option<serde_json::Value>>,
    #[default]
    pub stale: bool,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
}
