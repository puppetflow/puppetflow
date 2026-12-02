use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Integration;
use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::json_column::JsonText;

#[model(table = "ai_models")]
pub struct AiModel {
    pub id: String,
    pub workspace_id: String,
    pub user_id: String,
    pub ai_integration_id: String,
    pub ai_model_id: String,
    pub capabilities: JsonText<serde_json::Value>,
    pub name: String,
    pub group: Option<String>,
    #[default]
    pub is_active: bool,
    #[default]
    pub stale: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub scope: String,
    pub team_id: Option<String>,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to]
    pub ai_integration: BelongsTo<Integration>,
}

impl AiModel {
    pub const ID_PREFIX: &str = "aim";
}
