use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Integration;
use crate::models::Workspace;

#[model(table = "mailbox_domains")]
pub struct MailboxDomain {
    pub id: i64,
    pub workspace_id: String,
    pub integration_id: String,
    pub name: String,
    #[default]
    pub is_verified: bool,
    #[default]
    pub is_active: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[default]
    pub stale: bool,

    #[belongs_to]
    pub workspace: BelongsTo<Workspace>,
    #[belongs_to]
    pub integration: BelongsTo<Integration>,
}
