use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Integration;
use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::json_column::JsonText;

#[model(table = "notification_channels")]
pub struct NotificationChannel {
    pub id: String,
    pub workspace_id: String,
    pub user_id: String,
    pub name: String,
    pub provider: String,
    #[serde(skip)]
    #[default]
    pub config: JsonText<Option<serde_json::Value>>,
    #[default]
    pub is_active: bool,
    #[default]
    pub scope: String,
    pub group: Option<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub messenger_integration_id: Option<String>,
    pub team_id: Option<String>,
    #[default]
    pub stale: bool,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to]
    pub messenger_integration: BelongsTo<Option<Integration>>,
}

impl NotificationChannel {
    pub const ID_PREFIX: &str = "chan";
}
