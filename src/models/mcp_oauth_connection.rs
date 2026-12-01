use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::User;
use crate::models::Workspace;

#[model(table = "mcp_oauth_connections")]
pub struct McpOauthConnection {
    pub id: i64,
    pub workspace_id: String,
    pub user_id: String,
    pub oauth_client_id: Uuid,
    pub oauth_access_token_id: String,
    pub client_name: String,
    pub last_used_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub stale: bool,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub user: BelongsTo<User>,
}
