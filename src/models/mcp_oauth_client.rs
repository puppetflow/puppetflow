use laravel::model::{BelongsTo, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::User;
use crate::models::Workspace;

#[model(table = "mcp_oauth_clients")]
pub struct McpOauthClient {
    pub id: i64,
    pub workspace_id: Option<String>,
    pub user_id: Option<String>,
    pub oauth_client_id: Uuid,
    pub name: String,
    pub redirect_uri: String,
    pub revoked_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub stale: bool,
    #[default]
    pub dynamically_registered: bool,

    #[belongs_to]
    pub workspace: BelongsTo<Option<Workspace>>,
    #[belongs_to]
    pub user: BelongsTo<Option<User>>,
}
