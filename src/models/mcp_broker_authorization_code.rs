use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;
use crate::models::Workspace;

#[model(table = "mcp_broker_authorization_codes")]
pub struct McpBrokerAuthorizationCode {
    pub id: i64,
    #[serde(skip)]
    pub code_hash: String,
    pub user_id: String,
    pub workspace_id: String,
    pub redirect_uri: String,
    #[serde(skip)]
    pub code_challenge: String,
    pub expires_at: Timestamp,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
}
