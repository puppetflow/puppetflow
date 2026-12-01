use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Flow;
use crate::models::Mailbox;
use crate::models::User;
use crate::proprietary::models::WorkspaceTeam;

#[model(table = "mailbox_watchers")]
pub struct MailboxWatcher {
    pub id: String,
    pub flow_id: String,
    pub mailbox_id: String,
    pub name: String,
    #[default]
    pub extract_enabled: bool,
    pub extract_expression: Option<String>,
    #[default]
    pub is_active: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    pub user_id: Option<String>,
    #[default]
    pub scope: String,
    pub team_id: Option<String>,
    pub group: Option<String>,
    pub timeout: Option<i32>,
    #[default]
    pub extract_mode: String,
    #[default]
    pub stale: bool,

    #[belongs_to]
    pub flow: BelongsTo<Flow>,
    #[belongs_to]
    pub user: BelongsTo<Option<User>>,
    #[belongs_to]
    pub team: BelongsTo<Option<WorkspaceTeam>>,
    #[belongs_to]
    pub mailbox: BelongsTo<Mailbox>,
}

impl MailboxWatcher {
    pub const ID_PREFIX: &str = "mbwa";
}
