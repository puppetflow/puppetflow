use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;
use crate::models::Workspace;

#[model(table = "mcp_access_tokens")]
pub struct McpAccessToken {
    pub id: i64,
    pub workspace_id: String,
    pub user_id: String,
    pub name: String,
    #[serde(skip)]
    pub token_hash: String,
    pub token_preview: String,
    pub last_used_at: Option<Timestamp>,
    pub revoked_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub stale: bool,
    #[default]
    pub broker_created: bool,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub user: BelongsTo<User>,
}
