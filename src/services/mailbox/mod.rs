pub mod delivery;
pub mod ingestion;
pub mod run_queue;
pub mod starttls;

use std::sync::LazyLock;

use regex::Regex;

use crate::config::puppetflow::Puppetflow;
use crate::models::{Mailbox, MailboxDomain, MailboxEmail, MailboxWatcher, MailboxWatcherRule};

pub const DELIVERY_PENDING: &str = "pending";
pub const DELIVERY_AWAITING_RUN: &str = "awaiting_run";
pub const DELIVERY_DELIVERED: &str = "delivered";
pub const DELIVERY_UNMATCHED: &str = "unmatched";
pub const DELIVERY_FAILED: &str = "failed";
pub const SENDER_AUTHENTICATION_UNVERIFIED: &str = "unverified";

const RETRYABLE_STATUSES: [&str; 3] = [DELIVERY_PENDING, DELIVERY_AWAITING_RUN, DELIVERY_FAILED];

/// Deletes the domain with its mailboxes.
pub async fn delete_domain(domain: MailboxDomain) -> laravel::Result<()> {
    let mailboxes = Mailbox::query().filter(Mailbox::domain_id.eq(domain.id)).get().await?;
    for mailbox in mailboxes {
        delete_mailbox(mailbox).await?;
    }
    domain.delete().await?;

    Ok(())
}

/// Deletes the mailbox with its watchers and emails.
pub async fn delete_mailbox(mailbox: Mailbox) -> laravel::Result<()> {
    let watchers = MailboxWatcher::query()
        .filter(MailboxWatcher::mailbox_id.eq(&mailbox.id))
        .get()
        .await?;
    for watcher in watchers {
        delete_watcher(watcher).await?;
    }
    MailboxEmail::query()
        .filter(MailboxEmail::mailbox_id.eq(&mailbox.id))
        .delete()
        .await?;
    mailbox.delete().await?;

    Ok(())
}

pub async fn delete_watcher(watcher: MailboxWatcher) -> laravel::Result<()> {
    MailboxWatcherRule::query()
        .filter(MailboxWatcherRule::mailbox_watcher_id.eq(&watcher.id))
        .delete()
        .await?;
    watcher.delete().await?;

    Ok(())
}

impl Mailbox {
    pub fn normalize_address(slug: &str, domain: &str) -> String {
        format!("{}@{}", slug.trim(), domain.trim()).to_lowercase()
    }
}

impl MailboxEmail {
    /// The subject with its RFC 2047 encoded words decoded, as stored when decoding fails.
    pub fn decoded_subject(&self) -> Option<String> {
        static ENCODED_WORD: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"=\?[^?\s]+\?[bqBQ]\?[^?]*\?=").expect("valid regex"));

        let subject = self.subject.as_deref()?;
        if !ENCODED_WORD.is_match(subject) {
            return Some(subject.to_owned());
        }

        Some(rfc2047_decoder::decode(subject.as_bytes()).unwrap_or_else(|_| subject.to_owned()))
    }
}

pub(crate) struct DeliverySettings {
    pub retry_after_seconds: i64,
    pub max_attempts: i64,
    pub window_seconds: i64,
}

pub(crate) fn delivery_settings() -> DeliverySettings {
    let config = laravel::config();
    let delivery = &config.section::<Puppetflow>().mailbox_delivery;

    DeliverySettings {
        retry_after_seconds: delivery.retry_after_seconds.max(5),
        max_attempts: delivery.max_attempts.max(1),
        window_seconds: delivery.window_seconds.max(30),
    }
}
