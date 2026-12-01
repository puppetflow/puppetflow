use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::Workspace;

#[model(table = "mcp_oauth_workspace_grants")]
pub struct McpOauthWorkspaceGrant {
    pub id: i64,
    pub user_id: String,
    pub oauth_client_id: Uuid,
    pub workspace_id: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
}
