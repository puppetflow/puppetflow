mod message;
mod smtp;

use laravel::config::Section;
use laravel::console::{Console, command};
use laravel::model::update;
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde_json::json;

use super::numeric_option;
use crate::config::app::AppSettings;
use crate::config::puppetflow::Puppetflow;
use crate::models::{Mailbox, MailboxDomain, MailboxEmail, MailboxRunMessage};
use crate::proprietary::services::feature_flags;
use crate::proprietary::services::licensing::guard;
use crate::services::mailbox::delivery;
use crate::services::mailbox::ingestion::{self, IncomingEmail};
use crate::services::mailbox::run_queue::{self, STATUS_CONSUMED, STATUS_EXPIRED};
use crate::services::runs::bootstrapper::php_truthy;
use crate::services::storage::filesystem::random_hex;

/// Retry mailbox delivery and enforce runtime message retention
#[command("mailbox:maintain")]
pub async fn maintain(
    /// Maximum rows per operation
    #[arg(long, default_value = "500")]
    limit: String,
    config: Section<Puppetflow>,
) -> laravel::Result<()> {
    let limit = numeric_option(&limit).unwrap_or(500).max(1) as u64;
    delivery::retry_pending(limit).await?;
    run_queue::expire_due().await?;

    let settings = &config.mailbox_delivery;
    let scrub_after = settings.scrub_after_seconds.max(60);
    let delete_after = settings.retention_seconds.max(scrub_after);
    let now = laravel::now().timestamp();

    let scrub_ids = terminal_message_ids_before(now - scrub_after.seconds(), true, limit).await?;
    if !scrub_ids.is_empty() {
        update!(MailboxRunMessage::query().filter(MailboxRunMessage::id.is_in(&scrub_ids)) {
            payload: json!([]),
            claim_token_hash: None::<String>,
            payload_scrubbed_at: Some(now),
            updated_at: Some(now),
        })
        .await?;
    }

    let delete_ids = terminal_message_ids_before(now - delete_after.seconds(), false, limit).await?;
    if !delete_ids.is_empty() {
        MailboxRunMessage::query()
            .filter(MailboxRunMessage::id.is_in(&delete_ids))
            .delete()
            .await?;
    }

    let delivery_window = settings.window_seconds.max(30);
    let email_payload_retention = settings.email_payload_retention_seconds.max(delivery_window);
    let email_ids: Vec<i64> = MailboxEmail::query()
        .filter(MailboxEmail::payload_scrubbed_at.is_null())
        .filter(MailboxEmail::received_at.le(now - email_payload_retention.seconds()))
        .order_by(MailboxEmail::id.asc())
        .limit(limit)
        .pluck(MailboxEmail::id)
        .await?;
    if !email_ids.is_empty() {
        update!(MailboxEmail::query().filter(MailboxEmail::id.is_in(&email_ids)) {
            headers: None::<serde_json::Value>,
            text_body: None::<String>,
            html_body: None::<String>,
            payload_scrubbed_at: Some(now),
            updated_at: Some(now),
        })
        .await?;
    }

    Ok(())
}

