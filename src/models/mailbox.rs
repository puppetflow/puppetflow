use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::MailboxDomain;
use crate::models::User;
use crate::models::Workspace;
use crate::proprietary::models::WorkspaceTeam;

#[model(table = "mailboxes")]
pub struct Mailbox {
    pub id: String,
    pub workspace_id: String,
    pub domain_id: i64,
    pub slug: String,
    pub description: Option<String>,
    #[default]
    pub is_active: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub user_id: Option<String>,
    #[default]
    pub scope: String,
    pub team_id: Option<String>,
    pub group: Option<String>,
    #[default]
    pub stale: bool,
    pub address: String,

    #[belongs_to]
    pub user: BelongsTo<Option<User>>,
    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to]
    pub domain: BelongsTo<MailboxDomain>,
}

impl Mailbox {
    pub const ID_PREFIX: &str = "mbox";
}
