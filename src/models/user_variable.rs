use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Integration;
use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::crypt::SafeEncrypted;

#[model(table = "user_variables")]
pub struct UserVariable {
    pub id: String,
    pub user_id: String,
    pub workspace_id: String,
    pub key: String,
    #[serde(skip)]
    pub value: SafeEncrypted<String, false>,
    #[default]
    #[column("type")]
    #[serde(rename = "type")]
    pub kind: String,
    #[default]
    pub scope: String,
    pub group: Option<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub vault_provider: Option<String>,
    pub vault_integration_id: Option<String>,
    pub vault_vault_id: Option<String>,
    pub vault_item_id: Option<String>,
    pub vault_field_label: Option<String>,
    pub vault_field_type: Option<String>,
    pub vault_vault_name: Option<String>,
    pub vault_item_name: Option<String>,
    pub team_id: Option<String>,
    #[default]
    pub stale: bool,

    #[belongs_to]
    pub user: BelongsTo<User>,
    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to]
    pub vault_integration: BelongsTo<Option<Integration>>,
}

impl UserVariable {
    pub const ID_PREFIX: &str = "var";
}