/// Simulate receiving an email on a mailbox (bypasses SMTP)
#[command("mailbox:simulate")]
pub async fn simulate(
    /// Recipient address (e.g. support@kapside.com)
    #[arg(short, long)]
    to: Option<String>,
    /// Sender address
    #[arg(long, default_value = "simulator@puppetflow.local")]
    from: String,
    /// Email subject
    #[arg(long, default_value = "Test Email")]
    subject: String,
    /// Email body text (inline)
    #[arg(short, long)]
    body: Option<String>,
    /// Path to a file whose contents will be used as the body
    #[arg(short, long)]
    file: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    if let Err(error) = guard::ensure("mailbox simulator").await {
        console.error(error.to_string());

        return Ok(1);
    }

    let Some(to) = to.filter(|to| php_truthy(to)) else {
        console.error("The --to (-t) option is required.");

        return Ok(1);
    };

    let mut body = body;
    if let Some(file) = file.filter(|file| php_truthy(file)) {
        let Ok(contents) = std::fs::read(&file) else {
            console.error(format!("File not found: {file}"));

            return Ok(1);
        };
        body = Some(String::from_utf8_lossy(&contents).into_owned());
    }
    let body = body
        .filter(|body| php_truthy(body))
        .unwrap_or_else(|| "This is a simulated test email from Puppetflow.".to_owned());

    let Some(recipient) = recipient(&to).await? else {
        console.error(format!(
            "No active mailbox found for <{to}>. Check that the domain and mailbox exist and are active."
        ));

        return Ok(1);
    };

    console.info("Simulating email delivery.");
    console.line(format!("  Mailbox: #{}", recipient.mailbox_id));
    console.line(format!("  Body size: {} bytes", body.len()));
    console.new_line();

    let now = laravel::now();
    let message_id = format!("<sim-{}@puppetflow.local>", random_hex(16));
    let ingested = ingestion::ingest(
        &recipient.mailbox_id,
        Some(&message_id),
        &[from.as_str(), to.as_str(), subject.as_str(), body.as_str()].join("\n"),
        IncomingEmail {
            from_address: from.clone(),
            to_address: to.clone(),
            subject: Some(subject.clone()),
            date: Some(now.timestamp()),
            headers: Some(json!({
                "From": from,
                "To": to,
                "Subject": subject,
                "Date": rfc2822(now.timestamp()),
            })),
            raw_size: body.len() as i64,
            text_body: Some(body),
            html_body: None,
            received_at: Some(now.timestamp()),
        },
    )
    .await?;

    console.info(format!(
        "Email stored (id: {}) for mailbox #{}",
        ingested.email.id, recipient.mailbox_id
    ));

    if !ingested.delivered {
        console.new_line();
        console.error("Email was stored, but no authorized running flow accepted it.");

        return Ok(1);
    }

    console.new_line();
    console.info("Done.");

    Ok(0)
}

pub(super) struct Recipient {
    pub address: String,
    pub mailbox_id: String,
}

/// The active mailbox that receives mail for `address`, ignoring any `+tag` in the local part.
pub(super) async fn recipient(address: &str) -> laravel::Result<Option<Recipient>> {
    if !feature_flags::enabled("mailbox_enabled").await? {
        return Ok(None);
    }

    let Some((local_part, domain)) = address.split_once('@') else {
        return Ok(None);
    };
    let domain = domain.to_ascii_lowercase();
    let mut slug = local_part.to_ascii_lowercase();
    if let Some(plus) = slug.find('+') {
        slug.truncate(plus);
    }

    let mailboxes = Mailbox::query()
        .filter(Mailbox::address.eq(Mailbox::normalize_address(&slug, &domain)))
        .filter(Mailbox::is_active.eq(true))
        .filter(Mailbox::stale.eq(false))
        .get()
        .await?;
    for mailbox in mailboxes {
        let usable_domain = MailboxDomain::query()
            .filter(MailboxDomain::id.eq(mailbox.domain_id))
            .filter(MailboxDomain::is_verified.eq(true))
            .filter(MailboxDomain::is_active.eq(true))
            .filter(MailboxDomain::stale.eq(false))
            .exists()
            .await?;
        if usable_domain {
            return Ok(Some(Recipient {
                address: address.to_owned(),
                mailbox_id: mailbox.id,
            }));
        }
    }

    Ok(None)
}

/// The run messages consumed or expired at or before `cutoff`, oldest first.
async fn terminal_message_ids_before(cutoff: Timestamp, unscrubbed: bool, limit: u64) -> laravel::Result<Vec<i64>> {
    let mut query = MailboxRunMessage::query().filter(
        (MailboxRunMessage::status.eq(STATUS_CONSUMED) & MailboxRunMessage::consumed_at.le(cutoff))
            | (MailboxRunMessage::status.eq(STATUS_EXPIRED) & MailboxRunMessage::expired_at.le(cutoff)),
    );
    if unscrubbed {
        query = query.filter(MailboxRunMessage::payload_scrubbed_at.is_null());
    }

    query
        .order_by(MailboxRunMessage::id.asc())
        .limit(limit)
        .pluck(MailboxRunMessage::id)
        .await
}

/// `timestamp` as an RFC 2822 date in the application's timezone.
pub(super) fn rfc2822(timestamp: Timestamp) -> String {
    let config = laravel::config();
    let timezone = &config.section::<AppSettings>().timezone;

    timestamp
        .in_tz(timezone)
        .or_else(|_| timestamp.in_tz("UTC"))
        .map(|date| date.strftime("%a, %d %b %Y %H:%M:%S %z").to_string())
        .unwrap_or_default()
}
