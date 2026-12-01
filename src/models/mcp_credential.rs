use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::crypt::SafeEncrypted;

#[model(table = "mcp_credentials")]
pub struct McpCredential {
    pub id: String,
    pub workspace_id: String,
    pub user_id: String,
    pub team_id: Option<String>,
    pub name: String,
    pub authentication: String,
    #[serde(skip)]
    pub config: Option<SafeEncrypted<serde_json::Value, false>>,
    #[default]
    pub scope: String,
    #[default]
    pub is_active: bool,
    #[default]
    pub stale: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
}

impl McpCredential {
    pub const ID_PREFIX: &str = "mcpc";
}
