use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::FlowRun;
use crate::models::MailboxEmail;
use crate::models::MailboxWatcher;
use crate::support::json_column::JsonText;

#[model(table = "mailbox_run_messages")]
pub struct MailboxRunMessage {
    pub id: i64,
    pub flow_run_id: i64,
    pub mailbox_email_id: Option<i64>,
    pub mailbox_watcher_id: Option<String>,
    pub watcher_name: String,
    pub payload: JsonText<serde_json::Value>,
    #[default]
    pub status: String,
    #[default]
    pub attempts: i32,
    pub claim_token_hash: Option<String>,
    pub claimed_at: Option<Timestamp>,
    pub lease_expires_at: Option<Timestamp>,
    pub consumed_at: Option<Timestamp>,
    pub expires_at: Timestamp,
    pub expired_at: Option<Timestamp>,
    pub payload_scrubbed_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub flow_run: BelongsTo<FlowRun>,
    #[belongs_to]
    pub mailbox_email: BelongsTo<Option<MailboxEmail>>,
    #[belongs_to]
    pub mailbox_watcher: BelongsTo<Option<MailboxWatcher>>,
}
