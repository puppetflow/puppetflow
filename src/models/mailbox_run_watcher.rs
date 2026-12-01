use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::FlowRun;
use crate::models::Mailbox;
use crate::models::MailboxWatcher;

#[model(table = "mailbox_run_watchers")]
pub struct MailboxRunWatcher {
    pub id: i64,
    pub flow_run_id: i64,
    pub mailbox_watcher_id: Option<String>,
    pub mailbox_id: Option<String>,
    pub watcher_name: String,
    pub authorized_at: Timestamp,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub flow_run: BelongsTo<FlowRun>,
    #[belongs_to]
    pub mailbox_watcher: BelongsTo<Option<MailboxWatcher>>,
    #[belongs_to]
    pub mailbox: BelongsTo<Option<Mailbox>>,
}
