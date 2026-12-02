use laravel::model::{BelongsTo, model};
use laravel::time::Timestamp;

use crate::models::Mailbox;
use crate::support::json_column::JsonText;

#[model(table = "mailbox_emails")]
pub struct MailboxEmail {
    pub id: i64,
    pub mailbox_id: String,
    pub message_id: Option<String>,
    pub from_address: String,
    pub to_address: String,
    pub subject: Option<String>,
    pub date: Option<Timestamp>,
    #[default]
    pub headers: JsonText<Option<serde_json::Value>>,
    pub text_body: Option<String>,
    pub html_body: Option<String>,
    #[default]
    pub raw_size: i64,
    #[default]
    pub received_at: Timestamp,
    #[default]
    pub is_read: bool,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
    #[serde(skip)]
    pub ingestion_key: Option<String>,
    #[default]
    pub sender_authentication: String,
    #[default]
    pub delivery_status: String,
    #[default]
    pub delivery_attempts: i32,
    #[serde(skip)]
    pub delivery_last_error: Option<String>,
    pub delivery_attempted_at: Option<Timestamp>,
    pub delivered_at: Option<Timestamp>,
    pub delivery_deadline_at: Option<Timestamp>,
    pub payload_scrubbed_at: Option<Timestamp>,

    #[belongs_to]
    pub mailbox: BelongsTo<Mailbox>,
}
