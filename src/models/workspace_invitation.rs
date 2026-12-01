use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;

#[model(table = "workspace_invitations")]
pub struct WorkspaceInvitation {
    pub id: i64,
    pub workspace_id: String,
    pub invited_by: String,
    pub email: String,
    #[default]
    pub role: String,
    pub token: String,
    pub expires_at: Timestamp,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub can_create_workspace: bool,
    pub registration_name: Option<String>,
    #[serde(skip)]
    pub registration_password: Option<String>,
    pub registration_submitted_at: Option<Timestamp>,
    pub registration_email_verified_at: Option<Timestamp>,
    pub team_id: Option<String>,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to(foreign_key = "invited_by")]
    pub inviter: BelongsTo<User>,
}
