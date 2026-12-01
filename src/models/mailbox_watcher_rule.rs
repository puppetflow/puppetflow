use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::enums::MailboxWatcherRuleField;
use crate::enums::MailboxWatcherRuleOperator;
use crate::models::MailboxWatcher;

#[model(table = "mailbox_watcher_rules")]
pub struct MailboxWatcherRule {
    pub id: i64,
    pub mailbox_watcher_id: String,
    #[default]
    pub rule_group: i32,
    pub field: MailboxWatcherRuleField,
    pub operator: MailboxWatcherRuleOperator,
    pub value: String,
    #[default]
    pub created_at: Timestamp,

    #[belongs_to(foreign_key = "mailbox_watcher_id")]
    pub watcher: BelongsTo<MailboxWatcher>,
}
