use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Workspace;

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
    pub enabled_tools: Option<serde_json::Value>,
    #[default]
    pub stale: bool,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
}
