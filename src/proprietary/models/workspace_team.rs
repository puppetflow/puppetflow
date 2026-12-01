// Licensed under the Puppetflow Proprietary License. See LICENSE_PROPRIETARY.md.

use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Workspace;

#[model(table = "workspace_teams")]
pub struct WorkspaceTeam {
    pub id: String,
    pub workspace_id: String,
    pub name: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
}

impl WorkspaceTeam {
    pub const ID_PREFIX: &str = "team";
}
