use laravel::db;
use laravel::model::FoundOrCreated;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    DELIVERY_DELIVERED, DELIVERY_PENDING, RETRYABLE_STATUSES, SENDER_AUTHENTICATION_UNVERIFIED, delivery,
    delivery_settings,
};
use crate::models::MailboxEmail;

/// The parsed email that the SMTP listener stores in a mailbox.
#[derive(Clone, Debug, Default)]
pub struct IncomingEmail {
    pub from_address: String,
    pub to_address: String,
    pub subject: Option<String>,
    pub date: Option<Timestamp>,
    pub headers: Option<Value>,
    pub text_body: Option<String>,
    pub html_body: Option<String>,
    pub raw_size: i64,
    pub received_at: Option<Timestamp>,
}

pub struct Ingested {
    pub email: MailboxEmail,
    pub delivered: bool,
    pub duplicate: bool,
}

/// Stores an email once per message ID and content, then delivers it to watching runs when a
/// delivery attempt is due.
pub async fn ingest(
    mailbox_id: &str,
    message_id: Option<&str>,
    content_identity: &str,
    attributes: IncomingEmail,
) -> laravel::Result<Ingested> {
    let ingestion_key = ingestion_key(message_id, content_identity);
    let settings = delivery_settings();
    let deadline = laravel::now().timestamp() + settings.window_seconds.seconds();

    let created = db::transaction_with_attempts(3, async |_| {
        let mut create = MailboxEmail::create()
            .mailbox_id(mailbox_id)
            .ingestion_key(Some(ingestion_key.clone()))
            .message_id(message_id.map(str::to_owned))
            .from_address(&attributes.from_address)
            .to_address(&attributes.to_address)
            .subject(attributes.subject.clone())
            .date(attributes.date)
            .headers(attributes.headers.clone())
            .text_body(attributes.text_body.clone())
            .html_body(attributes.html_body.clone())
            .raw_size(attributes.raw_size)
            .sender_authentication(SENDER_AUTHENTICATION_UNVERIFIED)
            .delivery_status(DELIVERY_PENDING)
            .delivery_deadline_at(Some(deadline));
        if let Some(received_at) = attributes.received_at {
            create = create.received_at(received_at);
        }

        MailboxEmail::first_or_create(
            MailboxEmail::mailbox_id.eq(mailbox_id) & MailboxEmail::ingestion_key.eq(&ingestion_key),
            create,
        )
        .found_or_created()
        .await
    })
    .await?;

    let (email, recently_created) = match created {
        FoundOrCreated::Created(email) => (email, true),
        FoundOrCreated::Found(email) => (email, false),
    };
    let duplicate = !recently_created;
    let mut delivered = email.delivery_status == DELIVERY_DELIVERED;
    let retry_due = recently_created
        || email.delivery_attempted_at.is_none_or(|attempted_at| {
            attempted_at <= laravel::now().timestamp() - settings.retry_after_seconds.seconds()
        });

    if retry_due
        && i64::from(email.delivery_attempts) < settings.max_attempts
        && RETRYABLE_STATUSES.contains(&email.delivery_status.as_str())
    {
        delivered = delivery::deliver(&email).await?;
    }

    let email = MailboxEmail::find(email.id).await?.unwrap_or(email);

    Ok(Ingested {
        email,
        delivered,
        duplicate,
    })
}

fn ingestion_key(message_id: Option<&str>, content_identity: &str) -> String {
    let normalized_message_id = message_id
        .map(|message_id| {
            message_id
                .trim_matches(|character| matches!(character, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B' | '<' | '>'))
                .to_lowercase()
        })
        .unwrap_or_default();
    let content_fingerprint = hex::encode(Sha256::digest(content_identity.as_bytes()));
    let identity = if normalized_message_id.is_empty() {
        format!("content:{content_fingerprint}")
    } else {
        format!("message-id:{normalized_message_id}|content:{content_fingerprint}")
    };

    hex::encode(Sha256::digest(identity.as_bytes()))
}
