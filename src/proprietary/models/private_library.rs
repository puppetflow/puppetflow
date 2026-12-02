// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;
use crate::support::json_column::JsonText;

#[model(table = "private_libraries")]
pub struct PrivateLibrary {
    pub id: i64,
    pub workspace_id: String,
    pub user_id: Option<String>,
    pub team_id: Option<String>,
    pub label: String,
    pub description: Option<String>,
    pub url: String,
    #[default]
    pub visibility: String,
    pub group: Option<String>,
    pub repo: Option<String>,
    #[default]
    pub branch: String,
    #[default]
    pub manifest: JsonText<Option<serde_json::Value>>,
    pub cached_at: Option<Timestamp>,
    pub last_error: Option<String>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub stale: bool,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to(foreign_key = "user_id")]
    pub owner: BelongsTo<Option<User>>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
}
