use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::enums::IntegrationCategoryEnum;
use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::crypt::SafeEncrypted;

#[model(table = "integrations")]
pub struct Integration {
    pub id: String,
    pub workspace_id: String,
    pub user_id: String,
    pub category: IntegrationCategoryEnum,
    pub provider: String,
    pub name: String,
    #[serde(skip)]
    pub config: Option<SafeEncrypted<serde_json::Value, false>>,
    #[default]
    pub is_active: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub scope: String,
    pub team_id: Option<String>,
    #[default]
    pub stale: bool,
    #[serde(skip)]
    pub webhook_id: Option<String>,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
}

impl Integration {
    pub const ID_PREFIX: &str = "intg";
}
