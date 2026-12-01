use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;

#[model(table = "folders")]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub workspace_id: String,
    pub parent_id: Option<String>,
    #[default]
    pub sort_order: i32,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub is_shared: bool,
    pub owner_id: Option<String>,
    pub team_id: Option<String>,

    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub owner: BelongsTo<Option<User>>,
    #[belongs_to]
    pub parent: BelongsTo<Option<Folder>>,
}

impl Folder {
    pub const ID_PREFIX: &str = "fld";
}
